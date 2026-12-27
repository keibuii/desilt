//! The commands of the program. `main` only reads the environment and calls [`run`].

#![cfg(target_os = "macos")]

pub mod args;
pub mod commands;
pub mod prompt;
pub mod render;

use std::io::{self, Write};
use std::process::ExitCode;

use desilt_core::ports::PortError;
use desilt_core::rule::{ProjectRule, Rule};
use desilt_platform::MacPlatform;

use crate::args::{Args, Command, ScanArgs};
use crate::commands::{clean, explain, scan};
use crate::prompt::{Prompt, Unanswered};

/// What every command works with.
pub struct App {
    pub rules: Vec<Rule>,
    /// The rules about build folders, which are looked for only in folders that the user names.
    pub project_rules: Vec<ProjectRule>,
    pub platform: MacPlatform,
}

/// Where a command writes, and whether and how someone can answer it.
pub struct Console<'a> {
    pub out: &'a mut dyn Write,
    pub interactive: bool,
    /// Asked only when `interactive` is true.
    pub prompt: &'a mut dyn Prompt,
}

/// Why a whole command failed.
#[derive(Debug)]
pub enum AppError {
    /// The command line asked for something that does not exist.
    Usage(String),
    Platform(PortError),
    /// `clean` could not write what comes before a removal, so nothing was removed.
    Unshown(io::Error),
    /// No answer could be read, so nothing was removed.
    Prompt(io::Error),
    /// The list to choose from does not fit the terminal, so nothing was asked or removed.
    TooSmall,
    /// The tool that would clean cannot be named, so nothing was removed.
    Tool(PortError),
    /// The right to remove was not given, so nothing was removed.
    Writers(PortError),
    Output(io::Error),
}

impl From<io::Error> for AppError {
    fn from(error: io::Error) -> Self {
        AppError::Output(error)
    }
}

impl From<Unanswered> for AppError {
    fn from(why: Unanswered) -> Self {
        match why {
            Unanswered::TooSmall => AppError::TooSmall,
            Unanswered::Unread(error) => AppError::Prompt(error),
        }
    }
}

/// Runs the command that `args` names.
pub fn run(args: Args, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    let command = args
        .command
        .unwrap_or_else(|| Command::Scan(ScanArgs::default()));
    let code = match command {
        Command::Scan(args) => scan::run(&args, app, console)?,
        // It flushes by itself.
        Command::Clean(args) => return clean::run(&args, app, console),
        Command::Explain(args) => explain::run(&args, app, console)?,
    };
    console.out.flush()?;
    Ok(code)
}
