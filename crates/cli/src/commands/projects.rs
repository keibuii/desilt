//! `scan` and `clean` with a folder: looks for build folders in the folders that the user
//! names, and prints them or lets the person choose among them. Only reads: what follows a
//! choice is the same as for caches, in [`clean`](super::clean).

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use desilt_core::guard::Policy;
use desilt_core::projects::{self, BuildFolder, ProjectSurvey};
use desilt_core::{plan, survey};

use crate::args::{CleanArgs, ScanArgs};
use crate::commands::clean::{Findings, Settled, pick, removal};
use crate::prompt::Entry;
use crate::render::{self, Search};
use crate::{App, AppError, Console};

pub fn scan(args: &ScanArgs, app: &App, console: &mut Console<'_>) -> Result<(), AppError> {
    let typed = args.folders.typed();
    let policy = policy(&typed, app)?;
    if !args.json {
        say_searching(console, &policy)?;
    }
    let search = search(&policy, app);
    let found = find(&typed, &policy, app)?;
    if args.json {
        render::json_projects(console.out, &found, search.snapshots)?;
    } else {
        render::projects(console.out, &found, &search)?;
    }
    Ok(())
}

/// Looks for build folders and settles which of them to remove. When that is none, it says why.
/// `None` when the person cancelled.
pub(super) fn settle(
    args: &CleanArgs,
    app: &App,
    console: &mut Console<'_>,
) -> Result<Option<Settled>, AppError> {
    let typed = args.folders.typed();
    let policy = policy(&typed, app)?;
    say_searching(console, &policy)?;
    let search = search(&policy, app);
    let found = find(&typed, &policy, app)?;
    let named = named(&found, &args.only);
    if !found.folders.is_empty() {
        // What can be removed is in the plan, where nobody chooses.
        let list = if lets_the_person_choose(args) {
            render::build_folders
        } else {
            render::left_alone
        };
        list(console.out, &named, found.unreadable, &search)?;
        render::about_named_kinds(console.out, &found, &app.project_rules, &args.only)?;
    }
    let Some(chosen) = choose(args, &named, &search, console)? else {
        return Ok(None);
    };
    let plan = plan::build_for_projects(&chosen, removal(args));
    if plan.steps().is_empty() {
        render::no_build_folder_to_clean(console.out, &found, &named, &search)?;
    }
    let snapshots = search.snapshots;
    Ok(Some(Settled {
        plan,
        findings: Findings::Projects(found, policy.project_roots),
        snapshots,
        // In a folder full of projects something is held nearly always.
        held: false,
    }))
}

/// The policy for a search in the folders that the user named.
fn policy(typed: &[PathBuf], app: &App) -> Result<Policy, AppError> {
    let home = &app.platform.policy().home;
    let policy = app.platform.policy_with_projects(typed);
    policy.map_err(|error| AppError::Usage(render::root_error(&error, home)))
}

/// The search can take long, and so can the question about snapshots in [`search`], so this has
/// to be seen before both.
fn say_searching(console: &mut Console<'_>, policy: &Policy) -> io::Result<()> {
    render::searching(console.out, &policy.project_roots, &policy.home)?;
    console.out.flush()
}

/// What the lines about a search with this policy share. To be asked before the search, as
/// [`survey::has_snapshots`] says.
fn search<'a>(policy: &'a Policy, app: &App) -> Search<'a> {
    Search {
        home: &policy.home,
        roots: &policy.project_roots,
        snapshots: survey::has_snapshots(&app.platform.read_ports()),
        now: SystemTime::now(),
    }
}

/// Asks every rule, also when only some were named: another one may hold the same folder.
fn find(typed: &[PathBuf], policy: &Policy, app: &App) -> Result<ProjectSurvey, AppError> {
    let read = app.platform.read_ports();
    let found = projects::survey(&app.project_rules, policy, &read);
    found.map_err(|(root, problem)| {
        let typed = as_typed(&root, policy, typed);
        AppError::Usage(render::root_problem(typed, &problem, &policy.home))
    })
}

/// How the user wrote `root`, which `policy` spells as the disk does.
fn as_typed<'a>(root: &'a Path, policy: &Policy, typed: &'a [PathBuf]) -> &'a Path {
    let mut both = policy.project_roots.iter().zip(typed);
    let found = both.find(|(real, _)| *real == root);
    found.map_or(root, |(_, typed)| typed)
}

/// The folders of the named kinds, or all of them when none is named.
fn named<'a>(found: &'a ProjectSurvey, ids: &[String]) -> Vec<&'a BuildFolder> {
    let is_named = |folder: &&BuildFolder| ids.is_empty() || ids.contains(&folder.rule.id.0);
    found.folders.iter().filter(is_named).collect()
}

/// Unlike with caches, also when some are named: a kind can have many folders.
fn lets_the_person_choose(args: &CleanArgs) -> bool {
    !args.yes && !args.dry_run
}

/// All that nothing holds, when there is nobody to choose. `None` when the person cancelled, or
/// chose nothing.
fn choose<'a>(
    args: &CleanArgs,
    named: &[&'a BuildFolder],
    search: &Search<'_>,
    console: &mut Console<'_>,
) -> Result<Option<Vec<&'a BuildFolder>>, AppError> {
    let free = named.iter().filter(|folder| folder.hold.is_none());
    let offered: Vec<&BuildFolder> = free.copied().collect();
    if offered.is_empty() || !lets_the_person_choose(args) {
        return Ok(Some(offered));
    }
    let entry = |folder: &BuildFolder| Entry {
        label: render::build_folder_choice(folder, search),
        checked: false,
    };
    pick(&offered, entry, console)
}
