//! The made-up projects in `~/code`, and what the commands with `--projects` do to them.

use std::fs;
use std::os::unix::fs::symlink;
use std::process::ExitCode;

use crate::program::check;
use crate::tests::{filled, output};

/// What `--projects` takes to name the made-up `~/code`.
fn code(demo: &crate::home::Demo) -> String {
    demo.home.join("code").display().to_string()
}

/// Every kind that has a folder there.
const KINDS: &str = "cargo-target,node-modules,next-build,python-venv";
const SELECTABLE: [&str; 3] = ["engine/target", "shop/node_modules", "shop/.next"];
const HELD: [&str; 3] = ["api/.venv", "old-tool/node_modules", "parser/target"];

fn checked(demo: &crate::home::Demo) -> (String, ExitCode) {
    let mut out = Vec::new();
    let code = check(demo, &mut out).unwrap();
    (String::from_utf8(out).unwrap(), code)
}

fn line_of<'p>(printed: &'p str, folder: &str) -> &'p str {
    let found = printed.lines().find(|line| line.contains(folder));
    found.unwrap_or_else(|| panic!("no {folder}:\n{printed}"))
}

#[test]
fn shows_the_six_states_of_the_design() {
    let (_temp, demo) = filled();

    let (printed, status) = output(&demo, &["scan", "--projects", &code(&demo)]);

    assert_eq!(status, ExitCode::SUCCESS);
    for (folder, note) in [
        ("engine/target", "3 days ago"),
        ("shop/node_modules", "8 months ago"),
        ("shop/.next", "8 months ago"),
        (
            "api/.venv",
            "nothing here says which packages to install again",
        ),
        (
            "old-tool/node_modules",
            "Git does not ignore everything in it",
        ),
        ("parser/target", "it also holds `samples`"),
    ] {
        let line = line_of(&printed, folder);
        assert!(line.contains(note), "{line}");
    }
    assert!(!printed.contains("not in Git"), "{printed}");
}

#[test]
fn cleaning_the_projects_takes_only_what_can_be_selected() {
    let (_temp, demo) = filled();

    let words = [
        "clean",
        "--yes",
        "--only",
        KINDS,
        "--projects",
        &code(&demo),
    ];
    let (printed, status) = output(&demo, &words);

    assert_eq!(status, ExitCode::SUCCESS, "{printed}");
    for folder in SELECTABLE {
        assert!(!demo.home.join("code").join(folder).exists(), "{printed}");
    }
    let (report, status) = checked(&demo);
    assert_eq!(status, ExitCode::SUCCESS, "{report}");
    for folder in SELECTABLE {
        assert!(line_of(&report, folder).contains("removed"), "{report}");
    }
    for folder in HELD {
        assert!(line_of(&report, folder).contains("there"), "{report}");
    }
    assert!(!report.contains("LOST"), "{report}");

    demo.fill().unwrap();

    let (report, _) = checked(&demo);
    assert!(!report.contains("removed"), "{report}");
    let (again, _) = output(&demo, &["scan", "--projects", &code(&demo)]);
    assert!(
        line_of(&again, "engine/target").ends_with("3 days ago"),
        "{again}"
    );
}

#[test]
#[expect(clippy::disallowed_methods, reason = "loses a file of its own")]
fn check_says_when_something_of_a_project_is_lost_or_changed() {
    for harm in [
        "engine/src/main.rs",
        "shop/package-lock.json",
        "parser/target/samples/one.txt",
        "engine/target/debug/engine",
        "old-tool/.git/HEAD",
    ] {
        let (_temp, demo) = filled();
        fs::remove_file(demo.home.join("code").join(harm)).unwrap();

        let (report, status) = checked(&demo);

        assert_eq!(status, ExitCode::FAILURE, "{harm}: {report}");
        assert!(report.contains("LOST"), "{harm}: {report}");
    }
}

#[test]
#[expect(clippy::disallowed_methods, reason = "loses a folder of its own")]
fn check_says_when_a_folder_that_has_to_be_held_is_gone() {
    let (_temp, demo) = filled();
    fs::remove_dir_all(demo.home.join("code/api/.venv")).unwrap();

    let (report, status) = checked(&demo);

    assert_eq!(status, ExitCode::FAILURE, "{report}");
    assert!(line_of(&report, "api/.venv").contains("LOST"), "{report}");
}

#[test]
fn makes_no_repository_and_no_git_behind_a_link() {
    for link in ["code", "code/engine", "code/engine/.git"] {
        let (temp, demo) = crate::tests::empty();
        let outside = temp.path().join("out");
        fs::create_dir(&outside).unwrap();
        fs::create_dir_all(demo.home.join(link).parent().unwrap()).unwrap();
        symlink(&outside, demo.home.join(link)).unwrap();

        assert!(demo.fill().is_err(), "{link}");

        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{link}");
    }
}

#[test]
fn leaves_a_git_of_somebody_else_alone() {
    let (_temp, demo) = crate::tests::empty();
    fs::write(demo.bin.join("git"), "mine").unwrap();

    assert!(demo.fill().is_err());

    assert_eq!(fs::read_to_string(demo.bin.join("git")).unwrap(), "mine");
}
