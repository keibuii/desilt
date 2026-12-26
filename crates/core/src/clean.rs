//! Carries out a plan. [`execute`] is the only function of the program that leads to a
//! removal.
//!
//! The user may have left the plan open for a long time, so each step is checked again, and
//! when something is unknown it is left alone.

use std::path::{Path, PathBuf};

use crate::checks::{content_hold, holds_by_content, locate_hold, measure, rule_holds, use_hold};
use crate::guard::{self, ApprovedPath, ClearedPath, Policy, Refusal};
use crate::plan::{Operation, Plan, Step};
use crate::ports::{PortError, ReadPorts, WritePorts};
use crate::rule::{Action, RuleId};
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

impl Run<'_> {
    /// A step is logged from the moment nothing but the last look at its path is left.
    fn run_step(&self, step: Step) -> Outcome {
        match self.start(&step) {
            Err(status) => outcome(step, status),
            Ok(folder) => {
                let status = self.remove(&step, &folder);
                let outcome = outcome(step, status);
                self.write.journal.finished(&outcome);
                outcome
            }
        }
    }

    /// Checks the step and then logs it. Returns the folder to read right before the removal.
    fn start(&self, step: &Step) -> Result<PathBuf, Status> {
        let folder = self.check(step).map_err(Status::Skipped)?;
        self.write.journal.started(step).map_err(Status::Failed)?;
        Ok(folder)
    }

    /// Asks again what the survey asked, the slow walk first. Returns the folder to read
    /// right before the removal.
    ///
    /// [`Hold::Overlaps`] is not asked again: a step's folder is fixed by its path and
    /// identity, and [`build`](crate::plan::build) leaves out every item that is held.
    fn check(&self, step: &Step) -> Result<PathBuf, Hold> {
        self.check_content(step)?;
        if let Some(hold) = rule_holds(&step.rule, self.read).next() {
            return Err(hold);
        }
        let approved = step.target.as_path().to_owned();
        if let Some(hold) = use_hold(std::slice::from_ref(&approved), self.read) {
            return Err(hold);
        }
        match step.rule.action {
            Action::Trash => Ok(approved),
            Action::Command { .. } => self.relocate(step),
        }
    }

    fn check_content(&self, step: &Step) -> Result<(), Hold> {
        if !holds_by_content(&step.rule) {
            return Ok(());
        }
        let found = measure(&step.rule, &step.target, self.read).map_err(unreadable)?;
        content_hold(&step.rule, &found).map_or(Ok(()), Err)
    }

    /// A command cleans whatever folder its tool uses now, so that folder is asked for again.
    fn relocate(&self, step: &Step) -> Result<PathBuf, Hold> {
        let location = &step.rule.location;
        let found = self.read.locator.locate(location);
        let found = found.map_err(|error| locate_hold(location, error))?;
        match <[PathBuf; 1]>::try_from(found) {
            Ok([folder]) => Ok(folder),
            Err(_) => Err(Hold::Refused(Refusal::ChangedSinceScan)),
        }
    }

    /// Reads the folder, clears it and removes it. Nothing may come between the last two.
    fn remove(&self, step: &Step, folder: &Path) -> Status {
        let fresh = match self.read.paths.facts(folder) {
            Ok(fresh) => fresh,
            Err(error) => return Status::Skipped(unreadable(error)),
        };
        match guard::clear(&step.target, fresh, self.policy) {
            Ok(cleared) => self
                .perform(&step.operation, cleared)
                .map_or_else(Status::Failed, |()| Status::Done),
            Err(refusal) => Status::Skipped(Hold::Refused(refusal)),
        }
    }

    fn perform(&self, operation: &Operation, target: ClearedPath) -> Result<(), PortError> {
        match operation {
            Operation::Trash => self.write.remover.trash_contents(target),
            Operation::Delete => self.write.remover.delete_contents(target),
            Operation::Command(command) => self.write.tools.run(command, target),
        }
    }
}

/// Why a folder that was there at the scan cannot be read now.
fn unreadable(error: PortError) -> Hold {
    // Gone since then: nothing was removed here, so the step may not count as done.
    if error == PortError::NotFound {
        return Hold::Refused(Refusal::ChangedSinceScan);
    }
    Hold::Unreadable(error)
}

fn outcome(step: Step, status: Status) -> Outcome {
    Outcome {
        rule: step.rule.id,
        target: step.target,
        status,
    }
}
