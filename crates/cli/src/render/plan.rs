//! What `clean` prints before the question: what will be done, and what it costs.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::PathBuf;

use desilt_core::plan::{Operation, Plan, Step};
use desilt_core::rule::OwnerCommand;
use desilt_core::usage::Usage;

use super::{Found, NOT_IN_GIT, only_parts, printable};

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

    /// `emptied` when the folders stay and only what is in them goes.
    fn heading(self, dry_run: bool, emptied: bool) -> String {
        let will = if dry_run { "Would" } else { "Will" };
        let inside = if emptied {
            " what is in these folders"
        } else {
            ""
        };
        let what = match self {
            Fate::Trashed => {
                format!("move{inside} to the Trash (space is freed only once the Trash is emptied)")
            }
            Fate::Deleted => format!("delete for good{inside}"),
            Fate::Cleaned => "clean with its own tool (for good, not through the Trash)".to_owned(),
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
        let groups = groups(view.found, &steps);
        let emptied = groups.iter().flatten().any(|found| found.is_emptied());
        writeln!(out, "\n{}", fate.heading(view.dry_run, emptied))?;
        for group in groups {
            planned(out, &group, &steps, view)?;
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

/// What `steps` are about, in the order of `found`, and all of one rule together.
fn groups<'a>(found: &'a [Found<'a>], steps: &[&Step]) -> Vec<Vec<&'a Found<'a>>> {
    let has_step = |found: &&Found<'_>| {
        let mut steps = steps.iter();
        steps.any(|step| found.is_at(step.rule_id(), &step.target))
    };
    let mut groups: Vec<Vec<&Found<'_>>> = Vec::new();
    for found in found.iter().filter(has_step) {
        let is_own = |group: &&mut Vec<&Found<'_>>| {
            let first = group.first();
            first.is_some_and(|first| first.rule_id() == found.rule_id())
        };
        match groups.iter_mut().find(is_own) {
            Some(group) => group.push(found),
            None => groups.push(vec![found]),
        }
    }
    groups
}

/// One entry of the plan: a cache, or all build folders of one rule.
fn planned(
    out: &mut dyn Write,
    group: &[&Found<'_>],
    steps: &[&Step],
    view: &PlanView<'_>,
) -> io::Result<()> {
    match group {
        [cache] if matches!(cache, Found::Cache(..)) => planned_cache(out, cache, steps, view),
        folders => planned_folders(out, folders, view.dry_run),
    }
}

/// What holds for all of these folders is said once, and then of each what differs.
fn planned_folders(out: &mut dyn Write, folders: &[&Found<'_>], dry_run: bool) -> io::Result<()> {
    let Some(first) = folders.first() else {
        return Ok(());
    };
    // Merged, as folders can share data that only removing both frees.
    let mut usage = Usage::default();
    let targets = folders.iter().flat_map(|found| found.targets());
    targets.for_each(|target| usage.merge(&target.usage));
    let (count, of_each) = match folders.len() {
        1 => (String::new(), ""),
        many => (format!(", {many} folders"), " of each folder"),
    };
    let (name, frees) = (printable(first.name()), frees(dry_run));
    let size = usage.reclaimable().at_least;
    writeln!(out, "  {name}{count}: {frees} at least {size}")?;
    writeln!(out, "    Cost{of_each}: {}", printable(first.cost()))?;
    let mut folders = folders.iter();
    folders.try_for_each(|folder| planned_folder(out, folder))
}

fn planned_folder(out: &mut dyn Write, folder: &Found<'_>) -> io::Result<()> {
    for place in places(folder) {
        writeln!(out, "    {}", printable(&place))?;
    }
    let stays = folder.goes_in_part();
    let stays = stays.then(|| "everything else in it stays".to_owned());
    let size = folder.size();
    let size = size.map(|size| format!("at least {}", size.at_least));
    let outside = folder.is_outside_git().then(|| NOT_IN_GIT.to_owned());
    let notes = size.into_iter().chain(stays).chain(outside);
    let notes = notes.chain(folder.afterwards());
    let notes: Vec<String> = notes.collect();
    writeln!(out, "      {}", printable(&notes.join("; ")))
}

/// The folders that go. Of parts it is the folder they are in, with their names, so that nobody
/// takes a few long paths for all of it.
fn places(found: &Found<'_>) -> Vec<String> {
    if let Found::Build(folder) = found
        && let Some(only) = only_parts(folder)
    {
        return vec![format!("{}, {only}", folder.path.display())];
    }
    let targets = found.targets().iter();
    targets
        .map(|target| target.path.as_path().display().to_string())
        .collect()
}

fn planned_cache(
    out: &mut dyn Write,
    found: &Found<'_>,
    steps: &[&Step],
    view: &PlanView<'_>,
) -> io::Result<()> {
    let is_own = |step: &&Step| found.is_at(step.rule_id(), &step.target);
    let steps: Vec<&Step> = steps.iter().copied().filter(is_own).collect();
    let frees = frees(view.dry_run);
    let size = match found.size() {
        Some(size) => format!("{frees} at least {}", size.at_least),
        None => format!("what it {frees} is known only after cleaning"),
    };
    writeln!(out, "  {}: {size}", printable(found.name()))?;
    for step in &steps {
        let path = step.target.as_path().display().to_string();
        writeln!(out, "    {}", printable(&path))?;
    }
    covers(out, found, view)?;
    if let Some(Operation::Command(command)) = steps.first().map(|step| &step.operation) {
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
