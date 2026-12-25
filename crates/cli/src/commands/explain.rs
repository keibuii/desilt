//! `explain`: prints everything about one rule.

use std::process::ExitCode;

use desilt_core::rule;

use crate::args::ExplainArgs;
use crate::{App, AppError, Console, render};

pub fn run(args: &ExplainArgs, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    let Some(found) = rule::find(&app.rules, &args.id) else {
        return Err(AppError::Usage(render::unknown_rule(&args.id, &app.rules)));
    };
    render::rule(console.out, found)?;
    Ok(ExitCode::SUCCESS)
}
