//! What `clean` prints: the plan before the question, and what became of it.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::PathBuf;

use desilt_core::APP_NAME;
use desilt_core::clean::{Outcome, Status};
use desilt_core::plan::{Operation, Plan, Step};
use desilt_core::ports::PortError;
use desilt_core::rule::{OwnerCommand, RuleId, Tier};
use desilt_core::survey::{Hold, Item, Survey, Target};
use desilt_core::usage::{Bytes, Usage};

use super::{Found, Layout, hold_message, listed, printable, size_of};

/// What the lines of a plan are written from.
pub struct PlanView<'a> {
    pub plan: &'a Plan,
    /// What was found, in the order in which it is printed. The plan is about a part of it.
    pub found: &'a [Found<'a>],
    /// The file of each program that the plan runs.
    pub tools: &'a BTreeMap<String, PathBuf>,
    pub dry_run: bool,
}

/// What the report of a cleaning is written from.
pub struct Report<'a> {
    pub found: &'a [Found<'a>],
    pub cleaned: &'a Cleaned,
    /// Snapshots may hold what was removed.
    pub snapshots: bool,
}

/// What a cleaning did, and what was read around it.
pub struct Cleaned {
    pub outcomes: Vec<Outcome>,
    /// Of each step, in the order of the outcomes, whether it moves to the Trash.
    pub in_trash: Vec<bool>,
    /// The free space before and after, when both could be read.
    pub free: Option<(Bytes, Bytes)>,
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

/// What is written above the list to choose from.
pub const CHOOSE: &str = "What to clean. Space turns a line on or off, Enter shows the plan, \
                          Esc cancels";

/// What is asked before anything is removed. `for_good` when something in the plan cannot
/// be got back.
pub fn question(for_good: bool) -> &'static str {
    if for_good {
        "Clean these now, for good where the plan says so?"
    } else {
        "Clean these now?"
    }
}

pub fn looking(out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "Looking for caches, which can take a while...")
}

/// "Nothing" alone would be untrue when caches were found, whether they are held or wait
/// to be named. `named` are the ids that were asked for, or none for all.
pub fn nothing_to_clean(out: &mut dyn Write, survey: &Survey, named: &[String]) -> io::Result<()> {
    if survey.items.is_empty() {
        return writeln!(out, "Nothing to clean.");
    }
    let is_named = |item: &&Item| named.is_empty() || named.contains(&item.rule.id.0);
    let mut items = survey.items.iter().filter(is_named);
    let hold = items.find_map(|item| item.hold.as_ref());
    nothing_now(out, &format!("{APP_NAME} scan"), hold)
}

/// The same for both kinds of finds. `scan` is the command that shows them, and `hold` what
/// holds one of those that were asked for, when anything does.
pub(super) fn nothing_now(out: &mut dyn Write, scan: &str, hold: Option<&Hold>) -> io::Result<()> {
    let why = hold.map_or("", |_| " and why it is left alone");
    writeln!(
        out,
        "Nothing to clean now. `{scan}` shows what was found{why}."
    )
}

pub fn unchanged(out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "Nothing was changed.")
}

pub fn cleaning(out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "\nCleaning...")
}

pub fn cancelled(out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "Cancelled. Nothing was changed.")
}

/// Why `clean` cannot run where nobody can answer. `yes` is what to pass instead of answers.
pub fn needs_a_terminal(yes: &str) -> String {
    format!(
        "there is no terminal to ask in; pass {yes} to clean without being asked, or --dry-run \
         to only see what would be done"
    )
}

/// Why `--yes` alone takes no build folder.
pub fn needs_only() -> String {
    "with --projects, --yes needs --only: name what to remove".to_owned()
}

/// Why the id of a rule for build folders cannot be cleaned by itself.
pub fn needs_projects(id: &str) -> String {
    format!("`{id}` needs --projects <FOLDER>")
}

/// Why the id of a rule for caches does not go with `--projects`, and which ones do.
pub fn not_about_projects<'a>(id: &str, known: impl Iterator<Item = &'a RuleId>) -> String {
    format!(
        "`{id}` is not about projects. For projects: {}",
        listed(known)
    )
}

/// Says of each rule of `named` that is held why it is left alone, and of each whose cache is
/// not on this Mac that it was not found. `true` when one is held.
pub fn about_named(
    out: &mut dyn Write,
    survey: &Survey,
    named: &[String],
    layout: &Layout<'_>,
) -> io::Result<bool> {
    let mut any_held = false;
    // In the order of the rules, and each once, however often it was named.
    let rules = layout.rules.iter();
    for rule in rules.filter(|rule| named.contains(&rule.id.0)) {
        let name = printable(&rule.text.name);
        let Some(item) = survey.items.iter().find(|item| item.rule.id == rule.id) else {
            writeln!(out, "Not found on this Mac: {name}.")?;
            continue;
        };
        if let Some(hold) = &item.hold {
            let why = hold_message(hold, &Found::Cache(item, layout.rules));
            writeln!(out, "Left alone: {name}: {why}")?;
            any_held = true;
        }
    }
    Ok(any_held)
}

/// An item as a line of the list to choose from.
pub fn choice(item: &Item) -> String {
    let size = match size_of(item) {
        Some(size) => format!("at least {}", size.at_least),
        None => "size known only after cleaning".to_owned(),
    };
    let tier = match item.rule.tier {
        Tier::Safe => "",
        Tier::Rebuild => " (REBUILD)",
    };
    printable(&format!("{}, {size}{tier}", item.rule.text.name))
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
fn not_counted(unknown: &[&str]) -> String {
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

/// The steps that were not done, what the others were expected to free, and how to tell.
pub fn outcomes(out: &mut dyn Write, report: &Report<'_>) -> io::Result<()> {
    writeln!(out)?;
    for outcome in &report.cleaned.outcomes {
        not_done(out, outcome, report.found)?;
    }
    let done = report.cleaned.outcomes.iter();
    let done = done.filter(|o| o.status == Status::Done).count();
    let all = report.cleaned.outcomes.len();
    writeln!(out, "Cleaned {done} of {all} folders.")?;
    in_the_trash(out, report)?;
    freed(out, report)?;
    space(out, report)
}

/// The steps that move to the Trash and ended as `wanted` says.
fn any_trash_step(report: &Report<'_>, wanted: impl Fn(&Status) -> bool) -> bool {
    let mut steps = report.cleaned.outcomes.iter().zip(&report.cleaned.in_trash);
    steps.any(|(outcome, &in_trash)| in_trash && wanted(&outcome.status))
}

/// What is in the Trash still takes its room, so it is counted apart from what is gone.
fn in_the_trash(out: &mut dyn Write, report: &Report<'_>) -> io::Result<()> {
    if any_trash_step(report, |status| *status == Status::Done) {
        let (total, _) = done_total(report, true);
        writeln!(out, "Expected in the Trash: at least {total}")?;
        writeln!(out, "Empty the Trash to get this space back.")?;
    }
    if any_trash_step(report, |status| matches!(status, Status::Failed(_))) {
        writeln!(out, "What was moved, if anything, is in the Trash.")?;
    }
    Ok(())
}

/// What was expected from the steps that deleted or cleaned, when one of them was done.
fn freed(out: &mut dyn Write, report: &Report<'_>) -> io::Result<()> {
    let mut steps = report.cleaned.outcomes.iter().zip(&report.cleaned.in_trash);
    if !steps.any(|(outcome, &trashed)| !trashed && outcome.status == Status::Done) {
        return Ok(());
    }
    let (total, unknown) = done_total(report, false);
    let rest = not_counted(&unknown);
    writeln!(
        out,
        "Expected to be freed by deleting and cleaning: at least {total}{rest}"
    )
}

fn not_done(out: &mut dyn Write, outcome: &Outcome, found: &[Found<'_>]) -> io::Result<()> {
    let mut found = found.iter();
    let found = found.find(|found| found.is_at(&outcome.rule, &outcome.target));
    let why = match &outcome.status {
        Status::Done => return Ok(()),
        // The words of `scan` would give the count of the scan, not of now.
        Status::Skipped(Hold::Unreadable(_)) => {
            "skipped: not everything in it could be read".to_owned()
        }
        // It was there at the scan, so "not checked" would not be true.
        Status::Skipped(Hold::ToolMissing(tool)) => {
            format!("skipped: {} is not installed", printable(tool))
        }
        Status::Skipped(hold) => match found {
            Some(found) => hold_message(hold, found),
            None => "skipped".to_owned(),
        },
        Status::Failed(error) => failure(error),
    };
    let name = found.map_or(outcome.rule.0.as_str(), Found::name);
    let path = outcome.target.as_path().display().to_string();
    let (name, path) = (printable(name), printable(&path));
    writeln!(out, "Not done: {name}, {path}: {why}")
}

/// Each error says by itself what was removed before it, except a tool that was stopped:
/// the same error is given for a tool that was only asked something.
fn failure(error: &PortError) -> String {
    let said = printable(&error.to_string());
    match error {
        PortError::TimedOut(_) => format!("failed: {said}; part of it may already be removed"),
        PortError::NotFound
        | PortError::Denied
        | PortError::ToolMissing(_)
        | PortError::Other(_) => format!("failed: {said}"),
    }
}

/// What the done steps of one kind were expected to free, as measured at the scan, and the
/// names of those that only a tool can size. Merged, as folders can share data that only
/// removing both frees.
fn done_total<'a>(report: &'a Report<'_>, in_trash: bool) -> (Bytes, Vec<&'a str>) {
    let mut usage = Usage::default();
    let mut unknown = Vec::new();
    for (found, target) in done_targets(report, in_trash) {
        if !found.keeps_a_part() {
            usage.merge(&target.usage);
        } else if !unknown.contains(&found.name()) {
            unknown.push(found.name());
        }
    }
    (usage.reclaimable().at_least, unknown)
}

fn done_targets<'a>(
    report: &'a Report<'_>,
    in_trash: bool,
) -> impl Iterator<Item = (&'a Found<'a>, &'a Target)> {
    let found = report.found.iter();
    let targets = found.flat_map(|found| found.targets().iter().map(move |target| (found, target)));
    targets.filter(move |(found, target)| {
        let mut steps = report.cleaned.outcomes.iter().zip(&report.cleaned.in_trash);
        steps.any(|(outcome, &trashed)| {
            trashed == in_trash
                && outcome.status == Status::Done
                && outcome.rule == *found.rule_id()
                && outcome.target.as_path() == target.path.as_path()
        })
    })
}

/// What was moved to the Trash still takes its room, so then nothing is measured.
fn space(out: &mut dyn Write, report: &Report<'_>) -> io::Result<()> {
    let is_touched = |status: &Status| !matches!(status, Status::Skipped(_));
    let mut statuses = report.cleaned.outcomes.iter().map(|o| &o.status);
    if any_trash_step(report, is_touched) || !statuses.any(is_touched) {
        return Ok(());
    }
    let Some((before, after)) = report.cleaned.free else {
        return writeln!(out, "Free space could not be read.");
    };
    let grew = Bytes(after.0.saturating_sub(before.0));
    let change = if grew > Bytes(0) {
        format!("grew by {grew}")
    } else {
        "did not grow".to_owned()
    };
    writeln!(
        out,
        "Free space {change} while cleaning; other programs change it too."
    )?;
    if report.snapshots {
        writeln!(
            out,
            "Local snapshots may hold what was removed, so free space may not grow at once."
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use desilt_core::guard::{self, ApprovedPath, FileIdentity, PathFacts, Policy, Refusal};

    use super::*;

    const EMPTY_THE_TRASH: &str = "Empty the Trash to get this space back.\n";

    fn folder() -> ApprovedPath {
        let policy = Policy {
            home: PathBuf::from("/Users/u"),
            home_device: 1,
            protected: Vec::new(),
            cache_roots: vec![PathBuf::from("/Users/u/Library/Caches")],
            cache_folders: Vec::new(),
            project_roots: Vec::new(),
        };
        let facts = PathFacts {
            path: PathBuf::from("/Users/u/Library/Caches/a"),
            identity: FileIdentity {
                device: 1,
                inode: 1,
            },
            crosses_symlink: false,
            owned_by_user: true,
        };
        guard::approve(facts, &policy).unwrap()
    }

    /// The report of one step that ended so.
    fn told(status: Status, in_trash: bool, snapshots: bool) -> String {
        let space = Space {
            snapshots,
            free: Some((Bytes(10), Bytes(10))),
        };
        told_with(status, in_trash, space)
    }

    /// What is known about the free space of the disk.
    struct Space {
        snapshots: bool,
        /// Before and after cleaning, when it could be read.
        free: Option<(Bytes, Bytes)>,
    }

    fn told_with(status: Status, in_trash: bool, space: Space) -> String {
        let cleaned = Cleaned {
            outcomes: vec![Outcome {
                rule: RuleId("a".to_owned()),
                target: folder(),
                status,
                moved_to: None,
            }],
            in_trash: vec![in_trash],
            free: space.free,
        };
        let report = Report {
            found: &[],
            cleaned: &cleaned,
            snapshots: space.snapshots,
        };
        let mut out = Vec::new();
        outcomes(&mut out, &report).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn unsnapshotted(free: Option<(Bytes, Bytes)>) -> Space {
        Space {
            snapshots: false,
            free,
        }
    }

    const WHAT_WAS_MOVED: &str = "What was moved, if anything, is in the Trash.\n";

    #[test]
    fn says_to_empty_the_trash_only_when_something_surely_went_there() {
        let done = told(Status::Done, true, false);
        let in_order = format!("Expected in the Trash: at least 0 B\n{EMPTY_THE_TRASH}");
        assert!(done.ends_with(&in_order), "{done}");
        assert!(!done.contains("freed"), "{done}");

        let failed = told(Status::Failed(PortError::Denied), true, false);
        assert!(failed.ends_with(WHAT_WAS_MOVED), "{failed}");
        assert!(!failed.contains("Empty the Trash"), "{failed}");

        let skipped = Status::Skipped(Hold::Refused(Refusal::Protected));
        let skipped = told(skipped, true, false);
        assert!(!skipped.contains("Trash"), "{skipped}");

        for told in [done, failed, skipped] {
            assert!(!told.contains("Free space"), "{told}");
        }
    }

    #[test]
    fn asks_for_good_unless_all_goes_to_the_trash() {
        assert_eq!(question(false), "Clean these now?");
        assert!(question(true).contains("for good"));
    }

    #[test]
    fn counts_what_was_deleted_apart_from_what_is_in_the_trash() {
        let done = told(Status::Done, false, false);

        assert!(
            done.contains("Expected to be freed by deleting and cleaning: at least 0 B\n"),
            "{done}"
        );
        assert!(!done.contains("Trash"), "{done}");
    }

    #[test]
    fn never_says_that_free_space_shrank() {
        for (before, after) in [(2_000, 1_000), (1_000, 1_000)] {
            let free = Some((Bytes(before), Bytes(after)));

            let told = told_with(Status::Done, false, unsnapshotted(free));

            assert!(told.contains("Free space did not grow"), "{told}");
            assert!(!told.contains('-'), "{told}");
            assert!(!told.contains("snapshots"), "{told}");
        }
        let free = Some((Bytes(1_000), Bytes(5_001_000)));
        let told = told_with(
            Status::Done,
            false,
            Space {
                snapshots: true,
                free,
            },
        );
        assert!(told.contains("Free space grew by 5 MB"), "{told}");
        assert!(told.contains("Local snapshots"), "{told}");
        let unread = told_with(Status::Done, false, unsnapshotted(None));
        assert!(unread.contains("Free space could not be read"), "{unread}");
    }

    // The other errors say by themselves what they have removed.
    #[test]
    fn adds_to_an_error_only_that_a_stopped_tool_may_have_removed_a_part() {
        let part = "part of it may already be removed";
        let stopped = told(
            Status::Failed(PortError::TimedOut("uv".to_owned())),
            false,
            false,
        );
        assert!(
            stopped.contains(&format!("failed: `uv` did not finish in time; {part}\n")),
            "{stopped}"
        );
        for error in [
            PortError::Other("broken \u{1b}[2J".to_owned()),
            PortError::ToolMissing("uv".to_owned()),
            PortError::Denied,
            PortError::NotFound,
        ] {
            let told = told(Status::Failed(error), false, false);

            assert!(!told.contains(part), "{told}");
            assert!(!told.contains('\u{1b}'), "{told}");
            assert!(told.contains("Cleaned 0 of 1 folders."), "{told}");
            assert!(!told.contains("Expected"), "{told}");
        }
    }
}
