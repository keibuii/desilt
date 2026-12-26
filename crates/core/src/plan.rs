//! Turns what the user chose into the steps of a cleaning. Nothing here touches the disk.

use crate::guard::ApprovedPath;
use crate::rule::{Action, OwnerCommand, Rule, RuleId};
use crate::survey::{Item, Survey, Target};
use crate::usage::{Reclaimable, Usage};

/// Where removed files go. Only trash rules have the choice.
#[derive(Clone, Copy)]
pub enum Removal {
    Trash,
    Permanent,
}

/// What a step does with its folder.
#[derive(Debug, PartialEq, Eq)]
pub enum Operation {
    Trash,
    Delete,
    Command(OwnerCommand),
}

/// One folder to clean.
pub struct Step {
    pub rule: Rule,
    pub operation: Operation,
    pub target: ApprovedPath,
    /// What this folder alone frees. `None` when cleaning keeps a part of it.
    pub expected: Option<Reclaimable>,
}

/// Everything a cleaning will do, in order.
pub struct Plan {
    pub steps: Vec<Step>,
    /// What all steps free together.
    pub expected: Reclaimable,
}

/// The items that are selected before the user chooses.
pub fn preselected(survey: &Survey) -> Vec<RuleId> {
    let items = survey.items.iter().filter(|item| item.is_preselected());
    items.map(|item| item.rule.id.clone()).collect()
}

/// One step for each folder of each chosen item, in the order of the survey. A held item is
/// left out, chosen or not.
pub fn build(survey: &Survey, chosen: &[RuleId], removal: Removal) -> Plan {
    let is_planned = |item: &&Item| item.hold.is_none() && chosen.contains(&item.rule.id);
    let mut steps = Vec::new();
    // Merged before it is added up, as items can share data that only removing both frees.
    let mut usage = Usage::default();
    for item in survey.items.iter().filter(is_planned) {
        for target in &item.targets {
            usage.merge(&target.usage);
            steps.push(step(item, target, removal));
        }
    }
    Plan {
        steps,
        expected: usage.reclaimable(),
    }
}

fn step(item: &Item, target: &Target, removal: Removal) -> Step {
    Step {
        rule: item.rule.clone(),
        operation: operation(&item.rule, removal),
        target: target.path.clone(),
        expected: (!item.keeps_a_part()).then(|| target.usage.reclaimable()),
    }
}

/// A tool cleans its cache in its own way, whatever the user chose for removed files.
fn operation(rule: &Rule, removal: Removal) -> Operation {
    match (&rule.action, removal) {
        (Action::Command { command, .. }, _) => Operation::Command(command.clone()),
        (Action::Trash, Removal::Trash) => Operation::Trash,
        (Action::Trash, Removal::Permanent) => Operation::Delete,
    }
}
