//! A made-up home with fake tools, shared by the tests that run whole commands.

use std::ffi::OsString;
use std::fs::{self, File, Permissions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output};

use clap::Parser;
use desilt::args::Args;
use desilt::prompt::Terminal;
use desilt::{App, Console};
use desilt_core::ports::{PortError, RunningApps};
use desilt_core::rule::{self, ProjectRule, Rule};
use desilt_platform::MacPlatform;
use tempfile::TempDir;

/// Nothing runs, whatever the Mac is doing.
pub struct Idle;

impl RunningApps for Idle {
    fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
        Ok(false)
    }

    fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
        Ok(false)
    }

    fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
        Ok(false)
    }
}

/// A home and a folder of fake tools, inside a temporary folder of their own.
pub struct Fake {
    _temp: TempDir,
    pub home: PathBuf,
    pub bin: PathBuf,
}

impl Fake {
    pub fn new() -> Fake {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let (home, bin) = (root.join("home"), root.join("bin"));
        fs::create_dir(&home).unwrap();
        fs::create_dir(&bin).unwrap();
        Fake {
            _temp: temp,
            home,
            bin,
        }
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    pub fn folder(&self, below_home: &str) -> PathBuf {
        let folder = self.home.join(below_home);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A file of `bytes` real bytes, so that they take room on the disk.
    pub fn file(&self, below_home: &str, bytes: usize) {
        let path = self.home.join(below_home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(path)
            .unwrap()
            .write_all(&vec![1; bytes])
            .unwrap();
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    pub fn tool(&self, name: &str, body: &str) {
        let path = self.bin.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
    }

    /// A `pnpm` of this version, whose store is in home. It only notes what it is told to clean.
    #[allow(dead_code, reason = "not every test program uses it")]
    pub fn pnpm(&self, version: &str) {
        self.file("Library/pnpm/store/v11/data", 1_000);
        let body = format!(
            "case \"$*\" in 'store path') echo \"$HOME/Library/pnpm/store/v11\";; \
             --version) echo {version};; *) echo \"$*\" >> \"$HOME/told\";; esac"
        );
        self.tool("pnpm", &body);
    }

    /// The `git` of this Mac among the tools.
    #[allow(dead_code, reason = "not every test program uses it")]
    pub fn real_git(&self) {
        symlink("/usr/bin/git", self.bin.join("git")).unwrap();
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    /// The whole program on this home, where nothing runs.
    pub fn app(&self, rules: Vec<Rule>, project_rules: Vec<ProjectRule>) -> App {
        let platform = MacPlatform::new(&self.home, self.bin.clone().into_os_string());
        App {
            rules,
            project_rules,
            platform: platform.unwrap().with_apps(Box::new(Idle)),
        }
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    /// What the program prints for these arguments and rules.
    pub fn run(&self, rules: Vec<Rule>, arguments: &[&str]) -> String {
        printed(&self.app(rules, Vec::new()), arguments)
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    /// The binary, with nothing of this process's environment.
    #[expect(clippy::disallowed_methods, reason = "runs the program under test")]
    pub fn binary(&self, arguments: &[&str]) -> Command {
        let path: OsString = self.bin.clone().into_os_string();
        let mut command = Command::new(env!("CARGO_BIN_EXE_desilt"));
        command
            .args(arguments)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", path);
        command
    }

    #[allow(dead_code, reason = "not every test program uses it")]
    pub fn output(&self, arguments: &[&str]) -> Output {
        self.binary(arguments).output().unwrap()
    }
}

#[allow(dead_code, reason = "not every test program uses it")]
/// What the program prints for these arguments, which have to work.
pub fn printed(app: &App, arguments: &[&str]) -> String {
    let args = Args::parse_from([&["desilt"], arguments].concat());
    let mut out = Vec::new();
    let mut console = Console {
        out: &mut out,
        interactive: false,
        prompt: &mut Terminal,
    };
    let code = desilt::run(args, app, &mut console).unwrap();
    assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
    String::from_utf8(out).unwrap()
}

#[allow(dead_code, reason = "not every test program uses it")]
pub fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

pub fn parsed(id: &str, tier: &str, body: &str) -> Rule {
    checked(id, tier, body, "")
}

/// Like [`parsed`], with a line about its precheck.
fn checked(id: &str, tier: &str, body: &str, precheck: &str) -> Rule {
    let text = format!(
        r#"
id = "{id}"
os = "macos"
tier = "{tier}"
{body}

[safety]
running = ["{id}-app"]
{precheck}

[text]
name = "The {id} cache"
recreated_by = "It is filled again"
cost = "Slower the first time"

[evidence]
source = "https://example.com"
verified = "Tool 1.0, macOS 27, 2026-12-26"
"#
    );
    rule::parse(id, &text).unwrap()
}

#[allow(dead_code, reason = "not every test program uses it")]
pub fn trash_rule(id: &str, tier: &str) -> Rule {
    let body = format!("action = \"trash\"\nlocation.paths = [\"{{user_caches}}/{id}\"]");
    parsed(id, tier, &body)
}

#[allow(dead_code, reason = "not every test program uses it")]
pub fn pnpm_rule() -> Rule {
    let body = r#"action.command = { program = "pnpm", args = ["store", "prune"], partial = true }
location.ask = { program = "pnpm", args = ["store", "path"] }"#;
    checked(
        "pnpm-store",
        "safe",
        body,
        "precheck = \"pnpm-12.23-or-later\"",
    )
}

#[allow(dead_code, reason = "not every test program uses it")]
pub fn npm_rule() -> Rule {
    let body = r#"action.command = { program = "npm", args = ["cache", "clean", "--force"], partial = false }
location.ask = { program = "npm", args = ["config", "get", "cache"], subdir = "_cacache" }"#;
    parsed("npm-cache", "safe", body)
}

#[allow(dead_code, reason = "not every test program uses it")]
/// Every entry below `folder`, and the folder itself, with size and modification time.
pub fn snapshot(folder: &Path, into: &mut Vec<(PathBuf, u64, i64, i64)>) {
    let metadata = fs::symlink_metadata(folder).unwrap();
    let changed = (metadata.mtime(), metadata.mtime_nsec());
    into.push((folder.to_owned(), metadata.len(), changed.0, changed.1));
    if metadata.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            snapshot(&entry, into);
        }
    }
}
