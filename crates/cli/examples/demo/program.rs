//! What the words after `scripts/demo.sh` do.

use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use desilt::args::{Args, Command};
use desilt::prompt::Terminal;
use desilt::{AppError, Console, render};
use desilt_core::rule::{self, Rule, Verified};

use crate::home::Demo;
use crate::projects::untried_note;

const PROJECT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Every rule. One that was not tried yet is unlocked, and the others keep what they say.
pub(crate) fn unlocked() -> Vec<Rule> {
    let mut rules = rule::embedded();
    for rule in &mut rules {
        if rule.evidence.verified == Verified::Pending {
            let text = "not really, unlocked for the demo";
            rule.evidence.verified = Verified::On(text.to_owned());
        }
    }
    rules
}

/// The arguments of the real program, except that `clean` always deletes: macOS moves files
/// to the Trash of the account, whatever home this program was given.
pub(crate) fn parsed(words: &[&str]) -> Result<Args, clap::Error> {
    let mut args = Args::try_parse_from([&["desilt"], words].concat())?;
    if let Some(Command::Clean(clean)) = &mut args.command {
        clean.permanent = true;
    }
    Ok(args)
}

pub(crate) fn main() -> ExitCode {
    start().unwrap_or_else(|error| {
        eprintln!("demo: {error}");
        ExitCode::FAILURE
    })
}

fn start() -> io::Result<ExitCode> {
    // Such a build would lack the check that keeps it out of the home of the account.
    if !cfg!(debug_assertions) {
        return Err(io::Error::other("only a debug build may run the demo"));
    }
    let demo = Demo::new(Path::new(PROJECT))?;
    let words: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["reset"] => fill(&demo).map(|()| ExitCode::SUCCESS),
        ["check"] => check(&demo, &mut io::stdout().lock()),
        _ => run(&demo, &words),
    }
}

fn fill(demo: &Demo) -> io::Result<()> {
    demo.fill()?;
    eprintln!(
        "DEMO: every made-up file is in place, in {}",
        demo.home.display()
    );
    Ok(())
}

/// Never fills the home: that would hide what is lost.
pub(crate) fn check(demo: &Demo, out: &mut dyn Write) -> io::Result<ExitCode> {
    if !demo.is_filled() {
        return Err(io::Error::other(
            "the made-up home is not complete, or an older demo made it; run `reset` first",
        ));
    }
    let all_kept = demo.check(out)?;
    Ok(ExitCode::from(u8::from(!all_kept)))
}

fn run(demo: &Demo, words: &[&str]) -> io::Result<ExitCode> {
    let args = match parsed(words) {
        Ok(args) => args,
        Err(error) => {
            error.print()?;
            return Ok(ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2)));
        }
    };
    if !demo.is_filled() {
        fill(demo)?;
    }
    // Not on stdout, where `--json` prints.
    eprintln!("{}\n", banner(demo, &args));
    let app = demo
        .app()
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    let mut console = Console {
        interactive: io::stdin().is_terminal() && io::stdout().is_terminal(),
        out: &mut io::stdout().lock(),
        prompt: &mut Terminal,
    };
    desilt::run(args, &app, &mut console).or_else(|error| {
        render::error(&mut io::stderr(), &error)?;
        let is_usage = matches!(error, AppError::Usage(_));
        Ok(ExitCode::from(if is_usage { 2 } else { 1 }))
    })
}

fn banner(demo: &Demo, args: &Args) -> String {
    let mut lines = vec![format!(
        "DEMO: a made-up home, {}. Only Firefox counts as running.\n\
         Files are deleted, not moved to your Trash, whatever `explain` says of the real \
         program.\n\
         Where the text says `desilt`, type `scripts/demo.sh`.",
        demo.home.display()
    )];
    if is_about_projects(args) {
        lines.push("Where it says `~/code`, type `target/demo/home/code`.".to_owned());
        let note = untried_note(&rule::embedded_projects());
        lines.extend(note.map(str::to_owned));
    }
    lines.join("\n")
}

fn is_about_projects(args: &Args) -> bool {
    match &args.command {
        Some(Command::Scan(scan)) => !scan.projects.is_empty(),
        Some(Command::Clean(clean)) => !clean.projects.is_empty(),
        Some(Command::Explain(_)) | None => false,
    }
}
