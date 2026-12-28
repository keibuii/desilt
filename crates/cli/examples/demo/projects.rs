//! The made-up projects in `~/code`: one build folder for each state that the design shows, in
//! projects that are Git repositories.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use desilt_core::rule::{self, ProjectRule, Verified};

use crate::caches::{MB, OWN_TEXT};
use crate::home::{Demo, make_folders, not_made_here};

const PROJECTS: &[&str] = &["engine", "shop", "api", "old-tool", "parser"];

/// The files of the projects that nothing may remove, and what is in each.
const SOURCES: &[(&str, &str)] = &[
    ("engine/.gitignore", "target/\n"),
    ("engine/Cargo.toml", OWN_TEXT),
    ("engine/src/main.rs", OWN_TEXT),
    ("shop/.gitignore", "node_modules/\n.next/\n"),
    ("shop/package.json", "{}\n"),
    ("shop/package-lock.json", "{}\n"),
    ("shop/app/page.js", OWN_TEXT),
    ("api/.gitignore", ".venv/\n"),
    ("api/app.py", OWN_TEXT),
    // Nothing says which packages belong to it, so its environment is held.
    ("api/pyproject.toml", OWN_TEXT),
    // Does not ignore `node_modules`, so Git sees what is in it.
    ("old-tool/.gitignore", "*.log\n"),
    ("old-tool/package.json", "{}\n"),
    ("old-tool/package-lock.json", "{}\n"),
    ("parser/.gitignore", "target/\n"),
    ("parser/Cargo.toml", OWN_TEXT),
    ("parser/src/main.rs", OWN_TEXT),
    // Beside what is surely Cargo's: these stay when that goes.
    ("parser/target/CACHEDIR.TAG", OWN_TEXT),
    ("parser/target/samples/one.txt", OWN_TEXT),
];

/// What Git takes for a repository with nothing in it, as Apple's `git init` writes it on a Mac.
/// Written here so that the demo starts no program.
const GIT_FILES: &[(&str, &str)] = &[
    ("HEAD", "ref: refs/heads/main\n"),
    (
        "config",
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\
         \tlogallrefupdates = true\n\tignorecase = true\n\tprecomposeunicode = true\n",
    ),
];
const GIT_FOLDERS: &[&str] = &["objects", "refs"];

/// A made-up build folder, or the part of one that goes alone.
struct Built {
    path: &'static str,
    /// The files in it, and their sizes.
    files: &'static [(&'static str, usize)],
    days_old: u64,
    /// Whether it may be selected. The others have to stay whatever is chosen.
    is_selectable: bool,
}

const BUILT: &[Built] = &[
    Built {
        path: "engine/target",
        files: &[("CACHEDIR.TAG", 1), ("debug/engine", 6 * MB)],
        days_old: 3,
        is_selectable: true,
    },
    Built {
        path: "shop/node_modules",
        files: &[(".package-lock.json", 1), ("left-pad/index.js", 4 * MB)],
        days_old: 245,
        is_selectable: true,
    },
    Built {
        path: "shop/.next",
        files: &[("BUILD_ID", 1), ("server/app.js", 2 * MB)],
        days_old: 245,
        is_selectable: true,
    },
    Built {
        path: "api/.venv",
        files: &[("pyvenv.cfg", 1), ("lib/site.py", MB)],
        days_old: 40,
        is_selectable: false,
    },
    Built {
        path: "old-tool/node_modules",
        files: &[(".package-lock.json", 1), ("left-pad/index.js", 3 * MB)],
        days_old: 400,
        is_selectable: false,
    },
    Built {
        // Somebody's own data is beside it, which no tool makes again.
        path: "parser/target/debug",
        files: &[(".cargo-lock", 1), ("parser", 5 * MB)],
        days_old: 12,
        is_selectable: true,
    },
];

/// The ways by which the folders that may be selected are made again: the rule, the command and
/// the file beside the folder, as one command can go with more than one file.
const SHOWN: &[(&str, &str, Option<&str>)] = &[
    ("cargo-target", "cargo build", None),
    ("node-modules", "npm ci", Some("package-lock.json")),
    ("next-build", "npx next build", None),
];
const UNTRIED: &str =
    "These rules for build folders are not tried for real yet. Only this demo takes them as tried.";

const APPLES_GIT: &str = "/usr/bin/git";

/// Every rule about build folders. One that was not tried yet is unlocked.
pub(crate) fn tried() -> Vec<ProjectRule> {
    let mut rules = rule::embedded_projects();
    for recipe in rules.iter_mut().flat_map(|rule| &mut rule.again) {
        if recipe.evidence.verified == Verified::Pending {
            let text = "not really, unlocked for the demo";
            recipe.evidence.verified = Verified::On(text.to_owned());
        }
    }
    rules
}

/// What to say when `shipped` would not let the made-up folders be selected.
pub(crate) fn untried_note(shipped: &[ProjectRule]) -> Option<&'static str> {
    let mut ways = shipped
        .iter()
        .flat_map(|rule| rule.again.iter().map(move |way| (rule, way)));
    let is_untried = ways.any(|(rule, way)| {
        let this = (
            rule.id.0.as_str(),
            way.command.as_str(),
            way.file.as_deref(),
        );
        let is_shown = SHOWN.contains(&this);
        is_shown && way.evidence.verified == Verified::Pending
    });
    is_untried.then_some(UNTRIED)
}

impl Demo {
    /// Writes `~/code`, also over an old one. Removes nothing.
    pub(crate) fn fill_projects(&self) -> io::Result<()> {
        self.link_git()?;
        PROJECTS
            .iter()
            .try_for_each(|project| self.make_repository(project))?;
        for (path, text) in SOURCES {
            self.made(&in_code(path))?.write_all(text.as_bytes())?;
        }
        BUILT.iter().try_for_each(|built| self.build(built))
    }

    /// The `git` of this Mac among the made-up tools, as a search for build folders asks it.
    fn link_git(&self) -> io::Result<()> {
        let link = self.bin.join("git");
        match fs::read_link(&link) {
            Ok(to) if to == Path::new(APPLES_GIT) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => symlink(APPLES_GIT, link),
            Ok(_) | Err(_) => Err(not_made_here(&link)),
        }
    }

    fn make_repository(&self, project: &str) -> io::Result<()> {
        let git = format!("{}/.git", in_code(project));
        for folder in GIT_FOLDERS {
            make_folders(&self.home, &Path::new(&git).join(folder))?;
        }
        for (file, text) in GIT_FILES {
            let mut made = self.made(&format!("{git}/{file}"))?;
            made.write_all(text.as_bytes())?;
        }
        Ok(())
    }

    fn build(&self, built: &Built) -> io::Result<()> {
        let folder = in_code(built.path);
        let changed = days_ago(built.days_old);
        for (file, size) in built.files {
            let mut made = self.made(&format!("{folder}/{file}"))?;
            made.write_all(&vec![1; *size])?;
            made.set_modified(changed)?;
        }
        // The folders last, as writing into one changes its time.
        let top = self.home.join(&folder);
        built
            .files
            .iter()
            .try_for_each(|(file, _)| date_folders(&top, file, changed))
    }

    /// Prints which build folders are left, and whether every other file of the projects is as
    /// it was.
    pub(crate) fn check_projects(&self, out: &mut dyn Write) -> io::Result<bool> {
        let code = self.home.join("code");
        let mut all_right = true;
        writeln!(out, "\nBuild folders of your made-up projects:")?;
        for built in BUILT {
            let state = built_state(&code.join(built.path), built);
            all_right &= state != LOST;
            writeln!(out, "  {state:<7}  ~/code/{}", built.path)?;
        }
        writeln!(out, "\nWhat else is in them, which nothing may remove:")?;
        for (path, text) in SOURCES {
            let is_kept = fs::read_to_string(code.join(path)).is_ok_and(|found| found == *text);
            all_right &= is_kept;
            writeln!(out, "  {:<7}  ~/code/{path}", kept(is_kept))?;
        }
        for project in PROJECTS {
            let is_kept = is_as_made(&code.join(project).join(".git"));
            all_right &= is_kept;
            writeln!(out, "  {:<7}  ~/code/{project}/.git", kept(is_kept))?;
        }
        Ok(all_right)
    }
}

/// Whether a repository still is what was written.
fn is_as_made(git: &Path) -> bool {
    let is_same = |(file, text): &(&str, &str)| {
        fs::read_to_string(git.join(file)).is_ok_and(|found| found == *text)
    };
    GIT_FILES.iter().all(is_same) && GIT_FOLDERS.iter().all(|folder| git.join(folder).is_dir())
}

/// Gives `top`, and each folder between it and `file`, this time.
fn date_folders(top: &Path, file: &str, time: SystemTime) -> io::Result<()> {
    let path = top.join(file);
    let above = path.ancestors().skip(1);
    for folder in above.take_while(|folder| folder.starts_with(top)) {
        File::open(folder)?.set_modified(time)?;
    }
    Ok(())
}

const LOST: &str = "LOST";

fn kept(is_kept: bool) -> &'static str {
    if is_kept { "kept" } else { LOST }
}

/// `there` with every file as it was made, or `removed` as a whole, which only a folder that may
/// be selected can be. Anything else is a loss.
fn built_state(folder: &Path, built: &Built) -> &'static str {
    let is_gone =
        fs::symlink_metadata(folder).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
    if is_gone {
        return if built.is_selectable { "removed" } else { LOST };
    }
    let is_whole = |(file, size): &(&str, usize)| {
        let found = fs::read(folder.join(file));
        found.is_ok_and(|bytes| bytes.len() == *size && bytes.iter().all(|&byte| byte == 1))
    };
    if built.files.iter().all(is_whole) {
        "there"
    } else {
        LOST
    }
}

fn in_code(path: &str) -> String {
    format!("code/{path}")
}

/// The time `days` ago, and an hour more, so that a slow run cannot change the day.
fn days_ago(days: u64) -> SystemTime {
    const DAY: u64 = 24 * 60 * 60;
    SystemTime::now() - Duration::from_secs(days * DAY + 3_600)
}

#[cfg(test)]
mod tests {
    use desilt_core::rule::Recipe;

    use super::*;

    fn with(rules: &mut [ProjectRule], verified: impl Fn(&Recipe) -> bool) {
        for recipe in rules.iter_mut().flat_map(|rule| &mut rule.again) {
            let text = || Verified::On("test".to_owned());
            recipe.evidence.verified = match verified(recipe) {
                true => text(),
                false => Verified::Pending,
            };
        }
    }

    #[test]
    fn every_way_that_is_shown_is_one_of_a_shipped_rule() {
        let rules = rule::embedded_projects();

        for (id, command, file) in SHOWN {
            let rule = rule::find_project(&rules, id).unwrap();
            let is_it = |way: &Recipe| way.command == *command && way.file.as_deref() == *file;
            assert!(rule.again.iter().any(is_it), "{id}");
        }
    }

    #[test]
    fn the_note_goes_away_once_every_shown_way_is_tried() {
        let mut rules = rule::embedded_projects();

        with(&mut rules, |_| false);
        assert_eq!(untried_note(&rules), Some(UNTRIED));
        with(&mut rules, |way| way.command != "npm ci");
        assert_eq!(untried_note(&rules), Some(UNTRIED));
        // One that no made-up folder is made again by does not count.
        with(&mut rules, |way| !way.command.contains("poetry"));
        assert_eq!(untried_note(&rules), None);
    }

    // `npm ci` makes a folder again from either of two lockfiles, and the demo has one of them.
    #[test]
    fn the_note_asks_for_the_lockfile_that_the_made_up_project_has() {
        let mut rules = rule::embedded_projects();
        let lockfile = |way: &Recipe| way.file.clone().unwrap_or_default();

        with(&mut rules, |way| {
            way.command != "npm ci" || lockfile(way) == "package-lock.json"
        });
        assert_eq!(untried_note(&rules), None);
        with(&mut rules, |way| lockfile(way) != "package-lock.json");
        assert_eq!(untried_note(&rules), Some(UNTRIED));
    }
}
