//! `scan <FOLDER>` and `explain` for build folders, on a made-up home and with the Git of this
//! Mac. Nothing of the user's is read or written.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;
#[cfg(test)]
#[path = "common/projects.rs"]
mod projects;

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::io::{self, Write};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    use clap::Parser;
    use desilt::Console;
    use desilt::args::Args;
    use desilt::prompt::Terminal;
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Verified};
    use serde_json::{Value, json};

    use crate::common::{Fake, printed, snapshot, text};
    use crate::projects::{
        below, like_the_design, looking, refused, repository, rules, scan, untried,
    };

    fn seconds(time: SystemTime) -> u64 {
        time.duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    fn json_of(fake: &Fake, roots: &[&str]) -> Value {
        serde_json::from_str(&scan(fake, roots, &["--json"])).unwrap()
    }

    #[test]
    fn lists_the_build_folders_like_the_design() {
        let printed = scan(&like_the_design(), &["code"], &[]);

        let expected = "\
Looking for build folders in ~/code, which can take a while...

IN YOUR PROJECTS                 at least   last changed
  [ ] engine/target              6 MB       3 days ago
  [ ] parser/target              5 MB       skipped: it also holds `samples`, which desilt does not know as something Cargo makes
  [ ] shop/node_modules          4 MB       8 months ago
  [ ] old-tool/node_modules      3 MB       skipped: Git does not ignore everything in it
  [ ] shop/.next                 2 MB       8 months ago
  [ ] api/.venv                  1 MB       skipped: nothing here says which packages to install again

Nothing is selected for you.     Next: desilt clean ~/code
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
                "parts": null,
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

    /// What is said about the packages of `code/mono/apps/shop`, which npm installed, when
    /// `lockfile` is at the top of `code/mono`: the command, and why the folder is held.
    fn said_below(lockfile: &str, is_in_git: bool) -> (Value, Value) {
        let mut rule = rule::embedded_projects();
        rule.retain(|rule| rule.id.0 == "node-modules");
        for way in &mut rule[0].again {
            way.evidence.verified = Verified::On("made up for this test".to_owned());
        }
        let fake = Fake::new();
        fake.real_git();
        if is_in_git {
            repository(&fake, "code/mono", "node_modules/\n");
        }
        fake.file(&format!("code/mono/{lockfile}"), 1);
        for file in [
            "package.json",
            "package-lock.json",
            "node_modules/.package-lock.json",
        ] {
            fake.file(&format!("code/mono/apps/shop/{file}"), 1);
        }
        let package = "code/mono/apps/shop/node_modules/left-pad/index.js";
        fake.file(package, 1_000_000);
        let code = below(&fake, "code");
        let arguments = ["scan", &code, "--json"];
        let printed = printed(&fake.app(Vec::new(), rule), &arguments);
        let document = serde_json::from_str(&printed).unwrap();
        let told = told(&document, "/apps/shop/node_modules");
        (told["make_again"].clone(), told["hold"]["reason"].clone())
    }

    #[test]
    fn holds_packages_that_the_workspace_around_them_may_have_installed_anew() {
        let held = (Value::Null, json!("records_of_several_tools"));
        assert_eq!(said_below("pnpm-lock.yaml", true), held);
        let offered = (json!("npm ci"), Value::Null);
        assert_eq!(said_below("package-lock.json", true), offered);
        assert_eq!(said_below("pnpm-lock.yaml", false), offered);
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
Next: desilt clean ~/code/shop ~/code/engine
";
        let looking = looking(&["code/shop", "code/engine"]);
        assert_eq!(printed, format!("{looking}{expected}"));
    }

    // How a folder had to be named at first.
    #[test]
    fn a_folder_after_projects_is_searched_like_one_that_is_named_alone() {
        let fake = like_the_design();
        let [shop, engine] = ["code/shop", "code/engine"].map(|path| below(&fake, path));
        let app = fake.app(Vec::new(), rules());

        let expected = scan(&fake, &["code/shop", "code/engine"], &[]);

        for named in [
            &["scan", "--projects", &shop, "--projects", &engine][..],
            &["scan", &shop, "--projects", &engine],
        ] {
            assert_eq!(printed(&app, named), expected, "{named:?}");
        }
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
            expected.push(below(&fake, name));
        }

        let printed = scan(&fake, &names, &[]);

        for shell in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
            assert_eq!(pasted(&fake, shell, &printed), expected, "{shell}");
        }
        assert!(printed.contains(" ~/plain-1.0_x "), "{printed}");
        assert!(printed.contains(" ~/'my code' "), "{printed}");
    }

    #[test]
    fn says_when_nothing_was_found_or_could_be_looked_into() {
        let fake = Fake::new();
        fake.folder("code/empty");
        let nothing = looking(&["code"]) + "No build folders that desilt knows were found there.\n";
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
        let args = Args::parse_from(["desilt", "scan", &below(&fake, "code")]);

        let _ = desilt::run(args, &app, &mut console).unwrap();

        let mut events = events.lock().unwrap().clone();
        events.dedup();
        let expected = ["written", "shown", "asked", "written", "shown"];
        assert_eq!(events, expected);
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
            let named = ["scan", &code, &typed];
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
        for (typed, named) in [
            ("~/code", "~/code"),
            ("~/code", "--projects=~/code"),
            ("~", "--projects=~"),
        ] {
            let (printed, why) = refused(&fake, &["scan", named]);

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
            ("code/target", "code/target", build),
            ("code/target/debug", "code/target/debug", build),
            ("closed", "closed", "permission denied"),
            // Refused as it was typed, not as the disk spells what it leads to.
            ("link", "closed", "permission denied"),
        ]
        .map(|(typed, real, reason)| {
            let expected = format!("desilt: cannot look in `~/{typed}`: {reason}\n");
            // Beside another folder, and in one that is named as well.
            let outputs = ["more", "code"].map(|other| {
                let printed = looking(&[other, real]);
                let [other, typed] = [other, typed].map(|path| below(&fake, path));
                (printed, fake.output(&["scan", &other, &typed]))
            });
            (outputs, expected)
        });
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();

        for (outputs, expected) in told {
            for (printed, output) in outputs {
                assert_eq!(text(&output.stderr), expected);
                assert_eq!(text(&output.stdout), printed);
                assert_eq!(output.status.code(), Some(2));
            }
        }
    }

    #[test]
    fn help_names_a_folder_and_not_the_option_that_was_needed_before() {
        for command in ["scan", "clean"] {
            let output = Fake::new().output(&[command, "--help"]);

            let help = text(&output.stdout);
            assert!(help.contains("[FOLDER]..."), "{help}");
            assert!(!help.contains("--projects"), "{help}");
        }
    }

    #[test]
    fn the_folders_of_the_user_do_not_go_with_projects() {
        let fake = Fake::new();
        let code = fake.folder("code");

        let code = code.to_str().unwrap();
        for named in [&[code][..], &["--projects", code]] {
            let arguments = [&["scan", "--personal"], named].concat();
            let (printed, why) = refused(&fake, &arguments);

            assert_eq!(printed, "");
            assert!(why.contains("cannot be used with"), "{why}");
        }
    }

    #[test]
    fn a_rule_that_was_never_tried_is_only_shown() {
        let fake = Fake::new();
        fake.real_git();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        let app = fake.app(Vec::new(), rules().into_iter().map(untried).collect());

        let printed = printed(&app, &["scan", &below(&fake, "code")]);

        let expected = format!(
            "{}
IN YOUR PROJECTS                 at least   last changed
  [ ] target                     4 KB       \
shown only: removing it has not been tested yet

Nothing is selected for you.
",
            looking(&["code"])
        );
        assert_eq!(printed, expected);
    }

    // The words of the shipped rule. Whether it was tried is not what is looked at here.
    #[test]
    fn explains_the_rule_about_what_cargo_builds() {
        let shipped = rule::embedded_projects().into_iter();
        let app = Fake::new().app(Vec::new(), shipped.map(untried).collect());

        let printed = printed(&app, &["explain", "cargo-target"]);

        let expected = "\
Cargo build folder (cargo-target)
IN YOUR PROJECTS: never selected for you

Looks for             `target`
Only beside           `Cargo.toml`
Only with             `CACHEDIR.TAG` or `.rustc_info.json` in it
Nothing in it but     `CACHEDIR.TAG`, `.rustc_info.json`, `.rustdoc_fingerprint.json`, \
`.future-incompat-report.json`, `debug/`, `release/`, `doc/`, `package/`, `tmp/`, \
`cargo-timings/`, `flycheck0/`, `flycheck1/`, `.DS_Store`, or a folder with `.cargo-lock` or \
`CACHEDIR.TAG` in it
Comes back            Cargo builds it again
Cost                  The next build takes much longer. Programs you built are in it too, \
such as target/release/<name>
Skipped while         cargo or rustc or rust-analyzer is working in the project

Goes in part          when something else is in it: only each folder with `.cargo-lock` in it
Tested                not tested yet, so it is only shown
Source                https://doc.rust-lang.org/cargo/commands/cargo-clean.html

Made again by         `cargo build`
Tested                not tested yet, so it is only shown
Source                https://doc.rust-lang.org/cargo/commands/cargo-clean.html
";
        assert_eq!(printed, expected);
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
folder = "node_modules"
source = "https://example.com/npm"
verified = "npm 11, macOS 27, 2026-12-27"

[[again]]
command = "yarn install --immutable"
file = "yarn.lock"
mark = ".yarn-state.yml"
folder = "node_modules"
source = "https://example.com/yarn"
verified = "pending"

[[again]]
command = "npm install"
file = "package.json"
mark = ".deps/"
folder = "modules"
source = "https://example.com/modules"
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
Only beside           `app-*` in a folder called `.config`
Comes back            They are installed again
Cost                  A download
Skipped while         node is working in the project

Made again by         `npm ci`, only for `node_modules`, with `package-lock.json` beside it
Tested                npm 11, macOS 27, 2026-12-27
Source                https://example.com/npm

Made again by         `yarn install --immutable`, only for `node_modules`, with `yarn.lock` \
beside it and `.yarn-state.yml` in it
Tested                not tested yet, so it is only shown
Source                https://example.com/yarn

Made again by         `npm install`, only for `modules`, with `package.json` \
beside it and `.deps/` in it
Tested                not tested yet, so it is only shown
Source                https://example.com/modules
";
        assert_eq!(printed(&app, &["explain", "node-modules"]), expected);
    }

    // The `project` here is the folder around `target`, not one in the project.
    #[test]
    fn explains_which_folder_around_a_build_folder_a_sign_speaks_of() {
        let app = Fake::new().app(Vec::new(), rule::embedded_projects());

        let printed = printed(&app, &["explain", "sbt-target"]);

        let line = "Only beside           `build.sbt` or `build.properties` in a folder called \
                    `project`\n";
        assert!(printed.contains(line), "{printed}");
    }

    #[test]
    fn explains_what_may_be_in_a_folder_that_people_use_as_well() {
        let app = Fake::new().app(Vec::new(), rule::embedded_projects());

        let printed = printed(&app, &["explain", "python-venv"]);

        let end = "`.project`, `man/` in a folder called `share`, `.DS_Store`\n";
        let mut lines = printed.split_inclusive('\n');
        let line = lines.find(|line| line.starts_with("Nothing in it but"));
        assert!(line.unwrap().ends_with(end), "{printed}");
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
