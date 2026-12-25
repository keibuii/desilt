//! The commands of the program. `main` only reads the environment and calls [`run`].

#![cfg(target_os = "macos")]

pub mod args;
pub mod commands;
pub mod render;

use std::io::{self, Write};
use std::process::ExitCode;

use desilt_core::ports::PortError;
use desilt_core::rule::Rule;
use desilt_platform::MacPlatform;

use crate::args::{Args, Command, ScanArgs};
use crate::commands::{explain, scan};

/// What every command works with.
pub struct App {
    pub rules: Vec<Rule>,
    pub platform: MacPlatform,
}

/// Where a command writes, and whether someone can answer it.
pub struct Console<'a> {
    pub out: &'a mut dyn Write,
    pub interactive: bool,
}

/// Why a whole command failed.
#[derive(Debug)]
pub enum AppError {
    /// The command line asked for something that does not exist.
    Usage(String),
    Platform(PortError),
    Output(io::Error),
}

impl From<io::Error> for AppError {
    fn from(error: io::Error) -> Self {
        AppError::Output(error)
    }
}

/// Runs the command that `args` names.
pub fn run(args: Args, app: &App, console: &mut Console<'_>) -> Result<ExitCode, AppError> {
    let command = args
        .command
        .unwrap_or_else(|| Command::Scan(ScanArgs::default()));
    let code = match command {
        Command::Scan(args) => scan::run(&args, app, console)?,
        Command::Explain(args) => explain::run(&args, app, console)?,
    };
    console.out.flush()?;
    Ok(code)
}
