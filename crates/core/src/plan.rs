//! Turns what the user chose into the steps of a cleaning. Nothing here touches the disk.

use crate::guard::ApprovedPath;
use crate::projects::BuildFolder;
use crate::rule::{Action, OwnerCommand, ProjectRule, Recipe, Rule, RuleId};
use crate::survey::{Item, Survey, Target};
use crate::usage::{Reclaimable, Usage};

/// Where removed files go. Only trash rules and build folders have the choice.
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

/// What the folder of a step is, with the rule that found it. It decides what is asked again
/// before the removal, and what is removed.
#[derive(Debug, Clone)]
pub enum Subject {
    /// A cache, which is emptied or left to its tool.
    Cache(Rule),
    /// A folder that a tool built in a project, which is removed whole, and the way to make it
    /// again that the user is shown.
    Build(ProjectRule, Recipe),
    /// A part of such a folder, directly in it, which is removed alone. All else in the folder
    /// around it stays.
    Part(ProjectRule, Recipe),
}

impl Subject {
    /// The id of the rule, of whichever kind.
    pub fn rule_id(&self) -> &RuleId {
        match self {
            Subject::Cache(rule) => &rule.id,
            Subject::Build(rule, _) | Subject::Part(rule, _) => &rule.id,
        }
    }
}

/// One folder to clean.
///
/// No other crate can write one out:
///
/// ```compile_fail
/// use desilt_core::guard::ApprovedPath;
/// use desilt_core::plan::{Operation, Step, Subject};
/// fn make(subject: Subject, operation: Operation, target: ApprovedPath) -> Step {
///     Step { subject, operation, target, expected: None }
/// }
/// ```
///
/// The same names and types compile when a step is only read:
///
/// ```
/// use desilt_core::guard::ApprovedPath;
/// use desilt_core::plan::{Operation, Step, Subject};
/// fn read(step: &Step) -> (&Subject, &Operation, &ApprovedPath) {
///     (&step.subject, &step.operation, &step.target)
/// }
/// ```
#[non_exhaustive]
pub struct Step {
    pub subject: Subject,
    pub operation: Operation,
    pub target: ApprovedPath,
    /// What this folder alone frees. `None` when cleaning keeps a part of it.
    pub expected: Option<Reclaimable>,
}

impl Step {
    /// The id of the rule that found the folder.
    pub fn rule_id(&self) -> &RuleId {
        self.subject.rule_id()
    }
}

/// A rule left out of a plan, as a step of another one cleans all of its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Covered {
    pub rule: RuleId,
    pub by: RuleId,
}

/// Everything a cleaning will do, in order.
///
/// Only [`build`] and [`build_for_projects`] make the steps, and no other crate can change
/// them:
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

/// One step for each folder, or for each of its parts when only these go, in the order they are
/// given and each once. A held one is left out, and so would be one that nothing makes again.
pub fn build_for_projects(chosen: &[&BuildFolder], removal: Removal) -> Plan {
    let mut steps: Vec<Step> = Vec::new();
    // Merged before it is added up, as in `build`.
    let mut usage = Usage::default();
    let free = chosen.iter().filter(|folder| folder.hold.is_none());
    for (subject, target) in free.flat_map(|folder| removable(folder)) {
        let is_same = |step: &Step| step.target.as_path() == target.path.as_path();
        if steps.iter().any(is_same) {
            continue;
        }
        usage.merge(&target.usage);
        steps.push(Step {
            subject,
            operation: without_a_tool(removal),
            target: target.path.clone(),
            expected: Some(target.usage.reclaimable()),
        });
    }
    Plan {
        steps,
        covered: Vec::new(),
        expected: usage.reclaimable(),
    }
}

/// What the steps for a build folder need to know. Nothing when it is not known how to make the
/// folder again.
fn removable(folder: &BuildFolder) -> Vec<(Subject, &Target)> {
    let Some(shown) = &folder.recipe else {
        return Vec::new();
    };
    let subject = if folder.foreign.is_some() {
        Subject::Part
    } else {
        Subject::Build
    };
    let subject = subject(folder.rule.clone(), shown.clone());
    let targets = folder.targets.iter();
    targets.map(|target| (subject.clone(), target)).collect()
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
        subject: Subject::Cache(item.rule.clone()),
        operation: operation(&item.rule, removal),
        target: target.path.clone(),
        expected: (!item.keeps_a_part()).then(|| target.usage.reclaimable()),
    }
}

/// A tool cleans its cache in its own way, whatever the user chose for removed files.
fn operation(rule: &Rule, removal: Removal) -> Operation {
    match (&rule.action, removal) {
        (Action::Command { command, .. }, _) => Operation::Command(command.clone()),
        (Action::Trash, removal) => without_a_tool(removal),
    }
}

fn without_a_tool(removal: Removal) -> Operation {
    match removal {
        Removal::Trash => Operation::Trash,
        Removal::Permanent => Operation::Delete,
    }
}
