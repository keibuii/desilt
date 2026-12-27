//! `scan --projects`, `clean --projects` and `explain` for build folders, on a made-up home and
//! with the Git of this Mac. Nothing of the user's is read or written, and every run that may
//! remove something deletes it for good: moved folders would end up in the user's Trash.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;
#[cfg(test)]
#[path = "common/person.rs"]
mod person;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs::{self, File, Permissions};
    use std::io::{self, Write};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use clap::Parser;
    use desilt::args::Args;
    use desilt::prompt::{Entry, Terminal};
    use desilt::{App, AppError, Console, render};
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, ProjectRule};
    use serde_json::{Value, json};

    use crate::common::{Fake, printed, snapshot, text, trash_rule};
    use crate::person::{Ran, Screen, Script};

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
    struct Noted(Events);

    impl Write for Noted {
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
            out: &mut Noted(events.clone()),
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
        for typed in ["~/code", "~"] {
            let (printed, why) = refused(&fake, &["scan", &format!("--projects={typed}")]);

            let expected = format!(
                "desilt: cannot look in `{typed}`: the shell did not replace the `~`. Write it \
                 after a space and not after `=`, and without quotes\n"
            );
            assert_eq!(why, expected);
            assert_eq!(printed, "");
        }
    }

    // The home of another user, or a folder that is really called so. A space before it may well
    // have been there.
    #[test]
    fn says_of_the_home_of_someone_else_only_that_it_is_not_there() {
        for typed in ["~someone/code", "~someone", "~~", "code/~"] {
            let named = format!("--projects={typed}");
            let (printed, why) = refused(&Fake::new(), &["scan", &named]);

            let expected = format!("desilt: cannot look in `{typed}`: there is no such folder\n");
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
        symlink(&closed, fake.home.join("link")).unwrap();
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

    /// Two projects in `~/code`, each in its repository, and a cache that nobody asks about. What
    /// is built in `one` is the larger.
    fn two_targets() -> Fake {
        let fake = Fake::new();
        fake.real_git();
        fake.file("Library/Caches/alpha/data", 1_000_000);
        for (project, mb) in [("one", 3), ("two", 2)] {
            let project = format!("code/{project}");
            repository(&fake, &project, "target/\n");
            for file in ["Cargo.toml", "Cargo.lock", "src/main.rs", "notes.txt"] {
                fake.file(&format!("{project}/{file}"), 10);
            }
            fake.file(&format!("{project}/target/CACHEDIR.TAG"), 1);
            fake.file(&format!("{project}/target/debug/app"), mb * 1_000_000);
            date(&fake.home.join(&project).join("target"), days_ago(3));
        }
        fake
    }

    /// The program with the rules of these tests and one about a cache.
    fn app(fake: &Fake) -> App {
        fake.app(vec![trash_rule("alpha", "safe")], rules())
    }

    /// Runs `clean` for `~/code`.
    fn clean(fake: &Fake, more: &[&str], script: &mut Script<'_>) -> Ran {
        let code = below(fake, "code");
        script.clean(&app(fake), &[&["--projects", &code], more].concat())
    }

    /// Runs `clean` with exactly these arguments, where nobody is asked anything.
    fn run(app: &App, arguments: &[&str]) -> Ran {
        Script::default().clean(app, arguments)
    }

    /// Runs `clean` for `~/code` where nobody is asked anything.
    fn unasked(fake: &Fake, more: &[&str]) -> Ran {
        clean(fake, more, &mut Script::default())
    }

    /// Chooses these positions, and says yes after `meanwhile`.
    fn choosing<'a>(chosen: &'a [usize], mut meanwhile: impl FnMut() + 'a) -> Script<'a> {
        let script = Script {
            confirm: Some(Box::new(move || {
                meanwhile();
                Ok(Some(true))
            })),
            ..Script::default()
        };
        script.choosing(|_| Ok(Some(chosen.to_vec())))
    }

    /// Every file in home with all its bytes, and every folder. The log is left out.
    fn contents(fake: &Fake) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut entries = Vec::new();
        snapshot(&fake.home, &mut entries);
        let paths = entries.into_iter().map(|(path, ..)| path);
        let logs = fake.home.join("Library/Logs");
        paths
            .filter(|path| !path.starts_with(&logs))
            .map(|path| {
                let bytes = if path.is_file() {
                    fs::read(&path).unwrap()
                } else {
                    Vec::new()
                };
                (path, bytes)
            })
            .collect()
    }

    /// What is left of `before` without everything in these folders of home.
    fn without(
        mut before: BTreeMap<PathBuf, Vec<u8>>,
        fake: &Fake,
        folders: &[&str],
    ) -> BTreeMap<PathBuf, Vec<u8>> {
        for folder in folders {
            let folder = fake.home.join(folder);
            let count = before.len();
            before.retain(|path, _| !path.starts_with(&folder));
            assert!(before.len() < count, "{} was never there", folder.display());
        }
        before
    }

    fn times(fake: &Fake, folder: &str) -> Vec<(PathBuf, u64, i64, i64)> {
        let mut entries = Vec::new();
        snapshot(&fake.home.join(folder), &mut entries);
        entries
    }

    /// The lines of the log. Empty when there is none.
    fn log(fake: &Fake) -> Vec<Value> {
        let log = fake.home.join("Library/Logs/desilt/operations.jsonl");
        let text = fs::read_to_string(log).unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn has_logs(fake: &Fake) -> bool {
        fake.home.join("Library/Logs").exists()
    }

    #[test]
    fn removes_the_chosen_one_of_two_folders_of_one_rule_and_nothing_else() {
        for (chosen, other, position) in [("one", "two", 0), ("two", "one", 1)] {
            let fake = two_targets();
            let [chosen, other] = [chosen, other].map(|project| format!("code/{project}/target"));
            let (before, others) = (contents(&fake), times(&fake, &other));
            let mut offered = Vec::new();
            let mut script = Script::saying(Some(true)).choosing(|entries| {
                let of = |entry: &Entry| (entry.label.clone(), entry.checked);
                offered = entries.iter().map(of).collect();
                assert!(!has_logs(&fake));
                Ok(Some(vec![position]))
            });

            let ran = clean(&fake, &["--permanent"], &mut script);
            drop(script);

            ran.exits_with(0);
            let labels = [
                "one/target, at least 3 MB, last changed 3 days ago",
                "two/target, at least 2 MB, last changed 3 days ago",
            ];
            assert_eq!(offered, labels.map(|label| (label.to_owned(), false)));
            assert_eq!(contents(&fake), without(before, &fake, &[&chosen]));
            assert_eq!(times(&fake, &other), others);
            ran.never_says(&below(&fake, &other));
            let path = below(&fake, &chosen);
            let log = log(&fake);
            let told: Vec<_> = log
                .iter()
                .map(|line| [&line["event"], &line["path"]])
                .collect();
            let expected = ["started", "finished"].map(|event| [json!(event), json!(path)]);
            assert_eq!(told, expected.each_ref().map(|line| line.each_ref()));
            assert_eq!(log[0]["rule"], "cargo-target");
            assert_eq!(log[0]["operation"], "delete");
            assert_eq!(log[1]["status"], "done");
        }
    }

    #[test]
    fn shows_the_list_the_plan_and_the_report() {
        let fake = two_targets();
        let mut script = choosing(&[1], || ());

        let ran = clean(&fake, &["--permanent"], &mut script);

        let question = "Clean these now, for good where the plan says so?";
        assert_eq!(script.question, question);
        let expected = format!(
            "{LOOKING}
IN YOUR PROJECTS                 at least   last changed
  [ ] one/target                 3 MB       3 days ago
  [ ] two/target                 2 MB       3 days ago


Will delete for good
  Cargo folder: frees at least 2 MB
    {}
    Cost: The next build takes longer
    To get it back: run `cargo build` in the project

In all: frees at least 2 MB

Cleaning...

Cleaned 1 of 1 folders.
Expected to be freed by deleting and cleaning: at least 2 MB
Free space ",
            below(&fake, "code/two/target")
        );
        assert!(ran.printed.starts_with(&expected), "{}", ran.printed);
    }

    #[test]
    fn what_is_on_the_screen_before_the_choice_is_the_list_of_scan() {
        let fake = like_the_design();
        let screen = Screen::default();
        let seen = screen.clone();
        let mut at_the_choice = String::new();
        let mut script = Script {
            screen,
            ..Script::default()
        };
        script = script.choosing(|entries| {
            at_the_choice = seen.text();
            let labels: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
            let expected = [
                "engine/target, at least 6 MB, last changed 3 days ago",
                "shop/node_modules, at least 4 MB, last changed 8 months ago",
                "shop/.next, at least 2 MB, last changed 8 months ago",
            ];
            assert_eq!(labels, expected);
            Ok(None)
        });

        clean(&fake, &["--permanent"], &mut script).exits_with(0);
        drop(script);

        let scanned = scan(&fake, &["code"], &[]);
        let (list, _) = scanned.split_once("Nothing is selected for you.").unwrap();
        assert_eq!(at_the_choice, list);
    }

    #[test]
    fn a_choice_of_nothing_a_no_or_a_cancel_changes_nothing() {
        let nothing = || Script::default().choosing(|_| Ok(Some(Vec::new())));
        let escape = || Script::default().choosing(|_| Ok(None));
        let answer = |answer| Script::saying(answer).choosing(|_| Ok(Some(vec![0, 1])));
        for (mut script, asked) in [
            (nothing(), 0),
            (escape(), 0),
            (answer(Some(false)), 1),
            (answer(None), 1),
        ] {
            let fake = two_targets();
            let (before, folders) = (contents(&fake), times(&fake, "code"));

            let ran = clean(&fake, &["--permanent"], &mut script);

            ran.exits_with(0);
            assert_eq!(script.confirmed, asked);
            assert!(ran.printed.ends_with("Cancelled. Nothing was changed.\n"));
            assert_eq!(contents(&fake), before);
            assert_eq!(times(&fake, "code"), folders);
            assert!(!has_logs(&fake));
        }
    }

    #[test]
    fn an_answer_about_folders_that_cannot_be_read_is_not_a_yes() {
        let unread = || Err(io::ErrorKind::UnexpectedEof.into());
        let at_the_list = Script::saying(Some(true)).choosing(|_| unread());
        let mut at_the_question = choosing(&[0], || ());
        at_the_question.confirm = Some(Box::new(|| Err(io::ErrorKind::UnexpectedEof.into())));
        for mut script in [at_the_list, at_the_question] {
            let fake = two_targets();
            let before = contents(&fake);

            let ran = clean(&fake, &["--permanent"], &mut script);

            assert!(matches!(ran.result, Err(AppError::Prompt(_))));
            assert_eq!(contents(&fake), before);
            assert!(!has_logs(&fake));
        }
    }

    #[test]
    fn dry_run_shows_the_plan_for_all_that_can_be_chosen_and_changes_nothing() {
        let fake = like_the_design();
        let (before, entries) = (contents(&fake), times(&fake, ""));

        let ran = unasked(&fake, &["--dry-run"]);
        let one_kind = unasked(&fake, &["--dry-run", "--only", "next-build"]);

        let planned = |name: &str, path: &str, mb: u8, command: &str| {
            format!(
                "  {name} folder: would free at least {mb} MB\n    {}\n    \
                 Cost: The next build takes longer\n    \
                 To get it back: run `{command}` in the project\n",
                below(&fake, path)
            )
        };
        let next = planned("Next.js", "code/shop/.next", 2, "next build");
        let all = [
            planned("Cargo", "code/engine/target", 6, "cargo build"),
            planned("npm", "code/shop/node_modules", 4, "npm ci"),
            next.clone(),
        ];
        let expected = |plans: &str, mb| {
            format!(
                "{LOOKING}
Would move to the Trash (space is freed only once the Trash is emptied)
{plans}
In all: would free at least {mb} MB
Nothing was changed.
"
            )
        };
        assert_eq!(ran.printed, expected(&all.concat(), 12));
        assert_eq!(one_kind.printed, expected(&next, 2));
        ran.exits_with(0);
        one_kind.exits_with(0);
        assert_eq!(contents(&fake), before);
        assert_eq!(times(&fake, ""), entries);
        assert!(!fake.home.join("Library").exists());
    }

    #[test]
    fn only_offers_the_named_kind_and_does_not_choose_it() {
        let fake = like_the_design();
        let mut offered = Vec::new();
        let mut script = Script::saying(Some(false)).choosing(|entries| {
            offered = entries.iter().map(|entry| entry.checked).collect();
            Ok(Some(vec![0]))
        });

        let ran = clean(
            &fake,
            &["--only", "cargo-target", "--permanent"],
            &mut script,
        );
        drop(script);

        ran.exits_with(0);
        assert_eq!(offered, [false]);
        ran.says("  [ ] engine/target ");
        // Held, and of this kind.
        ran.says("  [ ] parser/target ");
        for other in ["shop", "old-tool", "api"] {
            ran.never_says(other);
        }
        ran.says("In all: frees at least 6 MB\n");
    }

    // Held folders of the same kind, folders of other kinds and caches all stay.
    #[test]
    fn only_with_yes_removes_all_of_that_kind_without_a_question() {
        let fake = like_the_design();
        fake.file("Library/Caches/alpha/data", 1_000_000);
        let before = contents(&fake);
        let arguments = ["--only", "node-modules,next-build", "--yes", "--permanent"];

        let ran = unasked(&fake, &arguments);

        ran.exits_with(0);
        ran.says("Cleaned 2 of 2 folders.\n");
        ran.says("Expected to be freed by deleting and cleaning: at least 6 MB\n");
        let gone = ["code/shop/node_modules", "code/shop/.next"];
        assert_eq!(contents(&fake), without(before, &fake, &gone));
        assert_eq!(log(&fake).len(), 4);
    }

    #[test]
    fn says_when_nothing_of_the_named_kind_can_be_chosen() {
        let fake = like_the_design();
        fake.folder("more");
        let before = contents(&fake);
        // Something of another kind is held in this one.
        let [code, parser, more] = ["code", "code/parser", "more"].map(|path| below(&fake, path));
        let held = "Left alone: Python folder: none that was found can be chosen.\n\
                    Nothing to clean now. `desilt scan --projects ~/code` shows what was found \
                    and why it is left alone.\n";
        let absent = "Not found there: Python folder.\n\
                      Nothing to clean now. `desilt scan --projects ~/code/parser --projects \
                      ~/more` shows what was found.\n";
        for (mode, last) in [
            (&["--dry-run"][..], "Nothing was changed.\n"),
            (&["--yes", "--permanent"], ""),
            (&["--permanent"], ""),
        ] {
            let only = [&["--only", "python-venv"], mode].concat();
            let kept = run(&app(&fake), &[&["--projects", &code], &only[..]].concat());
            let roots = ["--projects", &parser, "--projects", &more];
            let nothing = run(&app(&fake), &[&roots, &only[..]].concat());

            kept.exits_with(0);
            nothing.exits_with(0);
            assert!(
                kept.printed.ends_with(&format!("{held}{last}")),
                "{}",
                kept.printed
            );
            assert_eq!(nothing.printed, format!("{LOOKING}{absent}{last}"));
            // Only the person who could choose sees the list.
            let is_listed = kept.printed.contains("[ ] api/.venv");
            assert_eq!(is_listed, mode == ["--permanent"]);
        }
        assert_eq!(contents(&fake), before);
        assert!(!has_logs(&fake));
    }

    #[test]
    fn says_when_everything_is_held_or_nothing_is_there() {
        let fake = Fake::new();
        fake.file("held/api/.venv/pyvenv.cfg", 1);
        fake.folder("empty");
        let [held, empty] = ["held", "empty"].map(|path| below(&fake, path));
        for more in [
            &["--permanent"][..],
            &["--dry-run"],
            &["--only", "python-venv", "--yes", "--permanent"],
        ] {
            let kept = run(&app(&fake), &[&["--projects", &held], more].concat());
            let nothing = run(&app(&fake), &[&["--projects", &empty], more].concat());

            kept.exits_with(0);
            nothing.exits_with(0);
            kept.says(
                "Nothing to clean now. `desilt scan --projects ~/held` shows what was found and \
                 why it is left alone.\n",
            );
            let expected =
                format!("{LOOKING}No build folders that desilt knows were found there.\n");
            let printed = nothing.printed.replace("Nothing was changed.\n", "");
            assert_eq!(printed, expected);
        }
        assert!(!has_logs(&fake));
    }

    // "Not found there" would claim too much without it.
    #[test]
    fn says_how_many_folders_were_not_searched_also_without_a_list() {
        let fake = two_targets();
        let closed = fake.home.join("code/closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();
        let mut script = Script::default().choosing(|_| Ok(None));

        let asked = clean(&fake, &["--permanent"], &mut script);
        let dry = unasked(&fake, &["--dry-run"]);
        let absent = unasked(&fake, &["--only", "python-venv", "--yes", "--permanent"]);
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();

        for ran in [asked, dry, absent] {
            let told = ran.printed.matches("1 folder could not be looked into.\n");
            assert_eq!(told.count(), 1, "{}", ran.printed);
        }
    }

    /// Two rules about `target`. The first one's mark is in the folder, and something that its
    /// tool did not make.
    fn a_folder_of_two_rules() -> (Fake, Vec<ProjectRule>) {
        let fake = Fake::new();
        for file in ["Cargo.toml", "target/CACHEDIR.TAG", "target/samples"] {
            fake.file(&format!("code/{file}"), 1);
        }
        fake.file("code/target/debug/app", 1_000_000);
        let loose = "names = [\"target\"]\nbeside = [[\"Cargo.toml\"]]\nmarks = [\"debug/\"]";
        let other = project_rule(
            "other-target",
            loose,
            "Another",
            "command = \"other build\"",
        );
        let rules = [rules(), vec![other]].concat();
        (fake, rules)
    }

    // The rule that was named would take the folder, if it alone were asked.
    #[test]
    fn only_does_not_hide_a_folder_from_the_rule_that_holds_it() {
        let (fake, rules) = a_folder_of_two_rules();
        let before = contents(&fake);
        let code = below(&fake, "code");
        let arguments = ["--only", "other-target", "--yes", "--permanent"];
        let app = fake.app(Vec::new(), rules);

        let ran = Script::default().clean(&app, &[&["--projects", &code], &arguments[..]].concat());

        ran.exits_with(0);
        ran.says("Not found there: Another folder.\n");
        assert_eq!(contents(&fake), before);
    }

    #[expect(clippy::disallowed_methods, reason = "removes the test's own file")]
    fn lose(fake: &Fake, below_home: &str) {
        fs::remove_file(fake.home.join(below_home)).unwrap();
    }

    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn put_a_copy_in_its_place(fake: &Fake) {
        let target = fake.home.join("code/one/target");
        fs::rename(&target, fake.home.join("moved")).unwrap();
        fake.file("code/one/target/CACHEDIR.TAG", 1);
        fake.file("code/one/target/debug/app", 3_000_000);
    }

    type Change = fn(&Fake);

    /// What can happen to `code/one` while the question is open, and what is then said about it.
    fn lost_evidence() -> [(Change, &'static str); 6] {
        [
            (
                |fake| lose(fake, "code/one/target/CACHEDIR.TAG"),
                "nothing in it shows that Cargo made it",
            ),
            (
                |fake| lose(fake, "code/one/Cargo.toml"),
                "it changed since the scan",
            ),
            (
                |fake| fake.file("code/one/target/samples", 1),
                "it also holds `samples`, which Cargo did not make",
            ),
            (
                |fake| lose(fake, "code/one/.gitignore"),
                "Git does not ignore everything in it",
            ),
            (
                |fake| repository(fake, "code/one/target/debug/deep", ""),
                "it holds a Git repository",
            ),
            (put_a_copy_in_its_place, "it changed since the scan"),
        ]
    }

    #[test]
    fn a_folder_whose_evidence_changed_after_the_plan_is_left_alone() {
        for (change, why) in lost_evidence() {
            let fake = two_targets();
            let mut before = BTreeMap::new();
            let mut script = choosing(&[0], || {
                change(&fake);
                before = contents(&fake);
            });

            let ran = clean(&fake, &["--permanent"], &mut script);
            drop(script);

            ran.exits_with(3);
            let path = below(&fake, "code/one/target");
            ran.says(&format!(
                "\nNot done: Cargo folder, {path}: skipped: {why}\n"
            ));
            ran.says("Cleaned 0 of 1 folders.\n");
            ran.never_says("Expected");
            assert_eq!(contents(&fake), before, "{why}");
        }
    }

    #[test]
    fn a_lockfile_that_is_gone_after_the_plan_keeps_the_packages() {
        let fake = like_the_design();
        let mut script = choosing(&[1], || lose(&fake, "code/shop/package-lock.json"));

        let ran = clean(&fake, &["--permanent"], &mut script);
        drop(script);

        ran.exits_with(3);
        ran.says("skipped: nothing here says which packages to install again\n");
        assert!(
            fake.home
                .join("code/shop/node_modules/left-pad/index.js")
                .exists()
        );
    }

    /// Nothing runs until the flag is set. Then `cargo-target-tool` works in every project.
    struct Starting(Arc<AtomicBool>);

    impl RunningApps for Starting {
        fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_working_in(&self, names: &[String], _: &Path) -> Result<bool, PortError> {
            let is_named = names.contains(&"cargo-target-tool".to_owned());
            Ok(is_named && self.0.load(Ordering::Relaxed))
        }
    }

    #[test]
    fn a_build_that_starts_after_the_plan_keeps_the_folder() {
        let fake = two_targets();
        let before = contents(&fake);
        let started = Arc::new(AtomicBool::new(false));
        let mut app = app(&fake);
        let apps = Starting(Arc::clone(&started));
        app.platform = app.platform.with_apps(Box::new(apps));
        let mut script = choosing(&[0], || started.store(true, Ordering::Relaxed));
        let code = below(&fake, "code");

        let ran = script.clean(&app, &["--projects", &code, "--permanent"]);

        ran.exits_with(3);
        ran.says("skipped while cargo-target-tool is working in this project\n");
        assert_eq!(contents(&fake), before);
    }

    #[test]
    fn tells_which_of_two_folders_of_one_rule_was_left() {
        let fake = two_targets();
        let mut script = choosing(&[0, 1], || lose(&fake, "code/one/target/CACHEDIR.TAG"));

        let ran = clean(&fake, &["--permanent"], &mut script);
        drop(script);

        ran.exits_with(3);
        ran.says("In all: frees at least 5 MB\n");
        let [one, two] = ["one", "two"].map(|name| below(&fake, &format!("code/{name}/target")));
        ran.says(&format!("Not done: Cargo folder, {one}: skipped"));
        ran.never_says(&format!("Not done: Cargo folder, {two}"));
        ran.says("Cleaned 1 of 2 folders.\n");
        ran.says("Expected to be freed by deleting and cleaning: at least 2 MB\n");
        assert!(Path::new(&one).exists() && !Path::new(&two).exists());
    }

    #[test]
    fn tells_which_folder_could_not_be_removed() {
        let fake = two_targets();
        let closed = fake.home.join("code/two/target/debug");
        let permit = |mode| fs::set_permissions(&closed, Permissions::from_mode(mode)).unwrap();
        permit(0o555);
        let arguments = ["--only", "cargo-target", "--yes", "--permanent"];

        let ran = unasked(&fake, &arguments);
        permit(0o755);

        ran.exits_with(3);
        let two = below(&fake, "code/two/target");
        ran.says(&format!("Not done: Cargo folder, {two}: failed: "));
        ran.says("Cleaned 1 of 2 folders.\n");
        assert!(closed.join("app").exists());
        assert!(!fake.home.join("code/one/target").exists());
    }

    // The user's documents are there now, or the folder that was named is another one.
    #[test]
    fn removes_nothing_when_a_named_folder_may_not_be_searched_after_the_question() {
        let changes: [Change; 2] = [
            |fake| symlink(fake.home.join("code"), fake.home.join("Documents")).unwrap(),
            move_code_behind_a_link,
        ];
        for change in changes {
            let fake = two_targets();
            let mut before = BTreeMap::new();
            let mut script = choosing(&[0, 1], || {
                change(&fake);
                before = contents(&fake);
            });

            let ran = clean(&fake, &["--permanent"], &mut script);
            drop(script);

            let error = ran
                .result
                .expect_err("the folder may not be searched any more");
            assert!(matches!(error, AppError::Writers(_)), "{error:?}");
            let mut said = Vec::new();
            render::error(&mut said, &error).unwrap();
            let expected = format!(
                "desilt: cannot start cleaning, nothing was removed: `{}` may not be searched for \
                 build folders any more\n",
                below(&fake, "code")
            );
            assert_eq!(text(&said), expected);
            assert_eq!(contents(&fake), before);
            assert!(!has_logs(&fake));
        }
    }

    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn move_code_behind_a_link(fake: &Fake) {
        let (code, moved) = (fake.home.join("code"), fake.home.join("moved"));
        fs::rename(&code, &moved).unwrap();
        symlink(moved, code).unwrap();
    }

    #[test]
    fn an_output_that_closes_before_the_folders_are_removed_is_a_failure() {
        for last in ["Looking for build folders", "IN YOUR PROJECTS", "In all:"] {
            let fake = two_targets();
            let before = contents(&fake);
            let mut script = choosing(&[0, 1], || ());
            script.screen = Screen::closed_after(last);

            let ran = clean(&fake, &["--permanent"], &mut script);

            let error = ran.result.expect_err(last);
            assert!(matches!(error, AppError::Unshown(_)), "{last}: {error:?}");
            assert_eq!(contents(&fake), before, "{last}");
        }
    }

    #[test]
    fn refuses_what_does_not_go_together_before_anything_is_looked_for() {
        let fake = Fake::new();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        let [code, gone] = ["code", "gone"].map(|path| below(&fake, path));
        let projects = ["--projects", &code];
        // A folder that is not there would be the next thing to be told.
        let nowhere = ["--projects", &gone];
        let needs_only = "with --projects, --yes needs --only: name what to remove";
        let not_a_project = "`npm-cache` is not about projects. For projects: cargo-target";
        let unknown = "no rule is called `nothing`. Known rules: cargo-target";
        for (named, more, why) in [
            (&projects[..], &["--yes"][..], needs_only),
            (&nowhere, &["--yes"], needs_only),
            (&projects, &["--yes", "--dry-run"], needs_only),
            (&projects, &["--only", "npm-cache"], not_a_project),
            (
                &nowhere,
                &["--only", "cargo-target,npm-cache", "--yes"],
                not_a_project,
            ),
            (&projects, &["--only", "nothing", "--dry-run"], unknown),
            (
                &[],
                &["--only", "npm-cache,cargo-target", "--yes"],
                "`cargo-target` needs --projects <FOLDER>",
            ),
        ] {
            let arguments = [&["clean", "--permanent"], named, more].concat();

            let (printed, said) = refused(&fake, &arguments);

            assert_eq!(said, format!("desilt: {why}\n"), "{arguments:?}");
            assert_eq!(printed, "");
        }
    }

    #[test]
    fn an_unknown_id_without_projects_gets_the_ids_of_caches() {
        let (_, said) = refused(&Fake::new(), &["clean", "--dry-run", "--only", "nothing"]);

        assert!(said.contains("Known rules: "), "{said}");
        assert!(said.contains("npm-cache"), "{said}");
        assert!(!said.contains("cargo-target"), "{said}");
    }

    #[test]
    fn without_a_terminal_it_says_what_to_pass_for_projects() {
        let fake = Fake::new();
        fake.folder("code");
        let code = below(&fake, "code");
        for more in [&[][..], &["--only", "cargo-target"]] {
            let arguments = [&["clean", "--permanent", "--projects", &code], more].concat();
            let mut command = fake.binary(&arguments);

            let output = command.stdin(Stdio::null()).output().unwrap();

            assert_eq!(output.status.code(), Some(2));
            assert_eq!(text(&output.stdout), "");
            let expected = "desilt: there is no terminal to ask in; pass --only <ID> --yes to \
                            clean without being asked, or --dry-run to only see what would be done\n";
            assert_eq!(text(&output.stderr), expected);
        }
    }

    #[test]
    fn clean_refuses_the_folders_that_scan_refuses() {
        let fake = Fake::new();
        fake.folder("Documents/code");
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        for typed in ["Documents/code", "gone", "code/target"] {
            let typed = below(&fake, typed);

            let (_, cleaned) = refused(&fake, &["clean", "--dry-run", "--projects", &typed]);
            let (_, scanned) = refused(&fake, &["scan", "--projects", &typed]);

            assert!(
                cleaned.starts_with("desilt: cannot look in `~/"),
                "{cleaned}"
            );
            assert_eq!(cleaned, scanned);
        }
    }

    #[test]
    fn a_folder_of_a_rule_that_was_never_tried_cannot_be_cleaned() {
        let fake = Fake::new();
        fake.real_git();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        let before = contents(&fake);
        let code = below(&fake, "code");
        let mut arguments = vec!["clean", "--projects", &code, "--permanent"];
        arguments.extend(["--only", "cargo-target", "--yes"]);

        let output = fake.output(&arguments);

        let expected = format!(
            "{LOOKING}Left alone: Cargo build folder: none that was found can be chosen.\n\
             Nothing to clean now. `desilt scan --projects ~/code` shows what was found and why \
             it is left alone.\n"
        );
        assert_eq!(text(&output.stdout), expected);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(contents(&fake), before);
    }

    #[test]
    fn help_of_clean_is_about_caches_and_build_folders() {
        let output = Fake::new().output(&["clean", "--help"]);

        let help = text(&output.stdout);
        for part in [
            "Remove caches, or build folders in your projects, after showing the plan",
            "goes to the Trash",
            "With --projects, --only is needed",
            "None is chosen for you",
        ] {
            assert!(help.contains(part), "{part}:\n{help}");
        }
    }

    #[test]
    fn the_short_help_says_what_does_not_go_to_the_trash() {
        for arguments in [&["-h"][..], &["clean", "-h"], &["clean", "--help"]] {
            let output = Fake::new().output(arguments);

            let help = text(&output.stdout);
            let said = "after showing the plan. What a tool cleans is gone for good\n";
            assert!(help.contains(said), "{arguments:?}:\n{help}");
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
