//! Every word that is printed. Nothing is coloured, and what comes from the disk cannot
//! control the terminal.
//!
//! This file holds what the lines of a scan, the JSON document and `explain` share.

mod clean;
mod document;
mod explain;
mod lines;
mod plan;
mod projects;
#[cfg(test)]
mod samples;

use std::io::{self, Write};
use std::path::Path;

use desilt_core::APP_NAME;
use desilt_core::guard::{ApprovedPath, Refusal};
use desilt_core::ports::PortError;
use desilt_core::projects::{BuildFolder, Repository};
use desilt_core::rule::{Action, Precheck, Rule, RuleId, Tier};
use desilt_core::survey::{Hold, Item, Target};
use desilt_core::usage::Reclaimable;

use crate::AppError;

pub use clean::{
    CHOOSE, Cleaned, Report, about_named, cancelled, choice, cleaning, looking, needs_a_terminal,
    needs_only, needs_projects, not_about_projects, nothing_to_clean, outcomes, question,
    unchanged,
};
pub use document::{json, json_projects};
pub use explain::{project_rule, rule};
pub use lines::{item, survey};
pub use plan::{PlanView, plan};
pub use projects::{
    Search, about_named_kinds, build_folder_choice, build_folders, left_alone,
    no_build_folder_to_clean, projects, root_error, root_problem, searching,
};

/// The most programs that the sentence about running ones names.
const NAMED_AT_MOST: usize = 3;

/// What is said of a build folder that Git was not asked about.
const NOT_IN_GIT: &str = "not in Git";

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

/// What was found: a cache or a build folder. What is printed about both takes from here what
/// differs between them.
#[derive(Clone, Copy)]
pub enum Found<'a> {
    /// With every rule of the scan, as a hold can be about another one.
    Cache(&'a Item, &'a [Rule]),
    Build(&'a BuildFolder),
}

impl Found<'_> {
    fn rule_id(&self) -> &RuleId {
        match self {
            Found::Cache(item, _) => &item.rule.id,
            Found::Build(folder) => &folder.rule.id,
        }
    }

    fn name(&self) -> &str {
        match self {
            Found::Cache(item, _) => &item.rule.text.name,
            Found::Build(folder) => &folder.rule.text.name,
        }
    }

    fn cost(&self) -> &str {
        match self {
            Found::Cache(item, _) => &item.rule.text.cost,
            Found::Build(folder) => &folder.rule.text.cost,
        }
    }

    /// What the person runs once it is removed, as the plan says it. `None` when it is nothing.
    fn afterwards(&self) -> Option<String> {
        match self {
            Found::Cache(item, _) => {
                let after = item.rule.text.after.as_ref();
                after.map(|after| format!("Afterwards: run `{after}`"))
            }
            // Nothing is planned without one.
            Found::Build(folder) => folder.recipe.as_ref().map(|recipe| {
                let command = &recipe.command;
                format!("to get it back, run `{command}` in the project")
            }),
        }
    }

    fn targets(&self) -> &[Target] {
        match self {
            Found::Cache(item, _) => &item.targets,
            Found::Build(folder) => &folder.targets,
        }
    }

    /// Whether this is what `rule` found at `path`. Neither says it alone: one rule can find many
    /// build folders, and two rules the same cache.
    fn is_at(&self, rule: &RuleId, path: &ApprovedPath) -> bool {
        let mut targets = self.targets().iter();
        self.rule_id() == rule && targets.any(|target| target.path.as_path() == path.as_path())
    }

    /// Whether it is a build folder with no repository around it. Of a cache it is not asked.
    fn is_outside_git(&self) -> bool {
        match self {
            Found::Cache(..) => false,
            Found::Build(folder) => folder.repository == Repository::None,
        }
    }

    /// Whether cleaning keeps a part of it, which is then not measured.
    fn keeps_a_part(&self) -> bool {
        match self {
            Found::Cache(item, _) => item.keeps_a_part(),
            Found::Build(_) => false,
        }
    }

    /// Whether only what is in its folders is removed, and they stay. A build folder or a part of
    /// one goes whole, and what a tool leaves of its cache is not known.
    fn is_emptied(&self) -> bool {
        match self {
            Found::Cache(item, _) => item.rule.action == Action::Trash,
            Found::Build(_) => false,
        }
    }

    /// Whether only parts of a build folder go, as something foreign is in it too.
    fn goes_in_part(&self) -> bool {
        match self {
            Found::Cache(..) => false,
            Found::Build(folder) => folder.foreign.is_some(),
        }
    }

    /// `None` when nothing tells what removing it would free.
    fn size(&self) -> Option<Reclaimable> {
        match self {
            Found::Cache(item, _) => size_of(item),
            Found::Build(folder) => {
                let is_known = !folder.targets.is_empty();
                is_known.then(|| folder.usage().reclaimable())
            }
        }
    }

    /// The programs that may not be running.
    fn running(&self) -> &[String] {
        match self {
            Found::Cache(item, _) => &item.rule.safety.running,
            Found::Build(folder) => &folder.rule.running,
        }
    }

    /// How many entries could not be read, when that number is the whole truth.
    fn unreadable(&self) -> Option<u64> {
        match self {
            Found::Cache(item, _) => item.unreadable(),
            Found::Build(folder) => {
                let is_known = !folder.targets.is_empty();
                is_known.then(|| folder.targets.iter().map(|target| target.unreadable).sum())
            }
        }
    }

    /// Who should have made what is in it.
    fn maker(&self) -> &str {
        match self {
            // No hold of a cache speaks of it.
            Found::Cache(..) => "its tool",
            Found::Build(folder) => &folder.rule.text.made_by,
        }
    }
}

/// Which parts of a build folder would go: "only `debug` and `release`". `None` when it goes
/// whole or not at all.
fn only_parts(folder: &BuildFolder) -> Option<String> {
    let parts = folder.parts()?.into_iter();
    let names = parts.filter_map(Path::file_name);
    let names: Vec<_> = names
        .map(|name| format!("`{}`", printable(&name.to_string_lossy())))
        .collect();
    let (last, others) = names.split_last()?;
    if others.is_empty() {
        return Some(format!("only {last}"));
    }
    Some(format!("only {} and {last}", others.join(", ")))
}

/// Why an item or a build folder may not be selected, in words that stay true when a check
/// could not be made.
fn hold_message(hold: &Hold, found: &Found<'_>) -> String {
    let fixed = match hold {
        Hold::AppRunning => return running_message(found.running()),
        Hold::Overlaps(other) => return overlap_message(other, found),
        Hold::ToolMissing(tool) => return format!("not checked: {tool} is not installed"),
        Hold::InUse => "skipped while a program runs from this folder",
        Hold::Refused(refusal) => return format!("skipped: {}", refusal_reason(*refusal)),
        Hold::ToolFailed(tool, error) => return tool_message(tool, error),
        Hold::Unreadable(_) => match unread_count(found.unreadable()) {
            Some(count) => return format!("skipped: {count}"),
            None => "skipped: not everything in it could be read",
        },
        Hold::PrecheckFailed(check) => precheck_message(*check),
        Hold::NotVerified if found.goes_in_part() => {
            "shown only: removing a part of it has not been tested yet"
        }
        Hold::NotVerified => "shown only: removing it has not been tested yet",
        Hold::NoMark => {
            let maker = found.maker();
            return format!("skipped: nothing in it shows that {maker} made it");
        }
        Hold::Foreign(name) => return foreign_message(name, found.maker()),
        Hold::NoRecord => "skipped: nothing here says which packages to install again",
        Hold::OtherRecord => {
            "skipped: nothing in it shows that the tool of the lockfile beside it installed it"
        }
        Hold::SeveralRecords => {
            "skipped: the files beside it or in a folder above are of more than one tool, and any of these could have installed it"
        }
        Hold::SeenByGit => "skipped: Git does not ignore everything in it",
        Hold::GitUnknown(error) => return git_message(error),
        Hold::ProjectInUse => {
            let programs = named_programs(found.running());
            return format!("skipped while {programs} is working in this project");
        }
        Hold::UseUnknown(error) => return use_message(error),
        Hold::WayBackChanged => "skipped: the command to get it back has changed since the scan",
    };
    fixed.to_owned()
}

fn foreign_message(name: &str, maker: &str) -> String {
    let name = printable(name);
    format!(
        "skipped: it also holds `{name}`, which {APP_NAME} does not know as something {maker} makes"
    )
}

fn git_message(error: &PortError) -> String {
    let cause = printable(&failure_cause("git", error));
    format!("skipped: Git could not say whether it ignores this: {cause}")
}

fn use_message(error: &PortError) -> String {
    let cause = printable(&error.to_string());
    format!("skipped: could not see whether a program uses it: {cause}")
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
        Refusal::ContainsRepository => "it holds a repository or a checkout",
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

fn overlap_message(other: &RuleId, found: &Found<'_>) -> String {
    let name = match found {
        Found::Cache(item, rules) if *other != item.rule.id => {
            let named = rules.iter().find(|rule| rule.id == *other);
            named.map_or(other.0.as_str(), |rule| &rule.text.name)
        }
        Found::Cache(..) | Found::Build(_) => {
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
        AppError::TooSmall => {
            "the terminal is too small for the list, nothing was removed: make the window larger"
                .to_owned()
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
    format!("no rule is called `{id}`. Known rules: {}", listed(known))
}

fn listed<'a>(ids: impl Iterator<Item = &'a RuleId>) -> String {
    let ids: Vec<_> = ids.map(|id| id.0.as_str()).collect();
    ids.join(", ")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_of_a_small_terminal_what_to_do_and_nothing_about_an_answer() {
        let mut out = Vec::new();

        error(&mut out, &AppError::TooSmall).unwrap();

        let expected = "desilt: the terminal is too small for the list, nothing was removed: \
                        make the window larger\n";
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }
}
