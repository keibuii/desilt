//! `explain`: prints everything about one rule.

use std::process::ExitCode;

use desilt_core::rule;

use crate::args::ExplainArgs;
use crate::{App, AppError, Console, render};

pub fn run(args: &ExplainArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    if let Some(found) = rule::find(&app.rules, &args.id) {
        render::rule(console.out, found)?;
    } else if let Some(found) = rule::find_project(&app.project_rules, &args.id) {
        render::project_rule(console.out, found)?;
    } else {
        let caches = app.rules.iter().map(|rule| &rule.id);
        let projects = app.project_rules.iter().map(|rule| &rule.id);
        let known = caches.chain(projects);
        return Err(AppError::Usage(render::unknown_rule(&args.id, known)));
    }
    Ok(ExitCode::SUCCESS)
}
