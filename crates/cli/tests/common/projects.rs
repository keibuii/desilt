//! Rules and projects on a made-up home, shared by the tests of `scan <FOLDER>` and of
//! `clean <FOLDER>`.

use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use desilt_core::rule::{self, ProjectRule, Verified};

use crate::common::{Fake, printed, snapshot, text};

const DAY: u64 = 24 * 60 * 60;
/// What is printed before the search in the folders at `roots` in home.
pub fn looking(roots: &[&str]) -> String {
    let roots: Vec<String> = roots.iter().map(|root| format!("~/{root}")).collect();
    let roots = roots.join(", ");
    format!("Looking for build folders in {roots}, which can take a while...\n")
}

/// A rule as if it had been tried. `again` are the lines about how to make the folder again.
pub fn project_rule(id: &str, folder: &str, made_by: &str, again: &str) -> ProjectRule {
    let text = format!(
        r#"
id = "{id}"

[folder]
{folder}

[safety]
running = ["{id}-tool"]

[text]
name = "{made_by} folder"
made_by = "{made_by}"
recreated_by = "{made_by} makes it again"
cost = "The next build takes longer"

[[again]]
{again}
source = "https://example.com/{id}"
verified = "Tool 1.0, macOS 27, 2026-12-27"
"#
    );
    rule::parse_project(id, &text).unwrap()
}

pub fn rules() -> Vec<ProjectRule> {
    let target = r#"names = ["target"]
beside = [["Cargo.toml"]]
marks = ["CACHEDIR.TAG"]
known = ["CACHEDIR.TAG", "debug/"]"#;
    let modules = r#"names = ["node_modules"]
beside = [["package.json"]]"#;
    let next = r#"names = [".next"]
beside = [["package.json"]]
marks = ["BUILD_ID"]"#;
    let venv = r#"names = [".venv"]
marks = ["pyvenv.cfg"]"#;
    let npm = "command = \"npm ci\"\nfile = \"package-lock.json\"";
    let uv = "command = \"uv sync\"\nfile = \"uv.lock\"";
    vec![
        project_rule(
            "cargo-target",
            target,
            "Cargo",
            r#"command = "cargo build""#,
        ),
        project_rule("node-modules", modules, "npm", npm),
        project_rule("next-build", next, "Next.js", r#"command = "next build""#),
        project_rule("python-venv", venv, "Python", uv),
    ]
}

/// The rule as if nobody had tried it, whatever it says itself.
pub fn untried(mut rule: ProjectRule) -> ProjectRule {
    for way in &mut rule.again {
        way.evidence.verified = Verified::Pending;
    }
    if let Some(parts) = &mut rule.parts {
        parts.evidence.verified = Verified::Pending;
    }
    rule
}

/// Makes a repository in `folder`, which ignores what `ignored` says.
#[expect(clippy::disallowed_methods, reason = "a test makes its repository")]
pub fn repository(fake: &Fake, folder: &str, ignored: &str) {
    let made = fake.folder(folder);
    fs::write(made.join(".gitignore"), ignored).unwrap();
    let mut git = Command::new("/usr/bin/git");
    git.current_dir(&made)
        .env_clear()
        .env("HOME", &fake.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "-q"]);
    let ran = git.output().unwrap();
    assert!(ran.status.success(), "{}", text(&ran.stderr));
}

/// The time `days` ago, and an hour more, so that a slow test cannot change the day.
pub fn days_ago(days: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(days * DAY + 3_600)
}

/// Gives everything in the folder this time.
pub fn date(folder: &Path, time: SystemTime) {
    if folder.is_dir() {
        let entries = fs::read_dir(folder).unwrap();
        entries.for_each(|entry| date(&entry.unwrap().path(), time));
    }
    File::open(folder).unwrap().set_modified(time).unwrap();
}

/// `~/code` as the design shows it, with sizes that a test can write.
pub fn like_the_design() -> Fake {
    let fake = Fake::new();
    fake.real_git();
    let mb = |file: &str, size: usize| fake.file(&format!("code/{file}"), size * 1_000_000);
    for (project, ignored) in [
        ("engine", "target/\n"),
        ("shop", "node_modules/\n.next/\n"),
        ("old-tool", "*.log\n"),
        ("parser", "target/\n"),
    ] {
        repository(&fake, &format!("code/{project}"), ignored);
    }
    for file in [
        "engine/Cargo.toml",
        "engine/target/CACHEDIR.TAG",
        "parser/Cargo.toml",
        "parser/target/CACHEDIR.TAG",
        "parser/target/samples/one.txt",
        "shop/package.json",
        "shop/package-lock.json",
        "shop/.next/BUILD_ID",
        "old-tool/package.json",
        "old-tool/package-lock.json",
        "api/.venv/pyvenv.cfg",
    ] {
        fake.file(&format!("code/{file}"), 1);
    }
    mb("engine/target/debug/engine", 6);
    mb("parser/target/debug/parser", 5);
    mb("shop/node_modules/left-pad/index.js", 4);
    mb("old-tool/node_modules/left-pad/index.js", 3);
    mb("shop/.next/server.js", 2);
    mb("api/.venv/lib.py", 1);
    date(&fake.home.join("code/engine/target"), days_ago(3));
    date(&fake.home.join("code/shop/node_modules"), days_ago(245));
    date(&fake.home.join("code/shop/.next"), days_ago(245));
    fake
}

/// What `scan` prints for the folders at `roots` in home, with `more` after them.
pub fn scan(fake: &Fake, roots: &[&str], more: &[&str]) -> String {
    let roots: Vec<String> = roots.iter().map(|root| below(fake, root)).collect();
    let named = roots.iter().map(String::as_str);
    let arguments: Vec<&str> = ["scan"].into_iter().chain(named).collect();
    printed(&fake.app(Vec::new(), rules()), &[&arguments, more].concat())
}

pub fn below(fake: &Fake, path: &str) -> String {
    fake.home.join(path).to_str().unwrap().to_owned()
}

/// What the program says about these arguments, which it refuses. Returns what it had printed
/// before that, and why.
pub fn refused(fake: &Fake, arguments: &[&str]) -> (String, String) {
    let mut before = Vec::new();
    snapshot(&fake.home, &mut before);
    let output = fake.output(arguments);
    let mut after = Vec::new();
    snapshot(&fake.home, &mut after);
    assert_eq!(output.status.code(), Some(2), "{arguments:?}");
    assert_eq!(before, after, "{arguments:?}");
    let [printed, why] = [&output.stdout, &output.stderr].map(|bytes| text(bytes).to_owned());
    (printed, why)
}
