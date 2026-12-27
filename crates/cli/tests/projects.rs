//! `scan --projects` and `explain` for build folders, on a made-up home and with the Git of
//! this Mac. Nothing of the user's is read or written.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
    use std::fs::{self, File, Permissions};
    use std::io::{self, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use clap::Parser;
    use desilt::Console;
    use desilt::args::Args;
    use desilt::prompt::Terminal;
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, ProjectRule};
    use serde_json::{Value, json};

    use crate::common::{Fake, printed, snapshot, text};

    const DAY: u64 = 24 * 60 * 60;
    /// What is printed before the search.
    const LOOKING: &str = "Looking for build folders, which can take a while...\n";

    /// A rule as if it had been tried. `again` are the lines about how to make the folder again.
    fn project_rule(id: &str, folder: &str, made_by: &str, again: &str) -> ProjectRule {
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

    fn rules() -> Vec<ProjectRule> {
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

    /// Makes a repository in `folder`, which ignores what `ignored` says.
    #[expect(clippy::disallowed_methods, reason = "a test makes its repository")]
    fn repository(fake: &Fake, folder: &str, ignored: &str) {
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
    fn days_ago(days: u64) -> SystemTime {
        SystemTime::now() - Duration::from_secs(days * DAY + 3_600)
    }

    /// Gives everything in the folder this time.
    fn date(folder: &Path, time: SystemTime) {
        if folder.is_dir() {
            let entries = fs::read_dir(folder).unwrap();
            entries.for_each(|entry| date(&entry.unwrap().path(), time));
        }
        File::open(folder).unwrap().set_modified(time).unwrap();
    }

    fn seconds(time: SystemTime) -> u64 {
        time.duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    /// `~/code` as the design shows it, with sizes that a test can write.
    fn like_the_design() -> Fake {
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
    fn scan(fake: &Fake, roots: &[&str], more: &[&str]) -> String {
        let roots: Vec<String> = roots.iter().map(|root| below(fake, root)).collect();
        let named = roots.iter().flat_map(|root| ["--projects", root]);
        let arguments: Vec<&str> = ["scan"].into_iter().chain(named).collect();
        printed(&fake.app(Vec::new(), rules()), &[&arguments, more].concat())
    }

    fn below(fake: &Fake, path: &str) -> String {
        fake.home.join(path).to_str().unwrap().to_owned()
    }

    fn json_of(fake: &Fake, roots: &[&str]) -> Value {
        serde_json::from_str(&scan(fake, roots, &["--json"])).unwrap()
    }

    #[test]
    fn lists_the_build_folders_like_the_design() {
        let printed = scan(&like_the_design(), &["code"], &[]);

        let expected = "\
Looking for build folders, which can take a while...

IN YOUR PROJECTS                 at least   last changed
  [ ] engine/target              6 MB       3 days ago
  [ ] parser/target              5 MB       skipped: it also holds `samples`, which Cargo did not make
  [ ] shop/node_modules          4 MB       8 months ago
  [ ] old-tool/node_modules      3 MB       skipped: Git does not ignore everything in it
  [ ] shop/.next                 2 MB       8 months ago
  [ ] api/.venv                  1 MB       skipped: nothing here says which packages to install again

Nothing is selected for you.     Next: desilt clean --projects ~/code
";
        assert_eq!(printed, expected);
    }

    /// What JSON says about one of the folders, without the sizes that depend on the disk.
    fn told(document: &Value, path: &str) -> Value {
        let folders = document["projects"].as_array().unwrap();
        let mut found = folders.iter().filter(|folder| {
            let whole = folder["path"].as_str().unwrap();
            whole.starts_with('/') && whole.ends_with(path)
        });
        let mut told = found.next().unwrap().clone();
        assert!(found.next().is_none(), "{path} is listed twice");
        let fields = told.as_object_mut().unwrap();
        fields.remove("path").unwrap();
        let at_least = fields.remove("at_least").unwrap().as_u64().unwrap();
        let likely = fields.remove("likely").unwrap();
        match document["has_snapshots"].as_bool().unwrap() {
            true => assert_eq!(likely, Value::Null),
            false => assert_eq!(likely.as_u64(), Some(at_least)),
        }
        assert!(at_least >= 1_000_000, "{at_least}");
        told
    }

    #[test]
    fn tells_a_program_everything_about_each_folder() {
        let fake = like_the_design();
        let changed = |path: &str| {
            let folder = fs::metadata(fake.home.join(path)).unwrap();
            seconds(folder.modified().unwrap())
        };

        let printed = scan(&fake, &["code"], &["--json"]);

        assert!(printed.starts_with('{'), "{printed}");
        let document: Value = serde_json::from_str(&printed).unwrap();
        let fields: Vec<&String> = document.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["has_snapshots", "projects", "unreadable_folders"]);
        assert_eq!(document["unreadable_folders"], 0);
        assert_eq!(document["projects"].as_array().unwrap().len(), 6);
        assert_eq!(
            told(&document, "/code/engine/target"),
            json!({
                "id": "cargo-target",
                "unmeasured": 0,
                "unreadable": 0,
                "last_changed": changed("code/engine/target"),
                "in_git": true,
                "make_again": "cargo build",
                "hold": null,
            })
        );
        // Held before anyone asked for its repository, and nothing says how to make it again.
        let venv = told(&document, "/code/api/.venv");
        assert_eq!(venv["in_git"], Value::Null);
        assert_eq!(venv["make_again"], Value::Null);
        assert_eq!(
            venv["hold"],
            json!({
                "reason": "no_record",
                "message": "skipped: nothing here says which packages to install again",
            })
        );
        let seen = told(&document, "/code/old-tool/node_modules");
        assert_eq!(seen["in_git"], true);
        assert_eq!(seen["hold"]["reason"], "seen_by_git");
    }

    #[test]
    fn says_of_a_folder_in_no_repository_that_it_is_not_in_git() {
        let fake = Fake::new();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);

        let printed = scan(&fake, &["code"], &[]);
        let document = json_of(&fake, &["code"]);

        let line = "  [ ] target                     4 KB       today; not in Git\n";
        assert!(printed.contains(line), "{printed}");
        assert_eq!(document["projects"][0]["in_git"], false);
    }

    #[test]
    fn writes_out_names_that_could_steer_a_terminal() {
        let fake = Fake::new();
        let odd = "code/a\u{1b}[2Jb\u{202e}c";
        fake.file(&format!("{odd}/Cargo.toml"), 1);
        fake.file(&format!("{odd}/target/CACHEDIR.TAG"), 1);
        fake.file(&format!("{odd}/target/x\u{9b}y"), 1);
        let steers = |text: &str| {
            let mut characters = text.chars().filter(|&c| c != '\n');
            characters.any(|c| c.is_control() || c == '\u{202e}')
        };

        for root in ["code", odd] {
            let screen = scan(&fake, &[root], &[]);
            let document = scan(&fake, &[root], &["--json"]);

            assert!(!steers(&screen), "{screen:?}");
            assert!(screen.contains("`x\\u{9b}y`"), "{screen}");
            assert!(!steers(&document), "{document:?}");
            let read: Value = serde_json::from_str(&document).unwrap();
            let path = read["projects"][0]["path"].as_str().unwrap();
            assert_eq!(path, below(&fake, &format!("{odd}/target")));
        }
        assert!(scan(&fake, &["code"], &[]).contains("a\\u{1b}[2Jb\\u{202e}c/target"));
    }

    #[test]
    fn changes_nothing_at_all_in_home() {
        let fake = like_the_design();
        let mut before = Vec::new();
        snapshot(&fake.home, &mut before);

        scan(&fake, &["code"], &[]);
        scan(&fake, &["code"], &["--json"]);

        let mut after = Vec::new();
        snapshot(&fake.home, &mut after);
        assert!(before.len() > 40, "{}", before.len());
        assert_eq!(before, after);
        assert!(!fake.home.join("Library").exists());
    }

    /// A monorepo, in which only the project at the top says what to install.
    fn monorepo() -> Fake {
        let fake = Fake::new();
        fake.file("code/mono/package-lock.json", 1);
        for project in ["mono", "mono/packages/a", "mono/packages/b"] {
            fake.file(&format!("code/{project}/package.json"), 1);
            fake.file(&format!("code/{project}/node_modules/dep.js"), 1_000_000);
        }
        fake
    }

    #[test]
    fn gathers_the_packages_of_a_monorepo_on_the_screen_and_not_in_json() {
        let fake = monorepo();

        let printed = scan(&fake, &["code"], &[]);
        let document = json_of(&fake, &["code"]);

        let expected = "
IN YOUR PROJECTS                 at least   last changed
  [ ] mono/node_modules          1 MB       today; not in Git
  [ ] 2 more node_modules        2 MB       skipped: nothing beside them says which packages to install again

Nothing is selected";
        assert!(printed.contains(expected), "{printed}");
        assert_eq!(document["projects"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn writes_paths_from_home_when_several_folders_are_named() {
        let fake = like_the_design();

        let printed = scan(&fake, &["code/shop", "code/engine"], &[]);

        let expected = "
IN YOUR PROJECTS                 at least   last changed
  [ ] ~/code/engine/target       6 MB       3 days ago
  [ ] ~/code/shop/node_modules   4 MB       8 months ago
  [ ] ~/code/shop/.next          2 MB       8 months ago

Nothing is selected for you.     \
Next: desilt clean --projects ~/code/shop --projects ~/code/engine
";
        assert_eq!(printed, format!("{LOOKING}{expected}"));
    }

    #[test]
    fn lists_a_folder_once_that_two_named_folders_lead_to() {
        let fake = like_the_design();

        let twice = scan(&fake, &["code/shop", "code/shop"], &[]);
        let inside = scan(&fake, &["code/shop", "code"], &[]);

        assert_eq!(twice, scan(&fake, &["code/shop"], &[]));
        assert_eq!(inside.matches("[ ]").count(), 6, "{inside}");
    }

    /// What a shell makes of the words after `desilt clean` in the last line of a scan.
    #[expect(clippy::disallowed_methods, reason = "a test asks the shell")]
    fn pasted(fake: &Fake, shell: &str, printed: &str) -> Vec<String> {
        let (_, words) = printed.split_once("Next: desilt clean ").unwrap();
        let script = format!("printf '%s\\0' {words}");
        let mut run = Command::new(shell);
        run.args(["-c", &script])
            .env_clear()
            .env("HOME", &fake.home);
        let ran = run.output().unwrap();
        assert!(ran.status.success(), "{script}: {}", text(&ran.stderr));
        let words = text(&ran.stdout).split_terminator('\0');
        words.map(str::to_owned).collect()
    }

    #[test]
    fn the_command_it_ends_with_can_be_pasted_into_a_shell() {
        let fake = Fake::new();
        let names = [
            "plain-1.0_x",
            "my code",
            "it's $HOME `id` \"now\" * ? ; & | < > ( ) [a] {b,c} #! ~ \\ %",
            "tab\tline\nescape\u{1b}[2Jturn\u{202e}' end!! \\",
            "mã nguồn",
            "-rf",
            "~root",
        ];
        let mut expected = Vec::new();
        for name in names {
            fake.file(&format!("{name}/Cargo.toml"), 1);
            fake.file(&format!("{name}/target/CACHEDIR.TAG"), 1);
            expected.extend(["--projects".to_owned(), below(&fake, name)]);
        }

        let printed = scan(&fake, &names, &[]);

        for shell in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
            assert_eq!(pasted(&fake, shell, &printed), expected, "{shell}");
        }
        assert!(printed.contains(" --projects ~/plain-1.0_x "), "{printed}");
        assert!(printed.contains(" --projects ~/'my code' "), "{printed}");
    }

    #[test]
    fn says_when_nothing_was_found_or_could_be_looked_into() {
        let fake = Fake::new();
        fake.folder("code/empty");
        let nothing = format!("{LOOKING}No build folders that desilt knows were found there.\n");
        assert_eq!(scan(&fake, &["code"], &[]), nothing);

        let closed = fake.folder("code/closed");
        fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();
        let printed = scan(&fake, &["code"], &[]);
        let document = json_of(&fake, &["code"]);
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();

        let expected = format!("{nothing}1 folder could not be looked into.\n");
        assert_eq!(printed, expected);
        assert_eq!(document["projects"], json!([]));
        assert_eq!(document["unreadable_folders"], 1);
    }

    /// What happened, in order.
    type Events = Arc<Mutex<Vec<&'static str>>>;

    /// A screen that notes when something is written to it, and when that is shown.
    struct Screen(Events);

    impl Write for Screen {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().push("written");
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.lock().unwrap().push("shown");
            Ok(())
        }
    }

    /// Nothing runs, and that this was asked is noted.
    struct Noting(Events);

    impl RunningApps for Noting {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            self.0.lock().unwrap().push("asked");
            Ok(false)
        }

        fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    #[test]
    fn shows_that_it_is_looking_before_it_looks() {
        let fake = Fake::new();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        let events = Events::default();
        let mut app = fake.app(Vec::new(), rules());
        app.platform = app.platform.with_apps(Box::new(Noting(events.clone())));
        let mut console = Console {
            out: &mut Screen(events.clone()),
            interactive: false,
            prompt: &mut Terminal,
        };
        let args = Args::parse_from(["desilt", "scan", "--projects", &below(&fake, "code")]);

        let _ = desilt::run(args, &app, &mut console).unwrap();

        let mut events = events.lock().unwrap().clone();
        events.dedup();
        let expected = ["written", "shown", "asked", "written", "shown"];
        assert_eq!(events, expected);
    }

    /// What the program says about these arguments, which it refuses. Returns what it had printed
    /// before that, and why.
    fn refused(fake: &Fake, arguments: &[&str]) -> (String, String) {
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

    #[test]
    fn refuses_a_folder_before_anything_is_looked_for() {
        let fake = Fake::new();
        fake.folder("code");
        fake.folder("Documents/code");
        fake.file("notes", 1);
        let protected =
            "Documents, Desktop, Downloads and other protected folders are never cleaned";
        let outside = "only folders inside your home folder can be searched";
        let bin = fake.bin.to_str().unwrap();
        for (typed, shown, reason) in [
            ("Documents/code", "~/Documents/code", protected),
            ("Documents", "~/Documents", protected),
            ("gone", "~/gone", "there is no such folder"),
            ("a\u{1b}[2J", "~/a\\u{1b}[2J", "there is no such folder"),
            ("notes", "~/notes", "it is not a folder"),
            ("", "~", outside),
            (bin, bin, outside),
        ] {
            // One that can be searched comes first.
            let [code, typed] = ["code", typed].map(|path| below(&fake, path));
            let named = ["scan", "--projects", &code, "--projects", &typed];
            for more in [&[][..], &["--json"]] {
                let (printed, why) = refused(&fake, &[&named[..], more].concat());

                assert_eq!(why, format!("desilt: cannot look in `{shown}`: {reason}\n"));
                assert_eq!(printed, "");
            }
        }
    }

    // A shell replaces it only at the start of a word, and the folder is there.
    #[test]
    fn says_of_a_tilde_that_reaches_it_that_the_shell_left_it() {
        let fake = Fake::new();
        fake.folder("code");
        for typed in ["~/code", "~", "~someone/code"] {
            let (printed, why) = refused(&fake, &["scan", &format!("--projects={typed}")]);

            let expected = format!(
                "desilt: cannot look in `{typed}`: the shell did not replace the `~`. Write it \
                 after a space and not after `=`, and without quotes\n"
            );
            assert_eq!(why, expected);
            assert_eq!(printed, "");
        }
    }

    #[test]
    fn refuses_a_folder_that_only_the_search_can_judge_before_it_searches() {
        let fake = Fake::new();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        fake.folder("code/target/debug");
        fake.folder("more");
        let closed = fake.folder("closed");
        std::os::unix::fs::symlink(&closed, fake.home.join("link")).unwrap();
        let build = "it is a build folder, or lies in one";
        fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();
        let told = [
            ("code/target", build),
            ("code/target/debug", build),
            ("closed", "permission denied"),
            // Named as it was typed, not as the disk spells what it leads to.
            ("link", "permission denied"),
        ]
        .map(|(typed, reason)| {
            let expected = format!("desilt: cannot look in `~/{typed}`: {reason}\n");
            // Beside another folder, and in one that is named as well.
            let outputs = ["more", "code"].map(|other| {
                let [other, typed] = [other, typed].map(|path| below(&fake, path));
                fake.output(&["scan", "--projects", &other, "--projects", &typed])
            });
            (outputs, expected)
        });
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();

        for (outputs, expected) in told {
            for output in outputs {
                assert_eq!(text(&output.stderr), expected);
                assert_eq!(text(&output.stdout), LOOKING);
                assert_eq!(output.status.code(), Some(2));
            }
        }
    }

    #[test]
    fn the_folders_of_the_user_do_not_go_with_projects() {
        let fake = Fake::new();
        let code = fake.folder("code");

        let named = ["--projects", code.to_str().unwrap(), "--personal"];
        let (printed, why) = refused(&fake, &[&["scan"], &named[..]].concat());

        assert_eq!(printed, "");
        assert!(why.contains("cannot be used with"), "{why}");
    }

    // Until it can clean build folders, it must not clean the caches in their place.
    #[test]
    fn clean_refuses_projects_and_does_not_turn_to_caches() {
        let fake = Fake::new();
        fake.file("Library/Caches/Homebrew/data", 1_000);
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        for more in [
            &["--dry-run"][..],
            &["--dry-run", "--only", "homebrew-cache"],
            &["--dry-run", "--only", "cargo-target"],
            &[],
        ] {
            let named = ["clean", "--projects", &below(&fake, "code")];
            let (printed, why) = refused(&fake, &[&named[..], more].concat());

            let expected = "desilt: cleaning build folders is not available yet, so nothing was \
                            done. `desilt scan --projects` shows them\n";
            assert_eq!(why, expected, "{more:?}");
            assert_eq!(printed, "");
        }
    }

    #[test]
    fn a_rule_that_was_never_tried_is_only_shown() {
        let fake = Fake::new();
        fake.real_git();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);

        let output = fake.output(&["scan", "--projects", &below(&fake, "code")]);

        let expected = format!(
            "{LOOKING}
IN YOUR PROJECTS                 at least   last changed
  [ ] target                     4 KB       \
shown only: removing it has not been tested yet

Nothing is selected for you.
"
        );
        assert_eq!(text(&output.stdout), expected);
        assert_eq!(output.status.code(), Some(0));
    }

    #[test]
    fn explains_the_rule_about_what_cargo_builds() {
        let output = Fake::new().output(&["explain", "cargo-target"]);

        let expected = "\
Cargo build folder (cargo-target)
IN YOUR PROJECTS: never selected for you

Looks for             `target`
Only beside           `Cargo.toml`
Only with             `CACHEDIR.TAG` or `.rustc_info.json` in it
Nothing in it but     `CACHEDIR.TAG`, `.rustc_info.json`, `.rustdoc_fingerprint.json`, \
`.future-incompat-report.json`, `debug/`, `release/`, `doc/`, `package/`, `tmp/`, \
`cargo-timings/`, `.DS_Store`, or a folder with `.cargo-lock` or `CACHEDIR.TAG` in it
Comes back            Cargo builds it again
Cost                  The next build takes much longer. Programs you built are in it too, \
such as target/release/<name>
Skipped while         cargo or rustc or rust-analyzer is working in the project

Made again by         `cargo build`
Tested                not tested yet, so it is only shown
Source                https://doc.rust-lang.org/cargo/commands/cargo-clean.html
";
        assert_eq!(text(&output.stdout), expected);
    }

    /// A rule with everything that a rule for build folders can say.
    const FULL_RULE: &str = r#"
id = "node-modules"

[folder]
names = ["node_modules", "modules"]
beside = [["package.json", "conf/"], [".config/app-*"]]

[safety]
running = ["node"]

[text]
name = "Installed packages"
made_by = "npm"
recreated_by = "They are installed again"
cost = "A download"

[[again]]
command = "npm ci"
file = "package-lock.json"
source = "https://example.com/npm"
verified = "npm 11, macOS 27, 2026-12-27"

[[again]]
command = "yarn install --immutable"
file = "yarn.lock"
mark = ".yarn-state.yml"
source = "https://example.com/yarn"
verified = "pending"
"#;

    #[test]
    fn explains_each_way_to_make_a_folder_again_with_its_own_test_and_source() {
        let rule = rule::parse_project("node-modules", FULL_RULE).unwrap();
        let app = Fake::new().app(Vec::new(), vec![rule]);

        let expected = "\
Installed packages (node-modules)
IN YOUR PROJECTS: never selected for you

Looks for             `node_modules` or `modules`
Only beside           `package.json` or `conf/`
Only beside           `.config/app-*`
Comes back            They are installed again
Cost                  A download
Skipped while         node is working in the project

Made again by         `npm ci`, with `package-lock.json` beside it
Tested                npm 11, macOS 27, 2026-12-27
Source                https://example.com/npm

Made again by         `yarn install --immutable`, with `yarn.lock` beside it and \
`.yarn-state.yml` in it
Tested                not tested yet, so it is only shown
Source                https://example.com/yarn
";
        assert_eq!(printed(&app, &["explain", "node-modules"]), expected);
    }

    #[test]
    fn an_unknown_id_gets_the_ids_of_both_kinds_of_rules() {
        let (printed, why) = refused(&Fake::new(), &["explain", "nothing"]);

        assert_eq!(printed, "");
        assert!(why.contains("no rule is called `nothing`"), "{why}");
        for id in ["edge-cache", "cargo-target"] {
            assert!(why.contains(id), "{why}");
        }
    }
}
