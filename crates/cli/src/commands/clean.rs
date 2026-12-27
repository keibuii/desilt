//! `clean`: scans, lets the person choose, shows the plan, asks once, removes and reports.
//!
//! Nothing that can change the disk is made before the answer to that question is yes, or
//! `--yes` was given.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use desilt_core::clean::{self, Outcome, Status};
use desilt_core::plan::{self, Operation, Plan, Removal};
use desilt_core::ports::DiskSpace;
use desilt_core::rule::{self, Rule, RuleId};
use desilt_core::survey::{Item, Survey};

use crate::args::CleanArgs;
use crate::commands::scan;
use crate::prompt::Entry;
use crate::render::{self, Cleaned, Found, Layout, PlanView, Report};
use crate::{App, AppError, Console};

/// The exit code when something that was asked for was not done.
const SOMETHING_LEFT: u8 = 3;

/// Everything that was settled before the question.
struct Settled {
    plan: Plan,
    /// Everything that was found, planned or not.
    findings: Findings,
    /// Snapshots may hold what is removed.
    snapshots: bool,
    /// A rule that was named is held.
    held: bool,
}

/// What was found, of the kind that was asked for.
enum Findings {
    /// With every rule of the scan.
    Caches(Survey, Vec<Rule>),
}

impl Findings {
    /// Each of them, for what is printed about it.
    fn each(&self) -> Vec<Found<'_>> {
        match self {
            Findings::Caches(survey, rules) => {
                let items = survey.items.iter();
                items.map(|item| Found::Cache(item, rules)).collect()
            }
        }
    }
}

/// Where `clean` stands once everything before the removal is over.
enum Next {
    End(ExitCode),
    Remove(Settled),
}

/// Unlike the other commands, this one flushes its output itself: what cannot be written
/// after a removal must not hide how it ended.
pub fn run(args: &CleanArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    check(args, app, console.interactive)?;
    let next = until_yes(args, app, console);
    match next.map_err(|error| unshown(args, error))? {
        Next::End(code) => Ok(code),
        Next::Remove(settled) => remove(settled, app, console),
    }
}

/// An output that cannot be written is a failure of a cleaning: the person has not seen what
/// it says. `--dry-run` only shows, so whoever reads it may stop early, as with `scan`.
fn unshown(args: &CleanArgs, error: AppError) -> AppError {
    match error {
        AppError::Output(cause) if !args.dry_run => AppError::Unshown(cause),
        other => other,
    }
}

/// Everything before the removal: nothing here can change the disk.
fn until_yes(args: &CleanArgs, app: &App, console: &mut Console<'_>) -> Result<Next, AppError> {
    let Some(settled) = settle(args, app, console)? else {
        return cancelled(console);
    };
    let is_empty = settled.plan.steps().is_empty();
    if !is_empty {
        show(args, app, console, &settled)?;
    }
    if args.dry_run {
        render::unchanged(console.out)?;
    } else if !is_empty && !args.yes && !is_confirmed(console, &settled.plan)? {
        return cancelled(console);
    }
    if args.dry_run || is_empty {
        console.out.flush()?;
        return Ok(Next::End(code(settled.held)));
    }
    render::cleaning(console.out)?;
    console.out.flush()?;
    Ok(Next::Remove(settled))
}

/// Looks for the caches and settles which of them to clean. When that is none, it says why.
/// `None` when the person cancelled.
fn settle(
    args: &CleanArgs,
    app: &App,
    console: &mut Console<'_>,
) -> Result<Option<Settled>, AppError> {
    let rules = scan::in_printed_order(&app.rules);
    let layout = scan::layout(app, &rules);
    let snapshots = layout.snapshots;
    let survey = look(args, app, console, &layout)?;
    let held = render::about_named(console.out, &survey, &args.only, &layout)?;
    let Some(chosen) = choose(args, &survey, console)? else {
        return Ok(None);
    };
    let plan = plan::build(&survey, &chosen, removal(args));
    if plan.steps().is_empty() {
        render::nothing_to_clean(console.out, &survey)?;
    }
    Ok(Some(Settled {
        plan,
        findings: Findings::Caches(survey, rules),
        snapshots,
        held,
    }))
}

/// Refuses, before the scan, arguments that cannot work.
fn check(args: &CleanArgs, app: &App, interactive: bool) -> Result<(), AppError> {
    // Going on would clean caches, which is not what was asked for.
    if !args.projects.is_empty() {
        return Err(AppError::Usage(render::cannot_clean_projects()));
    }
    let mut named = args.only.iter();
    if let Some(unknown) = named.find(|id| rule::find(&app.rules, id).is_none()) {
        let known = app.rules.iter().map(|rule| &rule.id);
        return Err(AppError::Usage(render::unknown_rule(unknown, known)));
    }
    if !interactive && !args.yes && !args.dry_run {
        return Err(AppError::Usage(render::needs_a_terminal()));
    }
    Ok(())
}

fn lets_the_person_choose(args: &CleanArgs) -> bool {
    args.only.is_empty() && !args.yes && !args.dry_run
}

/// Surveys every rule, also with `--only`: an item can be held for sharing a folder with
/// another rule. The items are printed only for a person who is about to choose.
fn look(
    args: &CleanArgs,
    app: &App,
    console: &mut Console<'_>,
    layout: &Layout<'_>,
) -> io::Result<Survey> {
    if lets_the_person_choose(args) {
        return scan::print_items(console, app, layout);
    }
    render::looking(console.out)?;
    console.out.flush()?;
    Ok(scan::look(app, layout, &mut |_| {}))
}

/// `None` when the person cancelled, or chose nothing.
fn choose(
    args: &CleanArgs,
    survey: &Survey,
    console: &mut Console<'_>,
) -> Result<Option<Vec<RuleId>>, AppError> {
    if !args.only.is_empty() {
        return Ok(Some(args.only.iter().cloned().map(RuleId).collect()));
    }
    if !lets_the_person_choose(args) {
        return Ok(Some(plan::preselected(survey)));
    }
    let items = survey.items.iter();
    let offered: Vec<&Item> = items.filter(|item| item.hold.is_none()).collect();
    if offered.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let entry = |item: &&Item| Entry {
        label: render::choice(item),
        checked: item.is_preselected(),
    };
    let entries: Vec<_> = offered.iter().map(entry).collect();
    console.out.flush()?;
    let answer = console.prompt.choose(&entries);
    let picked = answer.map_err(AppError::Prompt)?.unwrap_or_default();
    let id = |&at: &usize| offered.get(at).map(|item| item.rule.id.clone());
    let chosen: Vec<_> = picked.iter().filter_map(id).collect();
    Ok((!chosen.is_empty()).then_some(chosen))
}

fn removal(args: &CleanArgs) -> Removal {
    if args.permanent {
        Removal::Permanent
    } else {
        Removal::Trash
    }
}

/// Prints the plan. Fails, with nothing removed, when a tool that it needs cannot be named.
fn show(
    args: &CleanArgs,
    app: &App,
    console: &mut Console<'_>,
    settled: &Settled,
) -> Result<(), AppError> {
    let tools = tool_paths(app, &settled.plan)?;
    let view = PlanView {
        plan: &settled.plan,
        found: &settled.findings.each(),
        tools: &tools,
        dry_run: args.dry_run,
    };
    render::plan(console.out, &view)?;
    Ok(())
}

/// The file of each program that the plan runs.
fn tool_paths(app: &App, plan: &Plan) -> Result<BTreeMap<String, PathBuf>, AppError> {
    let mut paths = BTreeMap::new();
    for step in plan.steps() {
        if let Operation::Command(command) = &step.operation {
            let path = app.platform.tool_path(&command.program);
            paths.insert(command.program.clone(), path.map_err(AppError::Tool)?);
        }
    }
    Ok(paths)
}

fn is_confirmed(console: &mut Console<'_>, plan: &Plan) -> Result<bool, AppError> {
    let mut steps = plan.steps().iter();
    let for_good = steps.any(|step| step.operation != Operation::Trash);
    console.out.flush()?;
    let answer = console.prompt.confirm(render::question(for_good));
    Ok(answer.map_err(AppError::Prompt)? == Some(true))
}

fn cancelled(console: &mut Console<'_>) -> Result<Next, AppError> {
    render::cancelled(console.out)?;
    console.out.flush()?;
    Ok(Next::End(ExitCode::SUCCESS))
}

/// Removes what the plan names and reports it.
fn remove(settled: Settled, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    // Only now, after the yes: this opens the log and reads what is protected.
    let writers = app.platform.open_writers().map_err(AppError::Writers)?;
    let read = app.platform.read_ports();
    let cleaned = carry_out(settled.plan, read.space, |plan| {
        clean::execute(plan, writers.policy(), &read, &writers.ports())
    });
    let report = Report {
        found: &settled.findings.each(),
        cleaned: &cleaned,
        snapshots: settled.snapshots,
    };
    let told = render::outcomes(console.out, &report);
    // The removal is over: a report that cannot be written does not change how it ended.
    let _ = told.and_then(|()| console.out.flush());
    let left = cleaned.outcomes.iter().any(|o| o.status != Status::Done);
    Ok(code(settled.held || left))
}

/// Executes the plan with `execute`, and notes what the report needs: which steps go to the
/// Trash, and the free space before and after.
fn carry_out(
    plan: Plan,
    space: &dyn DiskSpace,
    execute: impl FnOnce(Plan) -> Vec<Outcome>,
) -> Cleaned {
    let steps = plan.steps().iter();
    let in_trash = steps
        .map(|step| step.operation == Operation::Trash)
        .collect();
    let before = space.available().ok();
    let outcomes = execute(plan);
    let after = space.available().ok();
    Cleaned {
        outcomes,
        in_trash,
        free: before.zip(after),
    }
}

fn code(something_left: bool) -> ExitCode {
    if something_left {
        ExitCode::from(SOMETHING_LEFT)
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;

    use desilt_core::guard::{self, FileIdentity, PathFacts, Policy};
    use desilt_core::ports::PortError;
    use desilt_core::rule;
    use desilt_core::survey::Target;
    use desilt_core::usage::{Bytes, Usage};

    use super::*;

    /// A disk that has 1000 bytes more free each time it is asked.
    struct Freeing(Cell<u64>);

    impl DiskSpace for Freeing {
        fn available(&self) -> Result<Bytes, PortError> {
            self.0.set(self.0.get() + 1000);
            Ok(Bytes(self.0.get()))
        }

        fn has_snapshots(&self) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    /// A folder that was never on any disk, approved.
    fn folder() -> Target {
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
        Target {
            path: guard::approve(facts, &policy).unwrap(),
            usage: Usage::default(),
            unreadable: 0,
        }
    }

    /// A survey of one trash rule with that folder.
    fn made_up() -> Survey {
        let text = r#"
id = "a"
os = "macos"
tier = "safe"
action = "trash"
location.paths = ["{user_caches}/a"]

[safety]
running = ["a"]

[text]
name = "A"
recreated_by = "It is filled again"
cost = "Slower"

[evidence]
source = "https://example.com"
verified = "pending"
"#;
        let item = Item {
            rule: rule::parse("a", text).unwrap(),
            targets: vec![folder()],
            hold: None,
            every_path_measured: true,
        };
        Survey {
            items: vec![item],
            unrecognized: Vec::new(),
        }
    }

    #[test]
    fn notes_the_steps_for_the_trash_and_the_space_on_both_sides() {
        for (removal, in_trash) in [(Removal::Trash, true), (Removal::Permanent, false)] {
            let plan = plan::build(&made_up(), &[RuleId("a".to_owned())], removal);
            let disk = Freeing(Cell::new(0));

            let cleaned = carry_out(plan, &disk, |_| Vec::new());

            assert_eq!(cleaned.in_trash, [in_trash]);
            assert_eq!(cleaned.free, Some((Bytes(1000), Bytes(2000))));
        }
    }
}
