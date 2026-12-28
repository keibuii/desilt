//! Carries out a plan. [`execute`] is the only function of the program that leads to a
//! removal.
//!
//! The user may have left the plan open for a long time, so each step is checked again, and
//! when something is unknown it is left alone.

mod build_folder;

use std::path::{Path, PathBuf};

use crate::checks::{content_hold, holds_by_content, locate_hold, rule_holds, use_hold};
use crate::evidence::Proof;
use crate::guard::{self, ApprovedPath, ClearedPath, PathFacts, Policy, Refusal};
use crate::plan::{Operation, Plan, Step, Subject};
use crate::ports::{PortError, ReadPorts, WritePorts};
use crate::rule::{Action, Rule, RuleId};
use crate::survey::Hold;

/// How a step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Done,
    /// Left alone, and why.
    Skipped(Hold),
    Failed(PortError),
}

/// What became of one step.
pub struct Outcome {
    pub rule: RuleId,
    pub target: ApprovedPath,
    pub status: Status,
    /// Where a build folder lies in the Trash now. `None` when it did not go there, or when the
    /// system did not say.
    pub moved_to: Option<PathBuf>,
}

/// Removes what the plan names, one step after another, and returns one outcome for each.
/// A step that is skipped or fails does not stop the next.
///
/// Build `policy` after the user has confirmed, not before the scan, so that it holds what is
/// protected now.
pub fn execute(
    plan: Plan,
    policy: &Policy,
    read: &ReadPorts<'_>,
    write: &WritePorts<'_>,
) -> Vec<Outcome> {
    let run = Run {
        policy,
        read,
        write,
    };
    plan.steps
        .into_iter()
        .map(|step| run.run_step(step))
        .collect()
}

/// What every step of one cleaning is held against and works with.
struct Run<'a> {
    policy: &'a Policy,
    read: &'a ReadPorts<'a>,
    write: &'a WritePorts<'a>,
}

/// What the checks of a step leave for the moment right before its removal.
enum Checked {
    /// The folder of a cache that has to be read once more.
    Cache(PathBuf),
    /// That a build folder, or a part of one, can be made again and holds nothing else.
    Build(Proof),
}

impl Run<'_> {
    /// A step is logged from the moment nothing but the last look at its path is left.
    fn run_step(&self, step: Step) -> Outcome {
        let checked = match self.start(&step) {
            Ok(checked) => checked,
            Err(status) => return outcome(step, status, None),
        };
        let (status, moved_to) = match self.remove(&step, checked) {
            Ok(moved_to) => (Status::Done, moved_to),
            Err(status) => (status, None),
        };
        let outcome = outcome(step, status, moved_to);
        self.write.journal.finished(&outcome);
        outcome
    }

    /// Checks the step and then logs it.
    fn start(&self, step: &Step) -> Result<Checked, Status> {
        let checked = match &step.subject {
            Subject::Cache(rule) => self.check_cache(rule, &step.target).map(Checked::Cache),
            Subject::Build(rule, shown) => {
                let proof = self.check_build_folder(rule, shown, &step.target);
                proof.map(Checked::Build)
            }
            Subject::Part(rule, shown) => {
                let proof = self.check_part(rule, shown, &step.target);
                proof.map(Checked::Build)
            }
        };
        let checked = checked.map_err(Status::Skipped)?;
        self.write.journal.started(step).map_err(Status::Failed)?;
        Ok(checked)
    }

    /// Asks again what the survey asked, the slow walk first. Returns the folder to read
    /// right before the removal.
    ///
    /// [`Hold::Overlaps`] is not asked again: a step's folder is fixed by its path and
    /// identity, and [`build`](crate::plan::build) leaves out every item that is held.
    fn check_cache(&self, rule: &Rule, target: &ApprovedPath) -> Result<PathBuf, Hold> {
        self.check_content(rule, target)?;
        if let Some(hold) = rule_holds(rule, self.read).next() {
            return Err(hold);
        }
        let approved = target.as_path().to_owned();
        if let Some(hold) = use_hold(std::slice::from_ref(&approved), self.read) {
            return Err(hold);
        }
        match rule.action {
            Action::Trash => Ok(approved),
            Action::Command { .. } => self.relocate(rule),
        }
    }

    fn check_content(&self, rule: &Rule, target: &ApprovedPath) -> Result<(), Hold> {
        if !holds_by_content(rule) {
            return Ok(());
        }
        let found = self.read.meter.measure(target).map_err(unreadable)?;
        content_hold(rule, &found).map_or(Ok(()), Err)
    }

    /// A command cleans whatever folder its tool uses now, so that folder is asked for again.
    fn relocate(&self, rule: &Rule) -> Result<PathBuf, Hold> {
        let location = &rule.location;
        let found = self.read.locator.locate(location);
        let found = found.map_err(|error| locate_hold(location, error))?;
        match <[PathBuf; 1]>::try_from(found) {
            Ok([folder]) => Ok(folder),
            Err(_) => Err(Hold::Refused(Refusal::ChangedSinceScan)),
        }
    }

    /// Returns where a build folder lies in the Trash now, if the system says so.
    fn remove(&self, step: &Step, checked: Checked) -> Result<Option<PathBuf>, Status> {
        match checked {
            Checked::Cache(folder) => self.clean_cache(step, &folder).map(|()| None),
            Checked::Build(proof) => self.remove_build_folder(step, proof),
        }
    }

    /// Reads the folder, clears it and cleans it. Nothing may come between the last two.
    fn clean_cache(&self, step: &Step, folder: &Path) -> Result<(), Status> {
        let fresh = self.facts(folder)?;
        let cleared = guard::clear(&step.target, fresh, self.policy).map_err(refused)?;
        self.perform(&step.operation, cleared)
            .map_err(Status::Failed)
    }

    /// What is at the path now.
    fn facts(&self, path: &Path) -> Result<PathFacts, Status> {
        let facts = self.read.paths.facts(path);
        facts.map_err(|error| Status::Skipped(unreadable(error)))
    }

    fn perform(&self, operation: &Operation, target: ClearedPath) -> Result<(), PortError> {
        match operation {
            Operation::Trash => self.write.remover.trash_contents(target),
            Operation::Delete => self.write.remover.delete_contents(target),
            Operation::Command(command) => self.write.tools.run(command, target),
        }
    }
}

fn refused(refusal: Refusal) -> Status {
    Status::Skipped(Hold::Refused(refusal))
}

/// Why a folder that was there at the scan cannot be read now.
fn unreadable(error: PortError) -> Hold {
    // Gone since then: nothing was removed here, so the step may not count as done.
    if error == PortError::NotFound {
        return Hold::Refused(Refusal::ChangedSinceScan);
    }
    Hold::Unreadable(error)
}

fn outcome(step: Step, status: Status, moved_to: Option<PathBuf>) -> Outcome {
    Outcome {
        rule: step.rule_id().clone(),
        target: step.target,
        status,
        moved_to,
    }
}
