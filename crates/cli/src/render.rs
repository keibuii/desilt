//! Every word that is printed. Nothing is coloured, and what comes from the disk cannot
//! control the terminal.
//!
//! This file holds what the lines of a scan, the JSON document and `explain` share.

mod document;
mod explain;
mod lines;

use std::io::{self, Write};
use std::path::Path;

use desilt_core::guard::Refusal;
use desilt_core::rule::{Action, Rule, RuleId, Tier};
use desilt_core::survey::{Hold, Item};
use desilt_core::usage::{Reclaimable, Usage};

use crate::AppError;

pub use document::json;
pub use explain::rule;
pub use lines::{item, survey};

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

fn keeps_a_part(rule: &Rule) -> bool {
    matches!(rule.action, Action::Command { partial: true, .. })
}

fn usage_of(item: &Item) -> Usage {
    let mut usage = Usage::default();
    for target in &item.targets {
        usage.merge(&target.usage);
    }
    usage
}

/// `None` when nothing tells what removing the item would free.
fn size_of(item: &Item) -> Option<Reclaimable> {
    let is_known = !item.targets.is_empty() && !keeps_a_part(&item.rule);
    is_known.then(|| usage_of(item).reclaimable())
}

fn unread(item: &Item) -> Option<String> {
    let count = item.targets.iter().map(|target| target.unreadable);
    match count.fold(0, u64::saturating_add) {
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
        Hold::Unreadable(_) => match unread(item) {
            Some(count) => return format!("skipped: {count}"),
            None => "skipped: not everything in it could be read",
        },
        Hold::PrecheckFailed => "skipped: uv may be set to link packages into its cache",
        Hold::NotVerified => "shown only: removing it has not been tested yet",
    };
    fixed.to_owned()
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
        Refusal::NotPlainPath => "skipped: its path is not a plain one",
        Refusal::ChangedSinceScan => "skipped: it changed since the scan",
    }
}

fn running_message(names: &[String]) -> String {
    let names = app_names(names).join(" or ");
    format!("skipped while {names} is running")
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
    };
    writeln!(out, "{}: {}", desilt_core::APP_NAME, printable(&text))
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

/// Writes out the characters that could move the cursor or reorder the line.
fn printable(text: &str) -> String {
    let steers = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let escape = |c: char| match steers(c) {
        true => c.escape_default().to_string(),
        false => c.to_string(),
    };
    text.chars().map(escape).collect()
}
