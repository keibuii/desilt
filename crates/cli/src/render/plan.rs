//! What `clean` prints before the question: what will be done, and what it costs.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::PathBuf;

use desilt_core::plan::{Operation, Plan, Step};
use desilt_core::rule::OwnerCommand;

use super::{Found, printable};

/// What the lines of a plan are written from.
pub struct PlanView<'a> {
    pub plan: &'a Plan,
    /// What was found, in the order in which it is printed. The plan is about a part of it.
    pub found: &'a [Found<'a>],
    /// The file of each program that the plan runs.
    pub tools: &'a BTreeMap<String, PathBuf>,
    pub dry_run: bool,
}

/// What happens to the folders of a step. The plan is printed in this order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Trashed,
    Deleted,
    Cleaned,
}

impl Fate {
    fn of(step: &Step) -> Fate {
        match step.operation {
            Operation::Trash => Fate::Trashed,
            Operation::Delete => Fate::Deleted,
            Operation::Command(_) => Fate::Cleaned,
        }
    }

    fn heading(self, dry_run: bool) -> String {
        let will = if dry_run { "Would" } else { "Will" };
        let what = match self {
            Fate::Trashed => "move to the Trash (space is freed only once the Trash is emptied)",
            Fate::Deleted => "delete for good",
            Fate::Cleaned => "clean with its own tool (for good, not through the Trash)",
        };
        format!("{will} {what}")
    }
}

/// What will be done, or would be with `--dry-run`. Paths are written whole.
pub fn plan(out: &mut dyn Write, view: &PlanView<'_>) -> io::Result<()> {
    for fate in [Fate::Trashed, Fate::Deleted, Fate::Cleaned] {
        let steps = view.plan.steps().iter();
        let steps: Vec<&Step> = steps.filter(|step| Fate::of(step) == fate).collect();
        if steps.is_empty() {
            continue;
        }
        writeln!(out, "\n{}", fate.heading(view.dry_run))?;
        for found in view.found {
            let is_own = |step: &&Step| found.is_at(step.rule_id(), &step.target);
            let own: Vec<&Step> = steps.iter().copied().filter(is_own).collect();
            planned(out, found, &own, view)?;
        }
    }
    let frees = frees(view.dry_run);
    let total = view.plan.expected.at_least;
    let rest = not_counted(&planned_unknown(view));
    writeln!(out, "\nIn all: {frees} at least {total}{rest}")
}

fn frees(dry_run: bool) -> &'static str {
    if dry_run { "would free" } else { "frees" }
}

/// The names of what is planned and whose size is known only after cleaning.
fn planned_unknown<'a>(view: &PlanView<'a>) -> Vec<&'a str> {
    let steps = view.plan.steps();
    let is_planned =
        |found: &&Found<'_>| steps.iter().any(|step| step.rule_id() == found.rule_id());
    let unknown = view.found.iter().filter(|found| found.keeps_a_part());
    unknown.filter(is_planned).map(Found::name).collect()
}

/// What a total leaves out, by name.
pub(super) fn not_counted(unknown: &[&str]) -> String {
    if unknown.is_empty() {
        return String::new();
    }
    format!(", not counting {}", printable(&unknown.join(" and ")))
}

/// One entry of the plan. Nothing when it has no step here.
fn planned(
    out: &mut dyn Write,
    found: &Found<'_>,
    steps: &[&Step],
    view: &PlanView<'_>,
) -> io::Result<()> {
    let Some(first) = steps.first() else {
        return Ok(());
    };
    let frees = frees(view.dry_run);
    let size = match found.size() {
        Some(size) => format!("{frees} at least {}", size.at_least),
        None => format!("what it {frees} is known only after cleaning"),
    };
    writeln!(out, "  {}: {size}", printable(found.name()))?;
    for step in steps {
        let path = step.target.as_path().display().to_string();
        writeln!(out, "    {}", printable(&path))?;
    }
    covers(out, found, view)?;
    if let Operation::Command(command) = &first.operation {
        runs(out, command, view.tools)?;
    }
    consequences(out, found)
}

/// Names each rule that has no step of its own, as the step of `found` cleans its folder.
fn covers(out: &mut dyn Write, found: &Found<'_>, view: &PlanView<'_>) -> io::Result<()> {
    let covered = view.plan.covered().iter();
    for left_out in covered.filter(|covered| covered.by == *found.rule_id()) {
        let mut others = view.found.iter();
        if let Some(other) = others.find(|other| *other.rule_id() == left_out.rule) {
            writeln!(out, "    Covers: {}", printable(other.name()))?;
        }
    }
    Ok(())
}

fn runs(
    out: &mut dyn Write,
    command: &OwnerCommand,
    tools: &BTreeMap<String, PathBuf>,
) -> io::Result<()> {
    let program = tools.get(&command.program);
    let program = program.map_or_else(
        || command.program.clone(),
        |path| path.display().to_string(),
    );
    let line = format!("{program} {}", command.args.join(" "));
    writeln!(out, "    runs: {}", printable(&line))
}

/// What the removal costs, and what is left to do, to be read before the question.
fn consequences(out: &mut dyn Write, found: &Found<'_>) -> io::Result<()> {
    writeln!(out, "    Cost: {}", printable(found.cost()))?;
    if let Some(what) = found.afterwards() {
        writeln!(out, "    {}", printable(&what))?;
    }
    Ok(())
}
