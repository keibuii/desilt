//! `scan` and `explain` on a made-up home. Nothing of the user's is read or written.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs::{self, File, Permissions};
    use std::io::{self, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode, Output, Stdio};

    use clap::Parser;
    use desilt::args::Args;
    use desilt::{App, Console};
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Rule};
    use desilt_platform::MacPlatform;
    use serde_json::Value;
    use tempfile::TempDir;

    /// Nothing runs, whatever the Mac is doing.
    struct Idle;

    impl RunningApps for Idle {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    /// A home and a folder of fake tools, inside a temporary folder of their own.
    struct Fake {
        _temp: TempDir,
        home: PathBuf,
        bin: PathBuf,
    }

    impl Fake {
        fn new() -> Fake {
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

        fn folder(&self, below_home: &str) -> PathBuf {
            let folder = self.home.join(below_home);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        /// A file of `bytes` real bytes, so that they take room on the disk.
        fn file(&self, below_home: &str, bytes: usize) {
            let path = self.home.join(below_home);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            File::create(path)
                .unwrap()
                .write_all(&vec![1; bytes])
                .unwrap();
        }

        fn tool(&self, name: &str, body: &str) {
            let path = self.bin.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
        }

        /// What the program prints for these arguments and rules.
        fn run(&self, rules: Vec<Rule>, arguments: &[&str]) -> String {
            let platform = MacPlatform::new(&self.home, self.bin.clone().into_os_string());
            let app = App {
                rules,
                platform: platform.unwrap().with_apps(Box::new(Idle)),
            };
            let args = Args::parse_from([&["desilt"], arguments].concat());
            let mut out = Vec::new();
            let mut console = Console {
                out: &mut out,
                interactive: false,
            };
            let code = desilt::run(args, &app, &mut console).unwrap();
            assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
            String::from_utf8(out).unwrap()
        }

        /// The binary, with nothing of this process's environment.
        #[expect(clippy::disallowed_methods, reason = "runs the program under test")]
        fn binary(&self, arguments: &[&str]) -> Command {
            let path: OsString = self.bin.clone().into_os_string();
            let mut command = Command::new(env!("CARGO_BIN_EXE_desilt"));
            command
                .args(arguments)
                .env_clear()
                .env("HOME", &self.home)
                .env("PATH", path);
            command
        }

        fn output(&self, arguments: &[&str]) -> Output {
            self.binary(arguments).output().unwrap()
        }
    }

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    fn parsed(id: &str, tier: &str, body: &str) -> Rule {
        let text = format!(
            r#"
id = "{id}"
os = "macos"
tier = "{tier}"
{body}

[safety]
running = ["{id}-app"]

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

    fn trash_rule(id: &str, tier: &str) -> Rule {
        let body = format!("action = \"trash\"\nlocation.paths = [\"{{user_caches}}/{id}\"]");
        parsed(id, tier, &body)
    }

    fn pnpm_rule() -> Rule {
        let body = r#"action.command = { program = "pnpm", args = ["store", "prune"], partial = true }
location.ask = { program = "pnpm", args = ["store", "path"] }"#;
        parsed("pnpm-store", "safe", body)
    }

    fn npm_rule() -> Rule {
        let body = r#"action.command = { program = "npm", args = ["cache", "clean", "--force"], partial = false }
location.ask = { program = "npm", args = ["config", "get", "cache"], subdir = "_cacache" }"#;
        parsed("npm-cache", "safe", body)
    }

    #[test]
    fn prints_groups_like_the_design() {
        let fake = Fake::new();
        fake.file("Library/Caches/alpha/data", 2_000_000);
        fake.file("Library/Caches/beta/data", 3_000_000);
        fake.file("Library/Caches/colima/data", 101_000_000);
        let rules = vec![trash_rule("beta", "rebuild"), trash_rule("alpha", "safe")];

        let printed = fake.run(rules, &["scan"]);

        let in_order = [
            "SAFE: comes back by itself",
            "[x] The alpha cache",
            "REBUILD: you may have to download or build again",
            "[ ] The beta cache",
            "NOT RECOGNIZED: shown only, never deleted",
            "~/Library/Caches/colima 101 MB",
            "Selected: at least 2 MB\n",
        ];
        let mut rest = printed.as_str();
        for part in in_order {
            let at = rest.find(part);
            let at = at.unwrap_or_else(|| panic!("{part:?} is missing or early:\n{printed}"));
            rest = &rest[at + part.len()..];
        }
        assert!(!printed.contains(fake.home.to_str().unwrap()), "{printed}");
        assert!(!printed.contains("clean\n"), "{printed}");
    }

    #[test]
    fn leaves_out_the_heading_of_an_empty_group() {
        let fake = Fake::new();
        fake.file("Library/Caches/beta/data", 1_000);

        let printed = fake.run(vec![trash_rule("beta", "rebuild")], &["scan"]);

        assert!(!printed.contains("SAFE"), "{printed}");
        assert!(!printed.contains("NOT RECOGNIZED"), "{printed}");
        assert!(printed.contains("Selected: at least 0 B\n"), "{printed}");
    }

    #[test]
    fn shows_an_unknown_size_for_a_partial_command() {
        let fake = Fake::new();
        fake.file("Library/pnpm/store/v10/data", 2_000_000);
        fake.tool("pnpm", "echo \"$HOME/Library/pnpm/store/v10\"");

        let printed = fake.run(vec![pnpm_rule(), npm_rule()], &["scan"]);

        assert!(printed.contains("unknown   what it frees"), "{printed}");
        assert!(printed.contains("Selected: at least 0 B\n"), "{printed}");
        assert!(
            printed.ends_with("Not checked, not installed: npm\n"),
            "{printed}"
        );
        assert!(!printed.contains("The npm-cache cache"), "{printed}");
    }

    #[test]
    fn says_how_many_folders_could_not_be_read() {
        let fake = Fake::new();
        let locked = ["one", "two"].map(|name| fake.folder(&format!("Library/Caches/a/{name}")));
        for folder in &locked {
            fs::set_permissions(folder, Permissions::from_mode(0o000)).unwrap();
        }

        let printed = fake.run(vec![trash_rule("a", "safe")], &["scan"]);

        // Given back first, so that the temporary folder can be removed.
        for folder in &locked {
            fs::set_permissions(folder, Permissions::from_mode(0o700)).unwrap();
        }
        let line = "skipped: 2 entries inside could not be read\n";
        assert!(printed.contains(line), "{printed}");
        assert_eq!(printed.matches("could not be read").count(), 1, "{printed}");
    }

    #[test]
    fn json_has_stable_fields() {
        let fake = Fake::new();
        fake.file("Library/Caches/alpha/data", 2_000_000);
        fake.file("Library/Caches/colima/data", 101_000_000);
        let rules = vec![trash_rule("alpha", "safe"), npm_rule()];

        let printed = fake.run(rules, &["scan", "--json"]);
        let json: Value = serde_json::from_str(&printed).unwrap();

        let items = json["items"].as_array().unwrap();
        let alpha = &items[0];
        assert_eq!(alpha["id"], "alpha");
        assert_eq!(alpha["tier"], "safe");
        assert!(alpha["at_least"].as_u64().unwrap() >= 2_000_000, "{alpha}");
        // `null` when snapshots of this Mac may hold what is removed.
        let snapshots = json["has_snapshots"].as_bool().unwrap();
        assert_eq!(alpha["likely"].is_null(), snapshots, "{alpha}");
        assert_eq!(alpha["hold"], Value::Null);
        assert_eq!(alpha["unreadable"], 0);
        assert_eq!(alpha["unmeasured"], 0);
        let path = fake.home.join("Library/Caches/alpha");
        assert_eq!(alpha["paths"], serde_json::json!([path.to_str()]));

        let npm = &items[1];
        assert_eq!(npm["hold"]["reason"], "tool_missing");
        assert_eq!(npm["hold"]["message"], "not checked: npm is not installed");
        assert_eq!(npm["at_least"], Value::Null);

        let colima = &json["unrecognized"][0];
        let path = fake.home.join("Library/Caches/colima");
        assert_eq!(colima["path"], path.to_str().unwrap());
        assert!(colima["size"].as_u64().unwrap() >= 101_000_000);
        assert_eq!(colima["unreadable"], 0);
        assert!(json.get("personal").is_none(), "{json}");
    }

    #[test]
    fn personal_adds_downloads_and_trash_or_says_no_access() {
        let fake = Fake::new();
        fake.file("Downloads/installer", 3_000_000);
        let locked = fake.folder("Downloads/locked");
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let trash = fake.folder(".Trash");
        fs::set_permissions(&trash, Permissions::from_mode(0o000)).unwrap();

        let without = fake.run(Vec::new(), &["scan"]);
        let printed = fake.run(Vec::new(), &["scan", "--personal"]);
        let json = fake.run(Vec::new(), &["scan", "--personal", "--json"]);

        for folder in [&trash, &locked] {
            fs::set_permissions(folder, Permissions::from_mode(0o700)).unwrap();
        }
        assert!(!without.contains("Downloads"), "{without}");
        assert!(
            printed.contains("PERSONAL: shown only, never deleted"),
            "{printed}"
        );
        let downloads = "~/Downloads 3 MB, not everything in it could be read\n";
        assert!(printed.contains(downloads), "{printed}");
        assert!(printed.contains("~/.Trash no access"), "{printed}");
        assert!(printed.contains("Selected: at least 0 B\n"), "{printed}");
        let json: Value = serde_json::from_str(&json).unwrap();
        assert!(json["personal"][0]["size"].as_u64().unwrap() >= 3_000_000);
        assert_eq!(json["personal"][0]["unreadable"], 1);
        assert_eq!(json["personal"][1]["size"], Value::Null);
        assert_eq!(json["personal"][1]["unreadable"], Value::Null);
        assert_eq!(json["personal"][1]["error"], "no_access");
    }

    #[test]
    fn says_which_tool_failed_and_how() {
        let cases = [
            (
                "exit 3",
                "exit status: 3; it was asked where it may not write or connect",
            ),
            // As pnpm 11 and older do to choose their store.
            (
                "echo > probe || exit 1\necho /store",
                "exit status: 1; it was asked where",
            ),
            ("echo store", "it did not name exactly one folder"),
        ];
        for (body, cause) in cases {
            let fake = Fake::new();
            fake.tool("npm", body);

            let printed = fake.run(vec![npm_rule()], &["scan"]);

            let sentence =
                format!("unknown   skipped: npm did not say where its cache is: {cause}");
            assert!(printed.contains(&sentence), "{printed}");
            assert!(!printed.contains("could be read"), "{printed}");
        }
    }

    #[test]
    fn personal_is_an_empty_list_when_neither_folder_is_there() {
        let printed = Fake::new().run(Vec::new(), &["scan", "--personal", "--json"]);

        let json: Value = serde_json::from_str(&printed).unwrap();
        assert_eq!(json["personal"], serde_json::json!([]), "{printed}");
    }

    #[test]
    fn explains_a_trash_rule_to_the_letter() {
        let fake = Fake::new();

        let printed = fake.run(vec![trash_rule("beta", "rebuild")], &["explain", "beta"]);

        let expected = "\
The beta cache (beta)
REBUILD: you may have to download or build again

Looks in              ~/Library/Caches/beta
Cleaned by            moving what is in it to the Trash
Comes back            It is filled again
Cost                  Slower the first time
Skipped while running beta-app
Tested                Tool 1.0, macOS 27, 2026-12-26
Source                https://example.com
";
        assert_eq!(printed, expected);
    }

    #[test]
    fn explains_a_command_rule_to_the_letter() {
        let text = r#"
id = "uv-cache"
os = "macos"
tier = "safe"
action.command = { program = "uv", args = ["cache", "clean"], partial = false }
location.ask = { program = "uv", args = ["cache", "dir"] }

[safety]
running = ["uv", "Some Editor.app"]
precheck = "uv-link-mode-not-symlink"
allow_git = "uv keeps checkouts in it"

[text]
name = "uv cache"
recreated_by = "uv downloads again"
cost = "Slower installs"
after = "uv sync"

[evidence]
source = "https://example.com/uv"
verified = "pending"
"#;
        let rules = vec![rule::parse("uv-cache", text).unwrap(), pnpm_rule()];
        let fake = Fake::new();

        let printed = fake.run(rules.clone(), &["explain", "uv-cache"]);
        let partial = fake.run(rules, &["explain", "pnpm-store"]);

        let expected = "\
uv cache (uv-cache)
SAFE: comes back by itself

Looks in              the folder that `uv cache dir` names
Cleaned by            running `uv cache clean`
Comes back            uv downloads again
Cost                  Slower installs
Afterwards            run `uv sync`
Skipped while running uv, Some Editor
Only when             uv is not set to link packages into its cache
Git repositories      uv keeps checkouts in it
Tested                not tested yet, so it is only shown
Source                https://example.com/uv
";
        assert_eq!(printed, expected);
        let keeps = "Cleaned by            running `pnpm store prune`, which keeps part of it\n";
        assert!(partial.contains(keeps), "{partial}");
    }

    #[test]
    fn names_the_home_that_cannot_be_used() {
        let fake = Fake::new();
        fake.file("plain", 1);
        for name in ["nowhere", "plain"] {
            let home = fake.home.join(name);
            let output = fake.binary(&["scan"]).env("HOME", &home).output().unwrap();

            assert_eq!(output.status.code(), Some(1));
            let expected = format!("cannot use `{}` as HOME", home.display());
            assert!(
                text(&output.stderr).contains(&expected),
                "{}",
                text(&output.stderr)
            );
        }
    }

    #[test]
    fn a_closed_pipe_is_not_an_error() {
        let fake = Fake::new();
        for arguments in [
            &["scan"][..],
            &["scan", "--json"],
            &["explain", "edge-cache"],
        ] {
            let (reader, writer) = io::pipe().unwrap();
            // Closed before the program starts, so that its first line already fails.
            drop(reader);
            let child = fake
                .binary(arguments)
                .stdout(writer)
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();

            let output = child.wait_with_output().unwrap();

            assert_eq!(output.status.code(), Some(0), "{arguments:?}");
            assert_eq!(text(&output.stderr), "", "{arguments:?}");
        }
    }

    #[test]
    fn scans_when_no_command_is_given() {
        let fake = Fake::new();
        fake.file("Library/Caches/Microsoft Edge/data", 1_000);

        let output = fake.output(&[]);

        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let printed = text(&output.stdout);
        assert!(printed.contains("[ ] Microsoft Edge cache"), "{printed}");
        assert_eq!(printed, text(&fake.output(&["scan"]).stdout));
    }

    #[test]
    fn explain_prints_source_and_cost() {
        let output = Fake::new().output(&["explain", "edge-cache"]);

        assert_eq!(output.status.code(), Some(0));
        let printed = text(&output.stdout);
        let edge = rule::embedded();
        let edge = rule::find(&edge, "edge-cache").unwrap();
        for part in [
            edge.evidence.source.as_str(),
            edge.text.cost.as_str(),
            edge.text.recreated_by.as_str(),
            "~/Library/Caches/Microsoft Edge",
            "not tested yet",
        ] {
            assert!(printed.contains(part), "{part:?}:\n{printed}");
        }
    }

    #[test]
    fn explain_unknown_id_lists_known_ids() {
        let output = Fake::new().output(&["explain", "nothing\x1b"]);

        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stdout), "");
        let error = text(&output.stderr);
        assert!(
            error.contains("no rule is called `nothing\\u{1b}`"),
            "{error}"
        );
        assert!(error.contains("edge-cache"), "{error}");
    }

    #[test]
    fn a_bad_argument_exits_with_two() {
        let output = Fake::new().output(&["scan", "--frobnicate"]);

        assert_eq!(output.status.code(), Some(2));
        assert!(text(&output.stderr).contains("--frobnicate"));
    }

    #[test]
    fn says_what_is_wrong_with_the_home() {
        let fake = Fake::new();
        let output = fake.binary(&["scan"]).env_remove("HOME").output().unwrap();

        assert_eq!(output.status.code(), Some(1));
        assert!(text(&output.stderr).contains("HOME is not set"));
    }

    /// Every entry below `folder`, and the folder itself, with size and modification time.
    fn snapshot(folder: &Path, into: &mut Vec<(PathBuf, u64, i64, i64)>) {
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

    #[test]
    fn scan_changes_nothing() {
        let fake = Fake::new();
        fake.file("Library/Caches/Microsoft Edge/Default/Cache/data_0", 1_000);
        fake.file("Library/Caches/colima/data", 1_000);
        fake.file("Downloads/installer", 1_000);
        let (mut before, mut after) = (Vec::new(), Vec::new());
        snapshot(&fake.home, &mut before);

        for arguments in [&["scan", "--personal"][..], &["scan", "--json"]] {
            assert_eq!(fake.output(arguments).status.code(), Some(0));
        }

        snapshot(&fake.home, &mut after);
        assert_eq!(before, after);
    }
}
