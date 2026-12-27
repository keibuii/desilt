//! Every word that is printed. Nothing is coloured, and what comes from the disk cannot
//! control the terminal.
//!
//! This file holds what the lines of a scan, the JSON document and `explain` share.

mod clean;
mod document;
mod explain;
mod lines;

use std::io::{self, Write};
use std::path::Path;

use desilt_core::guard::Refusal;
use desilt_core::ports::PortError;
use desilt_core::rule::{Precheck, Rule, RuleId, Tier};
use desilt_core::survey::{Hold, Item};
use desilt_core::usage::Reclaimable;

use crate::AppError;

pub use clean::{
    CHOOSE, Cleaned, PlanView, Report, about_named, cancelled, choice, cleaning, looking,
    needs_a_terminal, nothing_to_clean, outcomes, plan, question, unchanged,
};
pub use document::json;
pub use explain::rule;
pub use lines::{item, survey};

/// The most programs that the sentence about running ones names.
const NAMED_AT_MOST: usize = 3;

/// What the lines of one scan share.
pub struct Layout<'a> {
    /// Written as `~`.
    pub home: &'a Path,
    /// Every rule of this scan, which gives the column width and the names of other rules.
    pub rules: &'a [Rule],
    /// Snapshots may hold what is removed.
    pub snapshots: bool,
}

fn group(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "SAFE: comes back by itself",
        Tier::Rebuild => "REBUILD: you may have to download or build again",
    }
}

/// `None` when nothing tells what removing the item would free.
fn size_of(item: &Item) -> Option<Reclaimable> {
    let is_known = !item.targets.is_empty() && !item.keeps_a_part();
    is_known.then(|| item.usage().reclaimable())
}

/// How many entries could not be read, when that number is the whole truth.
fn unread_count(item: &Item) -> Option<String> {
    match item.unreadable()? {
        0 => None,
        1 => Some("1 entry inside could not be read".to_owned()),
        many => Some(format!("{many} entries inside could not be read")),
    }
}

/// Why an item may not be selected, in words that stay true when a check could not be made.
fn hold_message(hold: &Hold, item: &Item, rules: &[Rule]) -> String {
    let rule = &item.rule;
    let fixed = match hold {
        Hold::AppRunning => return running_message(&rule.safety.running),
        Hold::Overlaps(other) if *other != rule.id => return overlap_message(other, rules),
        Hold::ToolMissing(tool) => return format!("not checked: {tool} is not installed"),
        Hold::Overlaps(_) => "skipped: its folders lie inside one another",
        Hold::InUse => "skipped while a program runs from this folder",
        Hold::Refused(refusal) => refusal_message(*refusal),
        Hold::ToolFailed(tool, error) => return tool_message(tool, error),
        Hold::Unreadable(_) => match unread_count(item) {
            Some(count) => return format!("skipped: {count}"),
            None => "skipped: not everything in it could be read",
        },
        Hold::PrecheckFailed(check) => precheck_message(*check),
        Hold::NotVerified => "shown only: removing it has not been tested yet",
        Hold::NoMark => "skipped: nothing in it shows which tool made it",
        Hold::Foreign(name) => return foreign_message(name),
        Hold::NoRecord => "skipped: nothing beside it says what to install again",
        Hold::SeenByGit => "skipped: Git does not ignore everything in it",
        Hold::GitUnknown(error) => return git_message(error),
        Hold::ProjectInUse => "skipped while a program works in its project",
    };
    fixed.to_owned()
}

fn foreign_message(name: &str) -> String {
    let name = printable(name);
    format!("skipped: it also holds `{name}`, which its tool is not known to make")
}

fn git_message(error: &PortError) -> String {
    let cause = printable(&error.to_string());
    format!("skipped: Git could not say whether it ignores this: {cause}")
}

/// Each check has its own sentence, so that a new one cannot borrow another's.
fn precheck_message(check: Precheck) -> &'static str {
    match check {
        Precheck::UvLinkModeNotSymlink => "skipped: uv may be set to link packages into its cache",
        Precheck::NoGoFuzzInputs => "skipped: it may hold fuzzing inputs, which Go keeps",
        // Shown for an older pnpm, and also when it did not say its version.
        Precheck::Pnpm12_23OrLater => {
            "skipped: it needs pnpm 12.23 or later, which could not be confirmed"
        }
    }
}

fn tool_message(tool: &str, error: &PortError) -> String {
    let cause = printable(&failure_cause(tool, error));
    format!("skipped: {tool} did not say where its cache is: {cause}")
}

/// The error without the name of the tool, which the sentence has said already.
fn failure_cause(tool: &str, error: &PortError) -> String {
    let text = match error {
        PortError::TimedOut(_) => return "it did not answer in time".to_owned(),
        PortError::NotFound
        | PortError::Denied
        | PortError::ToolMissing(_)
        | PortError::Other(_) => error.to_string(),
    };
    if let Some(rest) = text.strip_prefix(&format!("`{tool}` failed: ")) {
        return rest.to_owned();
    }
    match text.strip_prefix(&format!("`{tool}` ")) {
        Some(rest) => format!("it {rest}"),
        None => text,
    }
}

fn refusal_message(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Protected => "skipped: this folder is protected",
        Refusal::Symlink => "skipped: it is a link to another place",
        Refusal::ContainsRepository => "skipped: it holds a Git repository",
        Refusal::OtherVolume => "skipped: it is on another volume",
        Refusal::NotOwned => "skipped: it belongs to another user",
        Refusal::OutsideHome => "skipped: it is outside your home folder",
        Refusal::NotACacheFolder => "skipped: it is not in a known cache folder",
        Refusal::OutsideProjects => "skipped: it is not in a folder that you named",
        Refusal::InACache => "skipped: it is in a cache and not in a project",
        Refusal::NotPlainPath => "skipped: its path is not a plain one",
        Refusal::ChangedSinceScan => "skipped: it changed since the scan",
    }
}

/// Up to [`NAMED_AT_MOST`] programs are all named. A longer list would make the line too long,
/// and `explain` has the whole of it.
fn running_message(names: &[String]) -> String {
    let names = app_names(names);
    let named = match names.as_slice() {
        [first, ..] if names.len() > NAMED_AT_MOST => format!("{first} or a related program"),
        _ => names.join(" or "),
    };
    format!("skipped while {named} is running")
}

fn app_names(names: &[String]) -> Vec<&str> {
    let names = names.iter();
    names
        .map(|name| name.strip_suffix(".app").unwrap_or(name))
        .collect()
}

fn overlap_message(other: &RuleId, rules: &[Rule]) -> String {
    let named = rules.iter().find(|rule| rule.id == *other);
    let name = named.map_or(other.0.as_str(), |rule| &rule.text.name);
    format!("skipped: shares a folder with {name}")
}

/// Why a whole command failed, and what to do about it.
pub fn error(out: &mut dyn Write, error: &AppError) -> io::Result<()> {
    let text = match error {
        AppError::Usage(text) => text.clone(),
        AppError::Platform(error) => format!("cannot look at this Mac: {error}"),
        AppError::Output(error) => format!("cannot write the result: {error}"),
        AppError::Unshown(error) => {
            format!("cannot write the result, so nothing was removed: {error}")
        }
        AppError::Prompt(error) => {
            format!("could not read your answer, nothing was removed: {error}")
        }
        AppError::Tool(error) => format!("cannot run the tool, nothing was removed: {error}"),
        AppError::Writers(error) => format!("cannot start cleaning, nothing was removed: {error}"),
    };
    writeln!(out, "{}: {}", desilt_core::APP_NAME, printable(&text))
}

/// What is wrong when HOME is empty or not there at all.
pub fn home_not_set() -> String {
    "HOME is not set".to_owned()
}

/// What is wrong with the folder that HOME names.
pub fn unusable_home(home: &Path, error: &PortError) -> String {
    format!("cannot use `{}` as HOME: {error}", home.display())
}

/// The message for an id that no rule has.
pub fn unknown_rule(id: &str, rules: &[Rule]) -> String {
    let known: Vec<_> = rules.iter().map(|rule| rule.id.0.as_str()).collect();
    format!(
        "no rule is called `{id}`. Known rules: {}",
        known.join(", ")
    )
}

/// A path as it is shown to a person.
fn shown(path: &Path, home: &Path) -> String {
    let short = match path.strip_prefix(home) {
        Ok(below) => format!("~/{}", below.display()),
        Err(_) => path.display().to_string(),
    };
    printable(&short)
}

/// Whether `c` could move the cursor or reorder the line.
fn steers(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Writes out the characters that steer a terminal.
fn printable(text: &str) -> String {
    let escape = |c: char| match steers(c) {
        true => c.escape_default().to_string(),
        false => c.to_string(),
    };
    text.chars().map(escape).collect()
}
