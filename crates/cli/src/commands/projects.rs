//! `scan --projects`: looks for build folders in the folders that the user names, and prints
//! what it finds. Only reads.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use desilt_core::guard::Policy;
use desilt_core::{projects, survey};

use crate::args::ScanArgs;
use crate::render::{self, Search};
use crate::{App, AppError, Console};

pub fn scan(args: &ScanArgs, app: &App, console: &mut Console<'_>) -> Result<(), AppError> {
    let home = &app.platform.policy().home;
    let policy = app.platform.policy_with_projects(&args.projects);
    let policy = policy.map_err(|error| AppError::Usage(render::root_error(&error, home)))?;
    if !args.json {
        render::searching(console.out)?;
        // The search can take long, so this has to be seen before it.
        console.out.flush()?;
    }
    let read = app.platform.read_ports();
    let search = Search {
        home,
        roots: &policy.project_roots,
        snapshots: survey::has_snapshots(&read),
        now: SystemTime::now(),
    };
    let found = projects::survey(&app.project_rules, &policy, &read);
    let found = found.map_err(|(root, problem)| {
        let typed = as_typed(&root, &policy, &args.projects);
        AppError::Usage(render::root_problem(typed, &problem, home))
    })?;
    if args.json {
        render::json_projects(console.out, &found, search.snapshots)?;
    } else {
        render::projects(console.out, &found, &search)?;
    }
    Ok(())
}

/// How the user wrote `root`, which `policy` spells as the disk does.
fn as_typed<'a>(root: &'a Path, policy: &Policy, typed: &'a [PathBuf]) -> &'a Path {
    let mut both = policy.project_roots.iter().zip(typed);
    let found = both.find(|(real, _)| *real == root);
    found.map_or(root, |(_, typed)| typed)
}
