//! The lines about build folders in the user's projects.

use std::collections::HashSet;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use desilt_core::APP_NAME;
use desilt_core::guard::Refusal;
use desilt_core::ports::PortError;
use desilt_core::projects::{BuildFolder, ProjectSurvey, RootProblem};
use desilt_core::rule::ProjectRule;
use desilt_core::survey::Hold;
use desilt_core::usage::Usage;
use desilt_platform::RootError;

use super::clean::nothing_now;
use super::lines::size_notes;
use super::{
    Found, NOT_IN_GIT, hold_message, only_parts, printable, refusal_reason, shown, steers,
    unread_count,
};

/// The narrowest column of paths.
const PATH_WIDTH: usize = 27;
/// Of these, a workspace has one in each of its packages, and only the one at the top can be
/// installed again.
const NODE_MODULES: &str = "node_modules";

/// What the lines about one search share.
pub struct Search<'a> {
    /// Written as `~`.
    pub home: &'a Path,
    /// The folders that were searched, as the disk spells them.
    pub roots: &'a [PathBuf],
    /// Snapshots may hold what is removed.
    pub snapshots: bool,
    pub now: SystemTime,
}

impl Search<'_> {
    /// A path from the folder that was searched, or from home when there are several.
    fn name(&self, path: &Path) -> String {
        if let [only] = distinct(self.roots)[..]
            && let Ok(below) = path.strip_prefix(only)
        {
            return printable(&below.display().to_string());
        }
        shown(path, self.home)
    }
}

/// The searched folders without the repeated ones, in their order.
fn distinct(roots: &[PathBuf]) -> Vec<&Path> {
    let mut seen = HashSet::new();
    let roots = roots.iter().map(PathBuf::as_path);
    roots.filter(|&root| seen.insert(root)).collect()
}

struct Line {
    name: String,
    size: String,
    notes: String,
}

/// Says where, so that a search is not taken for one that looks for caches.
pub fn searching(out: &mut dyn Write, roots: &[PathBuf], home: &Path) -> io::Result<()> {
    let roots = distinct(roots).into_iter();
    let roots: Vec<_> = roots.map(|root| shown(root, home)).collect();
    writeln!(
        out,
        "Looking for build folders in {}, which can take a while...",
        roots.join(", ")
    )
}

/// Everything that a search has found, and what to do next.
pub fn projects(out: &mut dyn Write, found: &ProjectSurvey, search: &Search<'_>) -> io::Result<()> {
    if found.folders.is_empty() {
        return nothing_found(out, found);
    }
    let folders: Vec<&BuildFolder> = found.folders.iter().collect();
    build_folders(out, &folders, found.unreadable, search)?;
    let next = if folders.iter().any(|folder| folder.hold.is_none()) {
        format!("     Next: {}", command("clean", search))
    } else {
        String::new()
    };
    writeln!(out, "Nothing is selected for you.{next}")
}

fn nothing_found(out: &mut dyn Write, found: &ProjectSurvey) -> io::Result<()> {
    writeln!(
        out,
        "No build folders that {APP_NAME} knows were found there."
    )?;
    unreadable(out, found.unreadable)
}

/// The list of `folders`, held or not, and how many others could not be looked into. Without
/// any folder it is only that number.
pub fn build_folders(
    out: &mut dyn Write,
    folders: &[&BuildFolder],
    not_searched: u64,
    search: &Search<'_>,
) -> io::Result<()> {
    let lines = lines(folders, |_| true, search);
    table(out, ["IN YOUR PROJECTS", "last changed"], lines)?;
    unreadable(out, not_searched)
}

/// The same for those of `folders` that are held, where nobody is shown the whole list.
pub fn left_alone(
    out: &mut dyn Write,
    folders: &[&BuildFolder],
    not_searched: u64,
    search: &Search<'_>,
) -> io::Result<()> {
    let lines = lines(folders, |folder| folder.hold.is_some(), search);
    table(out, ["LEFT ALONE", "why"], lines)?;
    unreadable(out, not_searched)
}

/// Nothing at all without any line. `heading` is what stands above the paths and the notes.
fn table(out: &mut dyn Write, heading: [&str; 2], lines: Vec<Line>) -> io::Result<()> {
    let Some(longest) = lines.iter().map(|line| line.name.chars().count()).max() else {
        return Ok(());
    };
    let width = PATH_WIDTH.max(longest + 2);
    let [paths, notes] = heading;
    // The sizes start after the mark, which takes six columns.
    writeln!(out, "\n{paths:<w$}at least   {notes}", w = width + 6)?;
    for Line { name, size, notes } in lines {
        writeln!(out, "  [ ] {name:<width$}{size:<8}   {notes}")?;
    }
    writeln!(out)
}

/// What to type to `scan` or `clean` the same folders.
fn command(name: &str, search: &Search<'_>) -> String {
    let roots = distinct(search.roots).into_iter();
    let named = roots.map(|root| format!(" {}", for_the_shell(root, search.home)));
    format!("{APP_NAME} {name}{}", named.collect::<String>())
}

/// Says of each of the `named` rules that it has nothing to choose, when that is so.
pub fn about_named_kinds(
    out: &mut dyn Write,
    found: &ProjectSurvey,
    rules: &[ProjectRule],
    named: &[String],
) -> io::Result<()> {
    // In the order of the rules, and each once, however often it was named.
    for rule in rules.iter().filter(|rule| named.contains(&rule.id.0)) {
        let folders = found.folders.iter();
        let mut own = folders
            .filter(|folder| folder.rule.id == rule.id)
            .peekable();
        let name = printable(&rule.text.name);
        if own.peek().is_none() {
            writeln!(out, "Not found there: {name}.")?;
        } else if own.all(|folder| folder.hold.is_some()) {
            writeln!(
                out,
                "Left alone: {name}: none that was found can be chosen."
            )?;
        }
    }
    Ok(())
}

/// A build folder as a line of the list to choose from.
pub fn build_folder_choice(folder: &BuildFolder, search: &Search<'_>) -> String {
    let Line { name, size, .. } = line(folder, search);
    let when = match folder.last_changed {
        Some(changed) => format!("last changed {}", ago(changed, search.now)),
        None => "last change unknown".to_owned(),
    };
    let only = only_parts(folder);
    let only = only.map_or(String::new(), |only| format!(", {only}"));
    format!("{name}{only}, at least {size}, {when}")
}

/// Why there is nothing to clean. `named` are the folders of the kinds that were asked for, all
/// of them held, which has been said of each.
pub fn no_build_folder_to_clean(
    out: &mut dyn Write,
    found: &ProjectSurvey,
    named: &[&BuildFolder],
    search: &Search<'_>,
) -> io::Result<()> {
    if found.folders.is_empty() {
        return nothing_found(out, found);
    }
    if !named.is_empty() {
        return writeln!(out, "Nothing to clean now.");
    }
    nothing_now(out, &command("scan", search), None)
}

/// How many folders could not be looked into, when there are any.
fn unreadable(out: &mut dyn Write, count: u64) -> io::Result<()> {
    match count {
        0 => Ok(()),
        1 => writeln!(out, "1 folder could not be looked into."),
        many => writeln!(out, "{many} folders could not be looked into."),
    }
}

/// One line for each of `folders` that `is_listed`, and one for all of them that
/// [`is_part_of_any`] speaks of.
fn lines(
    folders: &[&BuildFolder],
    is_listed: impl Fn(&BuildFolder) -> bool,
    search: &Search<'_>,
) -> Vec<Line> {
    let projects: HashSet<&Path> = folders
        .iter()
        .filter(|folder| is_node_modules(folder))
        .filter_map(|folder| folder.path.parent())
        .collect();
    let (parts, alone): (Vec<_>, Vec<_>) = folders
        .iter()
        .copied()
        .filter(|folder| is_listed(folder))
        .partition(|folder| is_part_of_any(folder, &projects));
    let mut lines: Vec<Line> = alone.iter().map(|folder| line(folder, search)).collect();
    lines.extend(line_about_parts(&parts));
    lines
}

fn is_node_modules(folder: &BuildFolder) -> bool {
    folder.path.ends_with(NODE_MODULES)
}

/// Whether the folder is a `node_modules` that nothing beside it says how to install again, with
/// another one above it. In a workspace each package has one. It is not told that the folder
/// belongs to the project above: that one can be a leftover.
fn is_part_of_any(folder: &BuildFolder, projects: &HashSet<&Path>) -> bool {
    // The folder itself and its own project come first.
    let mut above = folder.path.ancestors().skip(2);
    is_node_modules(folder)
        && matches!(folder.hold, Some(Hold::NoRecord))
        && above.any(|folder| projects.contains(folder))
}

/// `None` when there are none.
fn line_about_parts(parts: &[&BuildFolder]) -> Option<Line> {
    let them = match parts.len() {
        0 => return None,
        1 => "it",
        _ => "them",
    };
    // Merged and not added up: they can share data with one another.
    let mut usage = Usage::default();
    parts.iter().for_each(|folder| usage.merge(&folder.usage()));
    Some(Line {
        name: format!("{} more {NODE_MODULES}", parts.len()),
        size: usage.reclaimable().at_least.to_string(),
        notes: format!("skipped: nothing beside {them} says which packages to install again"),
    })
}

fn line(folder: &BuildFolder, search: &Search<'_>) -> Line {
    let size = Found::Build(folder).size();
    let size = size.map(|size| size.at_least.to_string());
    Line {
        name: search.name(&folder.path),
        size: size.unwrap_or_else(|| "unknown".to_owned()),
        notes: notes(folder, search).join("; "),
    }
}

/// What follows the size: when the folder was changed, or why it is held, and then the rest.
fn notes(folder: &BuildFolder, search: &Search<'_>) -> Vec<String> {
    let found = Found::Build(folder);
    let first = match &folder.hold {
        Some(hold) => hold_message(hold, &found),
        None => changed(folder.last_changed, search.now),
    };
    let mut notes = vec![first];
    notes.extend(parts_and_why(folder));
    notes.extend(size_notes(&folder.usage(), search.snapshots));
    // A hold for what could not be read has said it already.
    if !matches!(folder.hold, Some(Hold::Unreadable(_))) {
        notes.extend(unread_count(found.unreadable()));
    }
    if found.is_outside_git() {
        notes.push(NOT_IN_GIT.to_owned());
    }
    notes
}

/// Which parts would go, and what keeps the rest. `None` when it is not only parts.
fn parts_and_why(folder: &BuildFolder) -> Option<String> {
    let (only, foreign) = (only_parts(folder)?, folder.foreign.as_ref()?);
    let (foreign, maker) = (printable(foreign), &folder.rule.text.made_by);
    Some(format!(
        "{only}, as `{foreign}` is not known as something {maker} makes"
    ))
}

fn changed(changed: Option<SystemTime>, now: SystemTime) -> String {
    changed.map_or_else(|| "unknown".to_owned(), |changed| ago(changed, now))
}

/// How long before `now` a time was. One in the future counts as now, as clocks differ.
fn ago(time: SystemTime, now: SystemTime) -> String {
    const DAY: u64 = 24 * 60 * 60;
    let days = now
        .duration_since(time)
        .map_or(0, |past| past.as_secs() / DAY);
    match days {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        2..60 => format!("{days} days ago"),
        60..730 => format!("{} months ago", days / 30),
        _ => format!("{} years ago", days / 365),
    }
}

/// A path as a shell reads it: with `~` for home, and the rest quoted when it has to be.
fn for_the_shell(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        // The `~` stands outside the quotes, where the shell replaces it.
        Ok(below) => format!("~/{}", quoted(below.as_os_str().as_bytes())),
        Err(_) => quoted(path.as_os_str().as_bytes()),
    }
}

/// Part of a word that a shell reads as exactly these bytes, and that is safe to print.
fn quoted(bytes: &[u8]) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-".contains(c);
    match std::str::from_utf8(bytes) {
        Ok(text) if text.chars().all(is_plain) => text.to_owned(),
        Ok(text) if !text.chars().any(steers) => format!("'{}'", text.replace('\'', r"'\''")),
        Ok(_) | Err(_) => {
            let escaped: String = bytes.iter().copied().map(escaped).collect();
            format!("$'{escaped}'")
        }
    }
}

/// A byte as it is written between `$'` and `'`.
fn escaped(byte: u8) -> String {
    match byte {
        b'\'' | b'\\' => format!("\\{}", char::from(byte)),
        // Some shells replace `!` even here.
        b' ' | b'"'..=b'~' => char::from(byte).to_string(),
        _ => format!("\\{byte:03o}"),
    }
}

/// Why build folders cannot be looked for in a folder that the user named.
pub fn root_error(error: &RootError, home: &Path) -> String {
    match error {
        // Home may well have such a folder, which nobody has looked for there. `~someone` is
        // not meant, as whole names are compared.
        RootError::Unreadable(typed, PortError::NotFound) if typed.starts_with("~") => {
            let left = "the shell did not replace the `~`. Write it after a space and not after \
                        `=`, and without quotes";
            cannot_look(typed, left, home)
        }
        RootError::Unreadable(typed, error) => cannot_look(typed, &unreadable_reason(error), home),
        RootError::Refused(typed, refusal) => cannot_look(typed, root_refusal(*refusal), home),
    }
}

/// The same, for what only the search can find out. `typed` is as the user wrote it.
pub fn root_problem(typed: &Path, problem: &RootProblem, home: &Path) -> String {
    match problem {
        RootProblem::Unreadable(error) => cannot_look(typed, &unreadable_reason(error), home),
        RootProblem::InBuildFolder => {
            cannot_look(typed, "it is a build folder, or lies in one", home)
        }
    }
}

fn cannot_look(typed: &Path, reason: &str, home: &Path) -> String {
    format!("cannot look in `{}`: {reason}", shown(typed, home))
}

fn unreadable_reason(error: &PortError) -> String {
    match error {
        PortError::NotFound => "there is no such folder".to_owned(),
        PortError::Denied
        | PortError::ToolMissing(_)
        | PortError::TimedOut(_)
        | PortError::Other(_) => error.to_string(),
    }
}

fn root_refusal(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Protected => {
            "Documents, Desktop, Downloads and other protected folders are never cleaned"
        }
        // Home itself is refused as well.
        Refusal::OutsideHome => "only folders inside your home folder can be searched",
        Refusal::Symlink
        | Refusal::ContainsRepository
        | Refusal::OtherVolume
        | Refusal::NotOwned
        | Refusal::NotACacheFolder
        | Refusal::OutsideProjects
        | Refusal::InACache
        | Refusal::NotPlainPath
        | Refusal::ChangedSinceScan => refusal_reason(refusal),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::time::Duration;

    use desilt_core::projects::Repository;
    use desilt_core::usage::{Bytes, CloneInfo, FileRecord};

    use super::super::samples::{HOME, ROOT, alone, folder, in_parts};
    use super::*;

    const MB: u64 = 1_000_000;
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// A thousand days into the count, so that a time before it can be told too.
    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + DAY * 1_000
    }

    fn printed_with(folders: Vec<BuildFolder>, unreadable: u64, snapshots: bool) -> String {
        let found = ProjectSurvey {
            folders,
            unreadable,
        };
        let search = Search {
            home: Path::new(HOME),
            roots: &[PathBuf::from(ROOT)],
            snapshots,
            now: now(),
        };
        let mut out = Vec::new();
        projects(&mut out, &found, &search).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn printed(folders: Vec<BuildFolder>) -> String {
        printed_with(folders, 0, false)
    }

    /// What follows the size in the line of this folder.
    fn notes_of(folder: BuildFolder) -> String {
        let printed = printed(vec![folder]);
        let line = printed.lines().nth(2).unwrap();
        // The mark, the path and the size, each in a column of its own.
        line[6 + PATH_WIDTH + 11..].to_owned()
    }

    fn held(path: &str, size: u64, hold: Hold) -> BuildFolder {
        let mut folder = folder(path, alone(size));
        folder.hold = Some(hold);
        folder
    }

    #[test]
    fn tells_roughly_how_long_ago_a_folder_was_changed() {
        let second = Duration::from_secs(1);
        for (past, expected) in [
            (Duration::ZERO, "today"),
            (DAY - second, "today"),
            (DAY, "yesterday"),
            (DAY * 2 - second, "yesterday"),
            (DAY * 2, "2 days ago"),
            (DAY * 60 - second, "59 days ago"),
            (DAY * 60, "2 months ago"),
            (DAY * 90 - second, "2 months ago"),
            (DAY * 730 - second, "24 months ago"),
            (DAY * 730, "2 years ago"),
            (DAY * 1_095, "3 years ago"),
        ] {
            assert_eq!(ago(now() - past, now()), expected, "{past:?}");
        }
        assert_eq!(ago(now() + DAY * 40, now()), "today");
    }

    #[test]
    fn gives_the_time_only_for_a_folder_that_nothing_holds() {
        let mut target = folder("engine/target", alone(MB));
        assert_eq!(notes_of(target.clone()), "unknown");
        target.last_changed = Some(now() - DAY * 3);
        assert_eq!(notes_of(target.clone()), "3 days ago");
        target.hold = Some(Hold::NoMark);
        let expected = "skipped: nothing in it shows that Cargo made it";
        assert_eq!(notes_of(target), expected);
    }

    #[test]
    fn says_which_parts_of_a_folder_would_go_and_why_not_all_of_it() {
        let mut target = in_parts("engine/target", &[("debug", 5 * MB), ("release", MB)]);
        target.last_changed = Some(now() - DAY * 3);

        let expected = "  [ ] engine/target              6 MB       3 days ago; only `debug` and \
                        `release`, as `samples` is not known as something Cargo makes\n";
        let printed = printed(vec![target.clone()]);
        assert!(printed.contains(expected), "{printed}");

        let why = "as `samples` is not known as something Cargo makes";
        for (names, only) in [
            (&["debug"][..], "only `debug`"),
            (&["a", "b", "c"], "only `a`, `b` and `c`"),
        ] {
            let parts: Vec<_> = names.iter().map(|name| (*name, MB)).collect();
            let notes = notes_of(in_parts("engine/target", &parts));
            assert_eq!(notes, format!("unknown; {only}, {why}"));
        }
        for (hold, first) in [
            (
                Hold::SeenByGit,
                "skipped: Git does not ignore everything in it",
            ),
            (
                Hold::NotVerified,
                "shown only: removing a part of it has not been tested yet",
            ),
        ] {
            target.hold = Some(hold);
            let expected = format!("{first}; only `debug` and `release`, {why}");
            assert_eq!(notes_of(target.clone()), expected);
        }
    }

    #[test]
    fn a_name_in_a_folder_cannot_steer_the_terminal() {
        let mut target = in_parts("engine/target", &[("a\u{1b}[2J", MB)]);
        target.foreign = Some("b\u{1b}[2J".to_owned());

        let expected = "unknown; only `a\\u{1b}[2J`, as `b\\u{1b}[2J` is not known as something \
                        Cargo makes";
        assert_eq!(notes_of(target), expected);
    }

    #[test]
    fn says_not_in_git_only_when_that_is_known() {
        let mut target = folder("engine/target", alone(MB));
        for (repository, expected) in [
            (Repository::At(PathBuf::from(ROOT)), "unknown"),
            (Repository::Unknown, "unknown"),
            (Repository::None, "unknown; not in Git"),
        ] {
            target.repository = repository;
            assert_eq!(notes_of(target.clone()), expected);
        }
    }

    /// A file of `size` whose data `copies` files share, this one with the clone id 7.
    fn shared(inode: u64, size: u64, copies: u32) -> Usage {
        let mut usage = Usage::default();
        usage.add(&FileRecord {
            inode,
            links: 1,
            allocated: Bytes(size),
            private: Some(Bytes(0)),
            clone: Some(CloneInfo { id: 7, copies }),
        });
        usage
    }

    #[test]
    fn says_what_du_would_say_and_what_is_likely_as_for_a_cache() {
        let mut modules = folder("shop/node_modules", shared(1, 900 * MB, 9));
        modules.last_changed = Some(now());
        let expected = "today; du says 900 MB, mostly shared copies";
        assert_eq!(notes_of(modules.clone()), expected);

        let printed = printed_with(vec![modules.clone()], 0, true);
        let expected = "today; more may return when snapshots expire (du says 900 MB)\n";
        assert!(printed.contains(expected), "{printed}");

        modules.hold = Some(Hold::SeenByGit);
        let expected = "skipped: Git does not ignore everything in it; \
                        du says 900 MB, mostly shared copies";
        assert_eq!(notes_of(modules), expected);

        // Two copies of the same data, and nothing else shares it.
        let mut usage = alone(300 * MB);
        usage.merge(&shared(1, 60 * MB, 2));
        usage.merge(&shared(2, 60 * MB, 2));
        let modules = folder("shop/node_modules", usage);
        assert_eq!(notes_of(modules), "unknown; likely 360 MB");
    }

    #[test]
    fn says_once_how_much_could_not_be_read() {
        let unread = |hold| {
            let mut target = held("engine/target", MB, hold);
            target.targets[0].unreadable = 2;
            notes_of(target)
        };

        let count = "2 entries inside could not be read";
        let unreadable = Hold::Unreadable(PortError::Denied);
        assert_eq!(unread(unreadable), format!("skipped: {count}"));
        let expected = format!("skipped: Git does not ignore everything in it; {count}");
        assert_eq!(unread(Hold::SeenByGit), expected);
    }

    #[test]
    fn does_not_know_the_size_of_what_was_not_measured() {
        let mut target = held("engine/target", MB, Hold::Refused(Refusal::NotOwned));
        target.targets.clear();

        let expected = "  [ ] engine/target              unknown    \
                        skipped: it belongs to another user\n";
        assert!(printed(vec![target]).contains(expected));
    }

    #[test]
    fn makes_the_column_as_wide_as_the_longest_path() {
        let long = "a-company/a-team/a-repository/target";
        let printed = printed(vec![
            folder(long, alone(MB)),
            folder("b/target", alone(2 * MB)),
        ]);

        let sizes: Vec<_> = printed
            .lines()
            .skip(1)
            .take(3)
            .zip(["at least", "1 MB", "2 MB"])
            .map(|(line, size)| line.find(size))
            .collect();
        assert_eq!(sizes, [Some(6 + long.len() + 2); 3], "{printed}");
    }

    #[test]
    fn points_to_clean_only_when_something_can_be_selected() {
        let next = "Nothing is selected for you.     Next: desilt clean ~/code\n";
        let nothing = "\n\nNothing is selected for you.\n";
        let free = || folder("a/target", alone(1));
        let kept = || held("b/target", 2, Hold::NotVerified);

        assert!(printed(vec![kept(), free()]).ends_with(next));
        assert!(printed(vec![kept()]).ends_with(nothing));
    }

    #[test]
    fn counts_the_folders_it_could_not_look_into() {
        let target = || vec![folder("a/target", alone(1))];
        for (count, line) in [
            (0, "\n\nNothing is selected"),
            (
                1,
                "\n\n1 folder could not be looked into.\nNothing is selected",
            ),
            (
                12,
                "\n\n12 folders could not be looked into.\nNothing is selected",
            ),
        ] {
            let printed = printed_with(target(), count, false);
            assert!(printed.contains(line), "{printed}");
        }
        let nothing = printed_with(Vec::new(), 3, false);
        assert!(nothing.ends_with("found there.\n3 folders could not be looked into.\n"));
    }

    #[test]
    fn gathers_the_parts_of_a_project_in_one_last_line() {
        let part = |path: &str, size| held(path, size, Hold::NoRecord);
        let printed = printed(vec![
            folder("shop/node_modules", alone(9 * MB)),
            part("shop/packages/a/node_modules", 3 * MB),
            part("shop/packages/b/node_modules", 2 * MB),
            // Its own project, and no other above it.
            part("other/node_modules", MB),
        ]);

        let expected = "
IN YOUR PROJECTS                 at least   last changed
  [ ] shop/node_modules          9 MB       unknown
  [ ] other/node_modules         1 MB       \
skipped: nothing here says which packages to install again
  [ ] 2 more node_modules        5 MB       \
skipped: nothing beside them says which packages to install again
";
        assert!(printed.starts_with(expected), "{printed}");
    }

    #[test]
    fn gathers_only_node_modules_that_nothing_else_is_said_about() {
        let nested = "shop/packages/a/node_modules";
        let above = || folder("shop/node_modules", alone(9 * MB));
        for kept in [
            folder(nested, alone(MB)),
            held(nested, MB, Hold::SeenByGit),
            held("shop/packages/a/.venv", MB, Hold::NoRecord),
        ] {
            let printed = printed(vec![above(), kept]);
            assert!(printed.contains("[ ] shop/packages/a/"), "{printed}");
            assert!(!printed.contains("more node_modules"), "{printed}");
        }
        // A build folder of another kind above it is no project that it is installed with.
        let next = folder("shop/.next", alone(9 * MB));
        let printed = printed(vec![next, held(nested, MB, Hold::NoRecord)]);
        assert!(!printed.contains("more node_modules"), "{printed}");
    }

    #[test]
    fn a_single_part_reads_well_too() {
        let printed = printed(vec![
            held("shop/node_modules", 9 * MB, Hold::SeenByGit),
            held("shop/a/node_modules", MB, Hold::NoRecord),
        ]);

        let expected = "  [ ] 1 more node_modules        1 MB       \
                        skipped: nothing beside it says which packages to install again\n";
        assert!(printed.contains(expected), "{printed}");
    }

    /// The two names of one file, of which each part of the project has one. Neither frees
    /// anything alone, and together they free it once.
    #[test]
    fn merges_what_the_parts_share_and_does_not_add_it_up() {
        let one_name = || {
            let mut usage = Usage::default();
            usage.add(&FileRecord {
                inode: 5,
                links: 2,
                allocated: Bytes(8 * MB),
                private: Some(Bytes(8 * MB)),
                clone: None,
            });
            usage
        };
        let part = |path: &str| {
            let mut part = folder(path, one_name());
            part.hold = Some(Hold::NoRecord);
            part
        };

        let printed = printed(vec![
            folder("shop/node_modules", alone(9 * MB)),
            part("shop/a/node_modules"),
            part("shop/b/node_modules"),
        ]);

        let expected = "[ ] 2 more node_modules        8 MB  ";
        assert!(printed.contains(expected), "{printed}");
    }

    /// That a shell reads them right is tried with real ones, in `tests/projects.rs`.
    #[test]
    fn quotes_only_what_needs_it_and_prints_nothing_that_steers_a_terminal() {
        for (name, expected) in [
            ("plain/a-1.0_b", "~/plain/a-1.0_b"),
            ("my code!", "~/'my code!'"),
            ("it's", r"~/'it'\''s'"),
            ("a\u{1b}[2J ' \\ !", r"~/$'a\033[2J \' \\ \041'"),
            ("a\u{202e}", r"~/$'a\342\200\256'"),
            // Neither an option nor a home, behind the `~/`.
            ("-rf", "~/-rf"),
            ("~root", "~/'~root'"),
        ] {
            let home = Path::new(HOME);
            assert_eq!(for_the_shell(&home.join(name), home), expected);
        }
    }

    // Not every volume takes such a name, so no test can make one and ask a shell.
    #[test]
    fn writes_bytes_that_are_no_text_as_numbers_for_the_shell() {
        let home = Path::new(HOME);
        for (name, expected) in [
            (&b"a\xffb"[..], r"~/$'a\377b'"),
            (b"-\xc3", r"~/$'-\303'"),
            (b"~\xe2\x80 it's", r"~/$'~\342\200 it\'s'"),
        ] {
            let path = home.join(OsStr::from_bytes(name));
            assert_eq!(for_the_shell(&path, home), expected);
        }
        let outside = Path::new(OsStr::from_bytes(b"/Volumes/\xff"));
        assert_eq!(for_the_shell(outside, home), r"$'/Volumes/\377'");
    }

    #[test]
    fn says_every_reason_against_a_named_folder() {
        let typed = Path::new("/Users/u/code");
        let told = |refusal| {
            root_error(
                &RootError::Refused(typed.to_owned(), refusal),
                Path::new(HOME),
            )
        };
        for (refusal, reason) in [
            (Refusal::OtherVolume, "it is on another volume"),
            (Refusal::NotOwned, "it belongs to another user"),
        ] {
            assert_eq!(told(refusal), format!("cannot look in `~/code`: {reason}"));
        }
    }
}
