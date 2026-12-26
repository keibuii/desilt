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
///
/// No other crate can write one out:
///
/// ```compile_fail
/// use desilt_core::guard::ApprovedPath;
/// use desilt_core::plan::{Operation, Step};
/// use desilt_core::rule::Rule;
/// fn make(rule: Rule, operation: Operation, target: ApprovedPath) -> Step {
///     Step { rule, operation, target, expected: None }
/// }
/// ```
///
/// The same names and types compile when a step is only read:
///
/// ```
/// use desilt_core::guard::ApprovedPath;
/// use desilt_core::plan::{Operation, Step};
/// use desilt_core::rule::Rule;
/// fn read(step: &Step) -> (&Rule, &Operation, &ApprovedPath) {
///     (&step.rule, &step.operation, &step.target)
/// }
/// ```
#[non_exhaustive]
pub struct Step {
    pub rule: Rule,
    pub operation: Operation,
    pub target: ApprovedPath,
    /// What this folder alone frees. `None` when cleaning keeps a part of it.
    pub expected: Option<Reclaimable>,
}

/// A rule left out of a plan, as a step of another one cleans all of its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Covered {
    pub rule: RuleId,
    pub by: RuleId,
}

/// Everything a cleaning will do, in order.
///
/// Only [`build`] makes the steps, and no other crate can change them:
///
/// ```compile_fail
/// use desilt_core::plan::{Operation, Plan};
/// fn delete_instead(plan: &mut Plan) {
///     plan.steps[0].operation = Operation::Delete;
/// }
/// ```
///
/// What [`Plan::steps`] gives can be read:
///
/// ```
/// use desilt_core::plan::{Operation, Plan};
/// fn deletes(plan: &mut Plan) -> bool {
///     plan.steps()[0].operation == Operation::Delete
/// }
/// ```
pub struct Plan {
    pub(crate) steps: Vec<Step>,
    covered: Vec<Covered>,
    /// What all steps free together. A step whose `expected` is `None` adds nothing to it.
    pub expected: Reclaimable,
}

impl Plan {
    /// The steps, in the order they are carried out.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The chosen rules that have no step of their own for a folder.
    pub fn covered(&self) -> &[Covered] {
        &self.covered
    }
}

/// The items that are selected before the user chooses.
pub fn preselected(survey: &Survey) -> Vec<RuleId> {
    let items = survey.items.iter().filter(|item| item.is_preselected());
    items.map(|item| item.rule.id.clone()).collect()
}

/// One step for each folder of each chosen item, in the order of the survey. A held item is
/// left out, chosen or not. So is a partial cleaning of a folder that another chosen item
/// cleans in full: the full one covers it, and may remove the folder before its turn.
pub fn build(survey: &Survey, chosen: &[RuleId], removal: Removal) -> Plan {
    let is_planned = |item: &&Item| item.hold.is_none() && chosen.contains(&item.rule.id);
    let planned: Vec<&Item> = survey.items.iter().filter(is_planned).collect();
    let mut steps = Vec::new();
    let mut covered = Vec::new();
    // Merged before it is added up, as items can share data that only removing both frees.
    let mut usage = Usage::default();
    for &item in &planned {
        for target in &item.targets {
            if let Some(by) = covering(&planned, item, target) {
                covered.push(Covered {
                    rule: item.rule.id.clone(),
                    by: by.rule.id.clone(),
                });
                continue;
            }
            usage.merge(&target.usage);
            steps.push(step(item, target, removal));
        }
    }
    Plan {
        steps,
        covered,
        expected: usage.reclaimable(),
    }
}

/// The item of `planned` that cleans all of this folder, of which `item` cleans only a part.
fn covering<'a>(planned: &[&'a Item], item: &Item, target: &Target) -> Option<&'a Item> {
    if !item.keeps_a_part() {
        return None;
    }
    let same = |other: &Target| other.path.as_path() == target.path.as_path();
    let mut full = planned.iter().filter(|other| !other.keeps_a_part());
    full.find(|other| other.targets.iter().any(same)).copied()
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
