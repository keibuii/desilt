//! `clean`: scans, lets the person choose, shows the plan, asks once, removes and reports.
//!
//! Nothing that can change the disk is made before the answer to that question is yes, or
//! `--yes` was given.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use desilt_core::clean::{self, Status};
use desilt_core::plan::{self, Operation, Plan, Removal};
use desilt_core::rule::{self, RuleId};
use desilt_core::survey::{Item, Survey};

use crate::args::CleanArgs;
use crate::commands::scan;
use crate::prompt::Entry;
use crate::render::{self, Layout, PlanView, Report};
use crate::{App, AppError, Console};

const QUESTION: &str = "Clean these now?";
/// The exit code when something that was asked for was not done.
const SOMETHING_LEFT: u8 = 3;

pub fn run(args: &CleanArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    check(args, app, console.interactive)?;
    let rules = scan::in_printed_order(&app.rules);
    let layout = scan::layout(app, &rules);
    let survey = look(args, app, console, &layout)?;
    let held = render::left_alone(console.out, &survey, &args.only, &layout)?;
    let Some(chosen) = choose(args, &survey, console)? else {
        return cancelled(console);
    };
    let plan = plan::build(&survey, &chosen, removal(args));
    if plan.steps().is_empty() {
        render::nothing_to_clean(console.out)?;
    } else {
        show(args, app, console, (&plan, &survey))?;
    }
    if args.dry_run {
        render::unchanged(console.out)?;
        return Ok(code(held));
    }
    if plan.steps().is_empty() {
        return Ok(code(held));
    }
    if !args.yes && !is_confirmed(console)? {
        return cancelled(console);
    }
    let left = remove(plan, app, console, (&survey, &layout))?;
    Ok(code(held || left))
}

/// Refuses, before the scan, arguments that cannot work.
fn check(args: &CleanArgs, app: &App, interactive: bool) -> Result<(), AppError> {
    let mut named = args.only.iter();
    if let Some(unknown) = named.find(|id| rule::find(&app.rules, id).is_none()) {
        return Err(AppError::Usage(render::unknown_rule(unknown, &app.rules)));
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
    (plan, survey): (&Plan, &Survey),
) -> Result<(), AppError> {
    let tools = tool_paths(app, plan)?;
    let view = PlanView {
        plan,
        survey,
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

fn is_confirmed(console: &mut Console<'_>) -> Result<bool, AppError> {
    console.out.flush()?;
    let answer = console.prompt.confirm(QUESTION);
    Ok(answer.map_err(AppError::Prompt)? == Some(true))
}

fn cancelled(console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    render::cancelled(console.out)?;
    Ok(ExitCode::SUCCESS)
}

/// Removes what the plan names and reports it. Says whether a step was not done.
fn remove(
    plan: Plan,
    app: &App,
    console: &mut Console<'_>,
    (survey, layout): (&Survey, &Layout<'_>),
) -> Result<bool, AppError> {
    // Only now, after the yes: this opens the log and reads what is protected.
    let writers = app.platform.open_writers().map_err(AppError::Writers)?;
    let read = app.platform.read_ports();
    let steps = plan.steps().iter();
    let in_trash = steps
        .map(|step| step.operation == Operation::Trash)
        .collect();
    let before = read.space.available().ok();
    let outcomes = clean::execute(plan, writers.policy(), &read, &writers.ports());
    let after = read.space.available().ok();
    let report = Report {
        survey,
        outcomes: &outcomes,
        in_trash,
        free: before.zip(after),
    };
    render::outcomes(console.out, &report, layout)?;
    Ok(outcomes
        .iter()
        .any(|outcome| outcome.status != Status::Done))
}

fn code(something_left: bool) -> ExitCode {
    if something_left {
        ExitCode::from(SOMETHING_LEFT)
    } else {
        ExitCode::SUCCESS
    }
}
