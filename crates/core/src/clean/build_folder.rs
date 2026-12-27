//! Checks one build folder again, and removes it whole.
//!
//! The survey asked about many folders together, and maybe long ago. Here everything is asked
//! about this one alone. The slow walk comes first, so that the answers that decide are as fresh
//! as they can be.

use std::path::PathBuf;
use std::slice;

use super::{Run, Status, refused, unreadable};
use crate::checks::{inside_hold, project_hold, project_of, use_hold};
use crate::evidence::{Proof, prove};
use crate::guard::{ApprovedPath, clear_build_folder};
use crate::plan::{Operation, Removal, Step};
use crate::rule::{ProjectRule, Recipe};
use crate::survey::Hold;

impl Run<'_> {
    /// Asks again all that the survey asked, and gives the proof that every answer was right.
    /// `shown` is how the folder is made again by what the user has read.
    pub(super) fn check_build_folder(
        &self,
        rule: &ProjectRule,
        shown: &Recipe,
        target: &ApprovedPath,
    ) -> Result<Proof, Hold> {
        let found = self.read.meter.measure(target).map_err(unreadable)?;
        let hold = inside_hold(&found).or_else(|| self.hold_by_programs(rule, target));
        if let Some(hold) = hold {
            return Err(hold);
        }
        let proof = prove(rule, shown, target.as_path(), self.read)?;
        // Once more: Git can take seconds, and a build may have been started meanwhile. The first
        // time only tells quickly that a project is busy.
        self.hold_by_programs(rule, target).map_or(Ok(proof), Err)
    }

    /// Whether a program uses the folder, or works in its project.
    fn hold_by_programs(&self, rule: &ProjectRule, target: &ApprovedPath) -> Option<Hold> {
        let folder = target.as_path().to_owned();
        let repository = match self.read.git.repository_of(&folder) {
            Ok(repository) => repository,
            Err(error) => return Some(Hold::GitUnknown(error)),
        };
        let project = project_of(rule, &folder, repository.as_deref());
        let works_there = || project_hold(&rule.running, project, self.read);
        use_hold(slice::from_ref(&folder), self.read).or_else(works_there)
    }

    /// Reads the folder, clears it with the proof and removes it. Nothing may come between the
    /// last two. Returns where it lies in the Trash now, if the system says so.
    pub(super) fn remove_build_folder(
        &self,
        step: &Step,
        proof: Proof,
    ) -> Result<Option<PathBuf>, Status> {
        let fresh = self.facts(step.target.as_path())?;
        let cleared = clear_build_folder(&step.target, fresh, proof, self.policy);
        let cleared = cleared.map_err(refused)?;
        let removed = match way(&step.operation) {
            Removal::Trash => self.write.remover.trash_folder(cleared),
            Removal::Permanent => self.write.remover.delete_folder(cleared).map(|()| None),
        };
        removed.map_err(Status::Failed)
    }
}

/// Where the folder goes. No plan has a command for a build folder. Should one come about all the
/// same, the mistake ends where it can be undone.
fn way(operation: &Operation) -> Removal {
    match operation {
        Operation::Delete => Removal::Permanent,
        Operation::Trash | Operation::Command(_) => Removal::Trash,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rule::OwnerCommand;

    #[test]
    fn deletes_only_what_was_planned_as_a_deletion() {
        let command = Operation::Command(OwnerCommand {
            program: "npm".to_owned(),
            args: vec!["cache".to_owned(), "clean".to_owned()],
        });

        assert!(matches!(way(&Operation::Delete), Removal::Permanent));
        assert!(matches!(way(&Operation::Trash), Removal::Trash));
        assert!(matches!(way(&command), Removal::Trash));
    }
}
