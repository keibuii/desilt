//! Every word that is printed. Nothing is coloured, and what comes from the disk cannot
//! control the terminal.
//!
//! This file holds what the lines of a scan, the JSON document and `explain` share.

mod clean;
mod document;
mod explain;
mod lines;
mod projects;
#[cfg(test)]
mod samples;

use std::io::{self, Write};
use std::path::Path;

use desilt_core::guard::Refusal;
use desilt_core::ports::PortError;
use desilt_core::projects::BuildFolder;
use desilt_core::rule::{Precheck, Rule, RuleId, Tier};
use desilt_core::survey::{Hold, Item};
use desilt_core::usage::Reclaimable;

use crate::AppError;

pub use clean::{
    CHOOSE, Cleaned, PlanView, Report, about_named, cancelled, choice, cleaning, looking,
    needs_a_terminal, nothing_to_clean, outcomes, plan, question, unchanged,
};
pub use document::{json, json_projects};
pub use explain::{project_rule, rule};
pub use lines::{item, survey};
pub use projects::{Search, cannot_clean_projects, projects, root_error, root_problem, searching};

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

/// `count` entries that could not be read, in words. `None` when it is none or not known.
fn unread_count(count: Option<u64>) -> Option<String> {
    match count? {
        0 => None,
        1 => Some("1 entry inside could not be read".to_owned()),
        many => Some(format!("{many} entries inside could not be read")),
    }
}

/// What a hold is about, for the parts of its sentence that the hold does not say.
enum Held<'a> {
    /// A cache, with every rule of the scan, as the hold can be about another one.
    Cache(&'a Item, &'a [Rule]),
    Build(&'a BuildFolder),
}

impl Held<'_> {
    /// The programs that may not be running.
    fn running(&self) -> &[String] {
        match self {
            Held::Cache(item, _) => &item.rule.safety.running,
            Held::Build(folder) => &folder.rule.running,
        }
    }

    /// How many entries could not be read, when that number is the whole truth.
    fn unreadable(&self) -> Option<u64> {
        match self {
            Held::Cache(item, _) => item.unreadable(),
            Held::Build(folder) => folder.target.as_ref().map(|target| target.unreadable),
        }
    }

    /// Who should have made what is in it.
    fn maker(&self) -> &str {
        match self {
            // No hold of a cache speaks of it.
            Held::Cache(..) => "its tool",
            Held::Build(folder) => &folder.rule.text.made_by,
        }
    }
}

/// Why an item or a build folder may not be selected, in words that stay true when a check
/// could not be made.
fn hold_message(hold: &Hold, held: &Held<'_>) -> String {
    let fixed = match hold {
        Hold::AppRunning => return running_message(held.running()),
        Hold::Overlaps(other) => return overlap_message(other, held),
        Hold::ToolMissing(tool) => return format!("not checked: {tool} is not installed"),
        Hold::InUse => "skipped while a program runs from this folder",
        Hold::Refused(refusal) => return format!("skipped: {}", refusal_reason(*refusal)),
        Hold::ToolFailed(tool, error) => return tool_message(tool, error),
        Hold::Unreadable(_) => match unread_count(held.unreadable()) {
            Some(count) => return format!("skipped: {count}"),
            None => "skipped: not everything in it could be read",
        },
        Hold::PrecheckFailed(check) => precheck_message(*check),
        Hold::NotVerified => "shown only: removing it has not been tested yet",
        Hold::NoMark => {
            let maker = held.maker();
            return format!("skipped: nothing in it shows that {maker} made it");
        }
        Hold::Foreign(name) => return foreign_message(name, held.maker()),
        Hold::NoRecord => "skipped: nothing here says which packages to install again",
        Hold::SeenByGit => "skipped: Git does not ignore everything in it",
        Hold::GitUnknown(error) => return git_message(error),
        Hold::ProjectInUse => {
            let programs = named_programs(held.running());
            return format!("skipped while {programs} is working in this project");
        }
    };
    fixed.to_owned()
}

fn foreign_message(name: &str, maker: &str) -> String {
    let name = printable(name);
    format!("skipped: it also holds `{name}`, which {maker} did not make")
}

fn git_message(error: &PortError) -> String {
    let cause = printable(&failure_cause("git", error));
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

/// Why the guard refused a path, to follow what was refused.
fn refusal_reason(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Protected => "this folder is protected",
        Refusal::Symlink => "it is a link to another place",
        Refusal::ContainsRepository => "it holds a Git repository",
        Refusal::OtherVolume => "it is on another volume",
        Refusal::NotOwned => "it belongs to another user",
        Refusal::OutsideHome => "it is outside your home folder",
        Refusal::NotACacheFolder => "it is not in a known cache folder",
        Refusal::OutsideProjects => "it is not in a folder that you named",
        Refusal::InACache => "it is in a cache and not in a project",
        Refusal::NotPlainPath => "its path is not a plain one",
        Refusal::ChangedSinceScan => "it changed since the scan",
    }
}

fn running_message(names: &[String]) -> String {
    format!("skipped while {} is running", named_programs(names))
}

/// Up to [`NAMED_AT_MOST`] programs are all named. A longer list would make the line too long,
/// and `explain` has the whole of it.
fn named_programs(names: &[String]) -> String {
    let names = app_names(names);
    match names.as_slice() {
        [first, ..] if names.len() > NAMED_AT_MOST => format!("{first} or a related program"),
        _ => names.join(" or "),
    }
}

fn app_names(names: &[String]) -> Vec<&str> {
    let names = names.iter();
    names
        .map(|name| name.strip_suffix(".app").unwrap_or(name))
        .collect()
}

fn overlap_message(other: &RuleId, held: &Held<'_>) -> String {
    let name = match held {
        Held::Cache(item, rules) if *other != item.rule.id => {
            let named = rules.iter().find(|rule| rule.id == *other);
            named.map_or(other.0.as_str(), |rule| &rule.text.name)
        }
        Held::Cache(..) | Held::Build(_) => {
            return "skipped: its folders lie inside one another".to_owned();
        }
    };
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

/// The message for an id that none of the `known` ones is.
pub fn unknown_rule<'a>(id: &str, known: impl Iterator<Item = &'a RuleId>) -> String {
    let known: Vec<_> = known.map(|id| id.0.as_str()).collect();
    format!(
        "no rule is called `{id}`. Known rules: {}",
        known.join(", ")
    )
}

/// A path as it is shown to a person.
fn shown(path: &Path, home: &Path) -> String {
    let short = match path.strip_prefix(home) {
        Ok(below) if below.as_os_str().is_empty() => "~".to_owned(),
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
