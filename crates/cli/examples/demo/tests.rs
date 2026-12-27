//! The demo itself, over a made-up home in a temporary folder.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::ExitCode;

use desilt::Console;
use desilt::args::Command;
use desilt::prompt::Terminal;
use tempfile::TempDir;

use crate::caches::{CACHES, NPM, OWN_FILES, PNPM_UNUSED, PNPM_USED, UV_UNUSED, UV_USED};
use crate::home::Demo;
use crate::program::{check, parsed, unlocked};

pub(crate) fn empty() -> (TempDir, Demo) {
    let temp = TempDir::new().unwrap();
    let demo = Demo::new(temp.path()).unwrap();
    (temp, demo)
}

pub(crate) fn filled() -> (TempDir, Demo) {
    let temp = TempDir::new().unwrap();
    let demo = Demo::new(temp.path()).unwrap();
    demo.fill().unwrap();
    (temp, demo)
}

/// What the program prints, and its exit code.
pub(crate) fn output(demo: &Demo, words: &[&str]) -> (String, ExitCode) {
    let args = parsed(words).unwrap();
    let mut out = Vec::new();
    let mut console = Console {
        out: &mut out,
        interactive: false,
        prompt: &mut Terminal,
    };
    let app = demo.app().unwrap();
    let code = desilt::run(args, &app, &mut console).unwrap();
    (String::from_utf8(out).unwrap(), code)
}

fn left(demo: &Demo) -> Vec<&'static str> {
    let paths = CACHES.iter().map(|(path, _)| *path);
    paths.filter(|path| demo.home.join(path).exists()).collect()
}

#[test]
fn shows_every_rule_and_holds_only_firefox() {
    let (_temp, demo) = filled();

    let (printed, code) = output(&demo, &["scan"]);

    assert_eq!(code, ExitCode::SUCCESS);

    for rule in unlocked() {
        let mut lines = printed.lines();
        let line = lines.find(|line| line.contains(&rule.text.name));
        let line = line.unwrap_or_else(|| panic!("{}:\n{printed}", rule.id.0));
        let is_firefox = rule.id.0 == "firefox-cache";
        assert_eq!(line.contains("skipped"), is_firefox, "{line}");
    }
    assert!(printed.contains("Some Other App"), "{printed}");
    assert!(!printed.contains("not installed"), "{printed}");
}

#[test]
fn cleaning_everything_keeps_every_own_file() {
    let (_temp, demo) = filled();
    let all: Vec<String> = unlocked().into_iter().map(|rule| rule.id.0).collect();

    let named = all.join(",");
    let (printed, code) = output(&demo, &["clean", "--yes", "--only", &named]);

    // Firefox was named, and is held.
    assert_eq!(code, ExitCode::from(3), "{printed}");
    let expected = [
        "Library/Caches/Firefox/Profiles/demo.default/cache2/entries/data",
        // `pnpm store prune` keeps what is in use.
        PNPM_USED,
        "Library/Caches/Some Other App/data",
    ];
    assert_eq!(left(&demo), expected);
    assert!(demo.check(&mut Vec::new()).unwrap());
    demo.fill().unwrap();
    assert_eq!(left(&demo).len(), CACHES.len());
}

#[test]
fn cleaning_without_names_leaves_what_may_need_a_command() {
    let (_temp, demo) = filled();

    let (printed, code) = output(&demo, &["clean", "--yes"]);

    assert_eq!(code, ExitCode::SUCCESS, "{printed}");
    assert!(!left(&demo).contains(&NPM));
    // Some projects need `pnpm install` once that is gone.
    assert!(left(&demo).contains(&PNPM_UNUSED), "{printed}");
}

#[test]
fn the_light_rule_of_uv_keeps_what_is_used() {
    let (_temp, demo) = filled();

    let words = ["clean", "--yes", "--only", "uv-cache-unused"];
    let (printed, code) = output(&demo, &words);

    assert_eq!(code, ExitCode::SUCCESS, "{printed}");
    assert!(left(&demo).contains(&UV_USED));
    assert!(!left(&demo).contains(&UV_UNUSED));
    assert_eq!(left(&demo).len(), CACHES.len() - 1);
    assert!(demo.check(&mut Vec::new()).unwrap());
}

#[test]
fn nothing_goes_to_the_trash() {
    for words in [
        &["clean"][..],
        &["clean", "--yes"],
        &["clean", "--dry-run"],
        &["clean", "--projects", "code"],
    ] {
        match parsed(words).unwrap().command {
            Some(Command::Clean(clean)) => assert!(clean.permanent, "{words:?}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
#[expect(clippy::disallowed_methods, reason = "loses a file of its own")]
fn says_when_an_own_file_is_lost_or_changed() {
    let (_temp, demo) = filled();
    fs::write(demo.home.join(OWN_FILES[0]), "other").unwrap();
    fs::remove_file(demo.home.join(OWN_FILES[1])).unwrap();
    let mut out = Vec::new();

    let code = check(&demo, &mut out).unwrap();

    assert_eq!(code, ExitCode::FAILURE);
    let printed = String::from_utf8(out).unwrap();
    assert_eq!(printed.matches("LOST").count(), 2, "{printed}");
    assert!(!demo.home.join(OWN_FILES[1]).exists());
    assert!(demo.is_filled());
}

#[test]
fn checks_nothing_before_the_home_is_complete() {
    let temp = TempDir::new().unwrap();
    let demo = Demo::new(temp.path()).unwrap();

    assert!(check(&demo, &mut Vec::new()).is_err());

    assert!(!demo.home.join(OWN_FILES[0]).exists());
}

#[test]
fn makes_nothing_behind_a_link() {
    for link in [
        "target",
        "target/demo",
        "target/demo/home",
        "target/demo/bin",
    ] {
        let temp = TempDir::new().unwrap();
        let (project, outside) = (temp.path().join("in"), temp.path().join("out"));
        fs::create_dir(&outside).unwrap();
        fs::create_dir_all(project.join(link).parent().unwrap()).unwrap();
        symlink(&outside, project.join(link)).unwrap();

        assert!(Demo::new(&project).is_err(), "{link}");

        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{link}");
    }
}

/// `link` gets a folder with a `config` of somebody else, and the made-up home.
#[track_caller]
fn stops_at(link: impl Fn(&Path, &Path) -> io::Result<()>) {
    let temp = TempDir::new().unwrap();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("config"), "mine").unwrap();
    let demo = Demo::new(temp.path()).unwrap();
    link(&real, &demo.home).unwrap();

    assert!(demo.fill().is_err());

    assert_eq!(fs::read_to_string(real.join("config")).unwrap(), "mine");
    assert!(!demo.is_filled());
}

#[test]
fn writes_over_no_file_that_a_link_leads_to() {
    stops_at(|real, home| symlink(real, home.join(".ssh")));
    stops_at(|real, home| {
        fs::create_dir(home.join(".ssh"))?;
        symlink(real.join("config"), home.join(".ssh/config"))
    });
    stops_at(|real, home| {
        fs::create_dir(home.join(".ssh"))?;
        fs::hard_link(real.join("config"), home.join(".ssh/config"))
    });
}
