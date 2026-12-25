//! Finds where a cache is: below home by pattern, or by asking the tool that owns it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::{self, Scope, ScopedJoinHandle};
use std::time::Duration;

use desilt_core::ports::{CacheLocator, PortError};
use desilt_core::rule::{Location, OwnerCommand, level_matches};

use super::port_error;
use crate::tools::Tools;

/// How long a tool may take to say where its cache is.
const ASK_LIMIT: Duration = Duration::from_secs(10);

/// What is found for one location.
type Answer = Result<Vec<PathBuf>, PortError>;

/// An answer that is there, or one that a thread is still asking for.
enum Pending<'scope> {
    Ready(Answer),
    Asking(ScopedJoinHandle<'scope, Answer>),
}

impl Pending<'_> {
    fn wait(self) -> Answer {
        match self {
            Pending::Ready(answer) => answer,
            Pending::Asking(thread) => thread.join().unwrap_or_else(|_| {
                let text = "the thread that asked failed".to_owned();
                Err(PortError::Other(text))
            }),
        }
    }
}

/// Finds the caches of one home folder.
pub struct MacLocator {
    pub home: PathBuf,
    pub tools: Tools,
}

impl CacheLocator for MacLocator {
    /// A reported folder of a tool is not checked to exist: its facts are read next.
    fn locate(&self, location: &Location) -> Result<Vec<PathBuf>, PortError> {
        self.locate_within(location, ASK_LIMIT)
    }

    fn locate_all(&self, locations: &[&Location]) -> Vec<Answer> {
        self.locate_all_within(locations, ASK_LIMIT)
    }
}

impl MacLocator {
    /// Like [`CacheLocator::locate`], with `limit` for a tool that is asked.
    fn locate_within(&self, location: &Location, limit: Duration) -> Answer {
        match location {
            Location::Paths(patterns) => self.expand_all(patterns),
            Location::Ask { command, subdir } => {
                let folder = self.ask(command, limit)?;
                let folder = subdir.iter().fold(folder, |folder, name| folder.join(name));
                Ok(vec![folder])
            }
        }
    }

    /// Asks every tool at the same time, as each takes a while to start.
    fn locate_all_within(&self, locations: &[&Location], limit: Duration) -> Vec<Answer> {
        thread::scope(|scope| {
            let started: Vec<_> = locations
                .iter()
                .map(|location| self.start_locating(scope, location, limit))
                .collect();
            started.into_iter().map(Pending::wait).collect()
        })
    }

    /// A tool is asked in a thread of its own. Fixed paths are quick, so they need none.
    fn start_locating<'scope, 'env>(
        &'env self,
        scope: &'scope Scope<'scope, 'env>,
        location: &'env Location,
        limit: Duration,
    ) -> Pending<'scope> {
        let locate = move || self.locate_within(location, limit);
        match location {
            Location::Paths(_) => Pending::Ready(locate()),
            // A thread that cannot be started costs time only, as this one can ask as well.
            Location::Ask { .. } => thread::Builder::new()
                .spawn_scoped(scope, locate)
                .map_or_else(|_| Pending::Ready(locate()), Pending::Asking),
        }
    }

    fn expand_all(&self, patterns: &[String]) -> Result<Vec<PathBuf>, PortError> {
        let mut found = Vec::new();
        for pattern in patterns {
            found.extend(self.expand(pattern)?);
        }
        Ok(found)
    }

    /// What is there for one pattern. Only a level with a `*` is not literal.
    fn expand(&self, pattern: &str) -> Result<Vec<PathBuf>, PortError> {
        let (root, below) = self.split_root(pattern)?;
        let mut reached = vec![root];
        for level in below.split('/') {
            reached = step(reached, level)?;
        }
        let mut found = Vec::new();
        for path in reached {
            if is_there(&path)? {
                found.push(path);
            }
        }
        Ok(found)
    }

    /// The folder a pattern starts in, and the levels below it.
    fn split_root<'a>(&self, pattern: &'a str) -> Result<(PathBuf, &'a str), PortError> {
        if let Some(below) = pattern.strip_prefix("{home}/") {
            return Ok((self.home.clone(), below));
        }
        if let Some(below) = pattern.strip_prefix("{user_caches}/") {
            return Ok((self.home.join("Library/Caches"), below));
        }
        let text = format!("`{pattern}` does not start with a known folder");
        Err(PortError::Other(text))
    }

    /// The one folder that the tool reports.
    fn ask(&self, command: &OwnerCommand, limit: Duration) -> Result<PathBuf, PortError> {
        let output = self.tools.capture(command, limit)?;
        only_last_path(&output).ok_or_else(|| {
            let text = format!("`{}` did not name exactly one folder", command.program);
            PortError::Other(text)
        })
    }
}

/// The last line that is not empty, when it is the only one that is an absolute path. A line
/// after the path, or a second path, leaves it open which one the tool meant.
fn only_last_path(output: &str) -> Option<PathBuf> {
    let mut lines = output.lines().rev().filter(|line| !line.is_empty());
    let last = lines.next().filter(|line| line.starts_with('/'))?;
    let is_alone = !lines.any(|line| line.starts_with('/'));
    is_alone.then(|| PathBuf::from(last))
}

/// The paths one level below `bases`.
fn step(bases: Vec<PathBuf>, level: &str) -> Result<Vec<PathBuf>, PortError> {
    if !level.contains('*') {
        return Ok(bases.into_iter().map(|base| base.join(level)).collect());
    }
    let mut matched = Vec::new();
    for base in bases {
        let found = folders_and_links(&base)?.into_iter();
        matched.extend(found.filter(|path| is_named(path, level)));
    }
    Ok(matched)
}

fn is_named(path: &Path, level: &str) -> bool {
    path.file_name()
        .is_some_and(|name| level_matches(level, name))
}

/// What a `*` can match in `dir`, sorted. A link is kept, so that the guard refuses it by name.
fn folders_and_links(dir: &Path) -> Result<Vec<PathBuf>, PortError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if is_absence(&error) => return Ok(Vec::new()),
        Err(error) => return Err(port_error(error)),
    };
    let mut matched = Vec::new();
    for entry in entries {
        let entry = entry.map_err(port_error)?;
        let kind = entry.file_type().map_err(port_error)?;
        if kind.is_dir() || kind.is_symlink() {
            matched.push(entry.path());
        }
    }
    matched.sort();
    Ok(matched)
}

/// Whether anything, even a dangling link, is at `path`.
fn is_there(path: &Path) -> Result<bool, PortError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if is_absence(&error) => Ok(false),
        Err(error) => Err(port_error(error)),
    }
}

fn is_absence(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::thread;
    use std::time::{Duration, Instant};

    use desilt_core::ports::{CacheLocator, PortError};
    use desilt_core::rule::Location;

    use super::{Answer, MacLocator, Pending};
    use crate::tools::fakes::{Fakes, command};

    const PROFILES: &str = "{user_caches}/Firefox/Profiles/*/cache2";

    fn locator(fake: &Fakes) -> MacLocator {
        MacLocator {
            home: fake.home.clone(),
            tools: fake.tools(),
        }
    }

    fn folder(fake: &Fakes, below_home: &str) -> PathBuf {
        let folder = fake.home.join(below_home);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn find(fake: &Fakes, patterns: &[&str]) -> Result<Vec<PathBuf>, PortError> {
        let patterns = patterns.iter().map(|&pattern| pattern.to_owned()).collect();
        locator(fake).locate(&Location::Paths(patterns))
    }

    /// What is found when the tool prints what `body` makes it print.
    fn ask(fake: &Fakes, body: &str, subdir: Option<&str>) -> Result<Vec<PathBuf>, PortError> {
        fake.script("tool", body);
        locator(fake).locate(&Location::Ask {
            command: command("tool"),
            subdir: subdir.map(str::to_owned),
        })
    }

    #[test]
    fn expands_one_star_level() {
        let fake = Fakes::new();
        let cache = folder(&fake, "Library/Caches/Firefox/Profiles/one/cache2");
        folder(&fake, "Library/Caches/Firefox/Profiles/two");
        assert_eq!(find(&fake, &[PROFILES]), Ok(vec![cache]));
    }

    #[test]
    fn returns_nothing_when_the_folder_is_absent() {
        let fake = Fakes::new();
        let patterns = ["{home}/.cache/x", PROFILES];
        assert_eq!(find(&fake, &patterns), Ok(Vec::new()));
        // A file where a folder was expected.
        folder(&fake, "Library/Caches/Firefox");
        fs::write(fake.home.join("Library/Caches/Firefox/Profiles"), "").unwrap();
        fs::write(fake.home.join(".cache"), "").unwrap();
        assert_eq!(find(&fake, &patterns), Ok(Vec::new()));
    }

    #[test]
    fn finds_every_pattern_in_order() {
        let fake = Fakes::new();
        let second = folder(&fake, ".cache/b");
        let first = folder(&fake, "Library/Caches/a");
        let found = find(&fake, &["{user_caches}/a", "{home}/.cache/b"]);
        assert_eq!(found, Ok(vec![first, second]));
    }

    #[test]
    fn matches_folders_and_links_but_not_files_with_a_star() {
        let fake = Fakes::new();
        let root = folder(&fake, ".cache/app");
        folder(&fake, ".cache/app/c");
        fs::write(root.join("b"), "").unwrap();
        symlink(root.join("c"), root.join("d")).unwrap();
        symlink(root.join("gone"), root.join("a")).unwrap();
        let found = find(&fake, &["{home}/.cache/app/*"]);
        let expected = ["a", "c", "d"].map(|name| root.join(name));
        assert_eq!(found, Ok(expected.to_vec()));
    }

    #[test]
    fn matches_folders_and_links_by_the_beginning_of_their_name() {
        let fake = Fakes::new();
        let root = folder(&fake, ".cache/app");
        for name in ["v-1", "V-2", "v-", "v", "v_3", "old-v-4", "other"] {
            folder(&fake, &format!(".cache/app/{name}"));
        }
        fs::write(root.join("v-file"), "").unwrap();
        symlink(root.join("other"), root.join("v-link")).unwrap();
        let found = find(&fake, &["{home}/.cache/app/v-*"]);
        let expected = ["V-2", "v-1", "v-link"].map(|name| root.join(name));
        assert_eq!(found, Ok(expected.to_vec()));
    }

    #[test]
    fn counts_a_dangling_link_as_present() {
        let fake = Fakes::new();
        let root = folder(&fake, ".cache");
        symlink(root.join("gone"), root.join("app")).unwrap();
        let found = find(&fake, &["{home}/.cache/app"]);
        assert_eq!(found, Ok(vec![root.join("app")]));
    }

    #[test]
    fn reports_a_folder_it_may_not_read() {
        let fake = Fakes::new();
        let locked = folder(&fake, "Library/Caches/Firefox/Profiles");
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let listed = find(&fake, &[PROFILES]);
        let looked_up = find(&fake, &["{user_caches}/Firefox/Profiles/one"]);
        // Given back first, so that the temporary folder can be removed.
        fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(listed, Err(PortError::Denied));
        assert_eq!(looked_up, Err(PortError::Denied));
    }

    #[test]
    fn takes_every_character_but_a_lone_star_literally() {
        let fake = Fakes::new();
        let odd = folder(&fake, ".cache/[a]?/x");
        folder(&fake, ".cache/a1/x");
        for pattern in ["{home}/.cache/[a]?/x", "{home}/.cache/*/x"] {
            let found = find(&fake, &[pattern]).unwrap();
            assert!(found.contains(&odd), "{pattern}: {found:?}");
        }
        let literal = find(&fake, &["{home}/.cache/[a]?/x"]);
        assert_eq!(literal, Ok(vec![odd]));
    }

    #[test]
    fn refuses_a_pattern_without_a_known_root() {
        let fake = Fakes::new();
        for pattern in ["/tmp", "cache", "{downloads}/a"] {
            let found = find(&fake, &[pattern]);
            assert!(matches!(found, Err(PortError::Other(_))), "{pattern}");
        }
    }

    #[test]
    fn takes_the_path_from_noisy_output() {
        let fake = Fakes::new();
        let found = ask(&fake, "echo 'npm warn something'; echo /a/b; echo", None);
        assert_eq!(found, Ok(vec![PathBuf::from("/a/b")]));
    }

    #[test]
    fn trims_only_line_endings() {
        let fake = Fakes::new();
        let found = ask(&fake, r"printf '/a/b \r\n'", None);
        assert_eq!(found, Ok(vec![PathBuf::from("/a/b ")]));
    }

    #[test]
    fn rejects_output_without_an_absolute_path() {
        let fake = Fakes::new();
        for body in ["true", "echo undefined", "echo ' /a'", "echo cache/dir"] {
            let found = ask(&fake, body, None);
            assert!(matches!(found, Err(PortError::Other(_))), "{body}");
        }
    }

    #[test]
    fn rejects_an_ambiguous_answer() {
        let fake = Fakes::new();
        let found = ask(&fake, "echo /a; echo /b", None);
        assert!(matches!(found, Err(PortError::Other(_))), "{found:?}");
    }

    #[test]
    fn rejects_a_path_that_is_not_the_last_line() {
        let fake = Fakes::new();
        for body in ["echo /a; echo cache", "echo /a; echo ' '"] {
            let found = ask(&fake, body, None);
            assert!(
                matches!(found, Err(PortError::Other(_))),
                "{body}: {found:?}"
            );
        }
    }

    #[test]
    fn appends_the_subdir() {
        let fake = Fakes::new();
        let found = ask(&fake, "echo /a/.npm", Some("_cacache"));
        assert_eq!(found, Ok(vec![PathBuf::from("/a/.npm/_cacache")]));
    }

    #[test]
    fn passes_on_why_the_tool_did_not_answer() {
        let fake = Fakes::new();
        let location = Location::Ask {
            command: command("absent"),
            subdir: None,
        };
        let found = locator(&fake).locate(&location);
        assert_eq!(found, Err(PortError::ToolMissing("absent".to_owned())));
    }

    fn asked(program: &str) -> Location {
        Location::Ask {
            command: command(program),
            subdir: None,
        }
    }

    // A tool that is asked may not write, so only the time tells.
    #[test]
    fn asks_tools_at_the_same_time() {
        let fake = Fakes::new();
        let names = ["one", "two", "three", "four"];
        for name in names {
            fake.script(name, &format!("sleep 2; echo /cache/{name}"));
        }
        let locations = names.map(asked);
        let start = Instant::now();
        let found = locator(&fake).locate_all(&locations.each_ref());
        let took = start.elapsed();
        assert!(took < Duration::from_secs(6), "{took:?}");
        let expected = names.map(|name| Ok(vec![PathBuf::from(format!("/cache/{name}"))]));
        assert_eq!(found, expected);
    }

    #[test]
    fn one_tool_that_hangs_does_not_hold_up_the_answers_of_others() {
        let fake = Fakes::new();
        fake.script("hangs", "sleep 30");
        for name in ["one", "two", "three"] {
            fake.script(name, &format!("sleep 1; echo /cache/{name}"));
        }
        let fixed = folder(&fake, ".cache/app");
        let paths = Location::Paths(vec!["{home}/.cache/app".to_owned()]);
        let [hangs, one, two, three] = ["hangs", "one", "two", "three"].map(asked);
        let locations = [&hangs, &one, &paths, &two, &three];
        let start = Instant::now();
        let found = locator(&fake).locate_all_within(&locations, Duration::from_secs(3));
        // One after another, this takes 6 s.
        let took = start.elapsed();
        assert!(took < Duration::from_secs(5), "{took:?}");
        let cache = |name: &str| Ok(vec![PathBuf::from(format!("/cache/{name}"))]);
        let expected = [
            Err(PortError::TimedOut("hangs".to_owned())),
            cache("one"),
            Ok(vec![fixed]),
            cache("two"),
            cache("three"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn a_thread_that_fails_leaves_an_error_for_its_location() {
        let found = thread::scope(|scope| {
            let fails = || -> Answer { panic!("made to fail by the test") };
            Pending::Asking(scope.spawn(fails)).wait()
        });
        let text = "the thread that asked failed".to_owned();
        assert_eq!(found, Err(PortError::Other(text)));
    }
}
