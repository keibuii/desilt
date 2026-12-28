//! `clean <FOLDER>`, on a made-up home and with the Git of this Mac. Nothing of the user's is
//! read or written, and every run that may remove something deletes it for good: moved folders
//! would end up in the user's Trash.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;
#[cfg(test)]
#[path = "common/person.rs"]
mod person;
#[cfg(test)]
#[path = "common/projects.rs"]
mod projects;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs::{self, Permissions};
    use std::io;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use desilt::prompt::Entry;
    use desilt::{App, AppError, render};
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Evidence, PartSigns, ProjectRule, Sign, SignKind, Verified};
    use serde_json::{Value, json};

    use crate::common::{Fake, snapshot, text, trash_rule};
    use crate::person::{Ran, Screen, Script};
    use crate::projects::{
        below, date, days_ago, like_the_design, looking, project_rule, refused, repository, rules,
        scan, untried,
    };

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
        script.clean(&app(fake), &[&[code.as_str()], more].concat())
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
            "{}
IN YOUR PROJECTS                 at least   last changed
  [ ] one/target                 3 MB       3 days ago
  [ ] two/target                 2 MB       3 days ago


Will delete for good
  Cargo folder: frees at least 2 MB
    Cost: The next build takes longer
    {}
      at least 2 MB; to get it back, run `cargo build` in the project

In all: frees at least 2 MB

Cleaning...

Cleaned 1 of 1 folders.
Expected to be freed by deleting and cleaning: at least 2 MB
Free space ",
            looking(&["code"]),
            below(&fake, "code/two/target")
        );
        assert!(ran.printed.starts_with(&expected), "{}", ran.printed);
    }

    /// Six folders of two rules, the sizes of both mixed. Four are in no repository, and pnpm
    /// installed one of those with packages.
    fn six_folders() -> (Fake, Vec<ProjectRule>) {
        let fake = Fake::new();
        fake.real_git();
        for (project, folder) in [("shop", "node_modules"), ("engine", "target")] {
            repository(&fake, &format!("code/{project}"), &format!("{folder}/\n"));
        }
        for (project, lockfile, mb) in [
            ("shop", "package-lock.json", 6),
            ("blog", "pnpm-lock.yaml", 4),
            ("docs", "package-lock.json", 3),
            ("toy", "package-lock.json", 1),
        ] {
            let project = format!("code/{project}");
            fake.file(&format!("{project}/package.json"), 1);
            fake.file(&format!("{project}/{lockfile}"), 1);
            fake.file(&format!("{project}/node_modules/a"), mb * 1_000_000);
        }
        for (project, mb) in [("engine", 5), ("parser", 2)] {
            let project = format!("code/{project}");
            fake.file(&format!("{project}/Cargo.toml"), 1);
            fake.file(&format!("{project}/target/CACHEDIR.TAG"), 1);
            fake.file(&format!("{project}/target/debug/app"), mb * 1_000_000);
        }
        let mut rules = rules();
        let packages = rules.iter_mut().find(|rule| rule.id.0 == "node-modules");
        let ways = &mut packages.unwrap().again;
        let mut pnpm = ways[0].clone();
        pnpm.command = "pnpm install".to_owned();
        pnpm.file = Some("pnpm-lock.yaml".to_owned());
        ways.push(pnpm);
        (fake, rules)
    }

    // It is the last screen before a removal, so the paths may not drown in what is said of all.
    #[test]
    fn says_what_holds_for_all_folders_of_a_rule_only_once() {
        let (fake, rules) = six_folders();
        let code = below(&fake, "code");

        let ran = run(&fake.app(Vec::new(), rules), &[&code, "--dry-run"]);

        ran.exits_with(0);
        let expected = format!(
            "
  npm folder, 4 folders: would free at least 14 MB
    Cost of each folder: The next build takes longer
    {code}/shop/node_modules
      at least 6 MB; to get it back, run `npm ci` in the project
    {code}/blog/node_modules
      at least 4 MB; not in Git; to get it back, run `pnpm install` in the project
    {code}/docs/node_modules
      at least 3 MB; not in Git; to get it back, run `npm ci` in the project
    {code}/toy/node_modules
      at least 1 MB; not in Git; to get it back, run `npm ci` in the project
  Cargo folder, 2 folders: would free at least 7 MB
    Cost of each folder: The next build takes longer
    {code}/engine/target
      at least 5 MB; to get it back, run `cargo build` in the project
    {code}/parser/target
      at least 2 MB; not in Git; to get it back, run `cargo build` in the project

In all: would free at least 21 MB
"
        );
        ran.says(&expected);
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

    /// What is held in the projects of the design.
    const LEFT_ALONE: &str = "
LEFT ALONE                       at least   why
  [ ] parser/target              5 MB       skipped: it also holds `samples`, which desilt does not know as something Cargo makes
  [ ] old-tool/node_modules      3 MB       skipped: Git does not ignore everything in it
  [ ] api/.venv                  1 MB       skipped: nothing here says which packages to install again

";

    #[test]
    fn dry_run_shows_the_plan_for_all_that_can_be_chosen_and_changes_nothing() {
        let fake = like_the_design();
        let (before, entries) = (contents(&fake), times(&fake, ""));

        let ran = unasked(&fake, &["--dry-run"]);
        let one_kind = unasked(&fake, &["--dry-run", "--only", "next-build"]);

        let planned = |name: &str, path: &str, mb: u8, command: &str| {
            format!(
                "  {name} folder: would free at least {mb} MB\n    \
                 Cost: The next build takes longer\n    {}\n      \
                 at least {mb} MB; to get it back, run `{command}` in the project\n",
                below(&fake, path)
            )
        };
        let next = planned("Next.js", "code/shop/.next", 2, "next build");
        let all = [
            planned("Cargo", "code/engine/target", 6, "cargo build"),
            planned("npm", "code/shop/node_modules", 4, "npm ci"),
            next.clone(),
        ];
        let expected = |left_alone: &str, plans: &str, mb| {
            format!(
                "{}{left_alone}
Would move to the Trash (space is freed only once the Trash is emptied)
{plans}
In all: would free at least {mb} MB
Nothing was changed.
",
                looking(&["code"])
            )
        };
        assert_eq!(ran.printed, expected(LEFT_ALONE, &all.concat(), 12));
        // Of the other kinds, which were not asked for, nothing is said.
        assert_eq!(one_kind.printed, expected("", &next, 2));
        ran.exits_with(0);
        one_kind.exits_with(0);
        assert_eq!(contents(&fake), before);
        assert_eq!(times(&fake, ""), entries);
        assert!(!fake.home.join("Library").exists());
    }

    /// [`rules`], where the folders in a `target` that hold a `.cargo-lock` can go alone.
    fn rules_with_parts(verified: Verified) -> Vec<ProjectRule> {
        let mut rules = rules();
        let lock = Sign {
            within: None,
            pattern: ".cargo-lock".to_owned(),
            kind: SignKind::File,
        };
        rules[0].parts = Some(PartSigns {
            with: vec![lock],
            evidence: Evidence {
                source: "https://example.com/parts".to_owned(),
                verified,
            },
        });
        rules
    }

    /// The projects of the design, where `parser` was built twice with Cargo.
    fn with_two_parts() -> Fake {
        let fake = like_the_design();
        fake.file("code/parser/target/debug/.cargo-lock", 0);
        fake.file("code/parser/target/release/.cargo-lock", 0);
        fake.file("code/parser/target/release/parser", 1_000_000);
        // The log makes it otherwise.
        fake.folder("Library");
        fake
    }

    fn tried() -> Verified {
        Verified::On("Tool 1.0, macOS 27, 2026-12-27".to_owned())
    }

    /// Runs `clean` for `~/code/parser`, where parts of `target` can go.
    fn clean_parser(fake: &Fake, verified: Verified, more: &[&str]) -> Ran {
        let app = fake.app(Vec::new(), rules_with_parts(verified));
        run(
            &app,
            &[&[below(fake, "code/parser").as_str()], more].concat(),
        )
    }

    #[test]
    fn the_plan_names_the_parts_and_says_that_the_rest_stays() {
        let fake = with_two_parts();
        let before = contents(&fake);

        let ran = clean_parser(&fake, tried(), &["--dry-run"]);

        let expected = format!(
            "  Cargo folder: would free at least 6 MB\n    \
             Cost: The next build takes longer\n    \
             {}, only `debug` and `release`\n      \
             at least 6 MB; everything else in it stays; to get it back, run `cargo build` in \
             the project\n",
            below(&fake, "code/parser/target")
        );
        ran.says(&expected);
        ran.never_says("LEFT ALONE");
        ran.exits_with(0);
        assert_eq!(contents(&fake), before);
    }

    #[test]
    fn removes_the_parts_and_leaves_what_is_foreign() {
        let fake = with_two_parts();
        let before = contents(&fake);
        let target = "code/parser/target";
        let parts = ["debug", "release"].map(|part| format!("{target}/{part}"));

        let yes = ["--only", "cargo-target", "--yes", "--permanent"];
        let ran = clean_parser(&fake, tried(), &yes);

        ran.exits_with(0);
        ran.says("Cleaned 2 of 2 folders.\n");
        let expected = without(before, &fake, &parts.each_ref().map(String::as_str));
        assert!(contents(&fake) == expected, "something else changed");
        for kept in ["samples/one.txt", "CACHEDIR.TAG"] {
            assert!(fake.home.join(target).join(kept).exists());
        }
    }

    #[test]
    fn parts_that_nobody_has_tried_to_remove_stay_and_are_shown() {
        let fake = with_two_parts();
        let before = contents(&fake);

        let yes = ["--only", "cargo-target", "--yes", "--permanent"];
        let ran = clean_parser(&fake, Verified::Pending, &yes);

        ran.says("shown only: removing a part of it has not been tested yet; only `debug` and");
        ran.says("Nothing to clean now.\n");
        assert_eq!(contents(&fake), before);
    }

    // Whoever chooses has to know that not all of the folder goes.
    #[test]
    fn the_list_to_choose_from_names_the_parts() {
        let fake = with_two_parts();
        let app = fake.app(Vec::new(), rules_with_parts(tried()));
        let mut labels = Vec::new();
        let mut script = Script::saying(Some(false)).choosing(|entries| {
            labels = entries.iter().map(|entry| entry.label.clone()).collect();
            Ok(None)
        });

        script.clean(&app, &[&below(&fake, "code/parser"), "--permanent"]);
        drop(script);

        let expected = "target, only `debug` and `release`, at least 6 MB, last changed today";
        assert_eq!(labels, [expected]);
    }

    // The one at the top can be chosen, so it is in the plan and not in this list.
    #[test]
    fn says_in_one_line_that_the_packages_of_a_workspace_are_left_alone() {
        let fake = Fake::new();
        fake.file("code/mono/package.json", 1);
        fake.file("code/mono/package-lock.json", 1);
        fake.file("code/mono/node_modules/left-pad/index.js", 1_000_000);
        for package in ["one", "two"] {
            let package = format!("code/mono/packages/{package}");
            fake.file(&format!("{package}/package.json"), 1);
            fake.file(&format!("{package}/node_modules/dep/index.js"), 1_000_000);
        }

        let ran = unasked(&fake, &["--dry-run"]);

        ran.says(
            "
LEFT ALONE                       at least   why
  [ ] 2 more node_modules        2 MB       skipped: nothing beside them says which packages to install again

",
        );
        ran.says("npm folder: would free at least 1 MB\n");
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
        let held = "  [ ] api/.venv                  1 MB       skipped: nothing here says which \
                    packages to install again\n\n\
                    Left alone: Python folder: none that was found can be chosen.\n\
                    Nothing to clean now.\n";
        let absent = "Not found there: Python folder.\n\
                      Nothing to clean now. `desilt scan ~/code/parser ~/more` shows what was found.\n";
        for (mode, last) in [
            (&["--dry-run"][..], "Nothing was changed.\n"),
            (&["--yes", "--permanent"], ""),
            (&["--permanent"], ""),
        ] {
            let only = [&["--only", "python-venv"], mode].concat();
            let kept = run(&app(&fake), &[&[code.as_str()], &only[..]].concat());
            let roots = [parser.as_str(), &more];
            let nothing = run(&app(&fake), &[&roots, &only[..]].concat());

            kept.exits_with(0);
            nothing.exits_with(0);
            assert!(
                kept.printed.ends_with(&format!("{held}{last}")),
                "{}",
                kept.printed
            );
            let looking = looking(&["code/parser", "more"]);
            assert_eq!(nothing.printed, format!("{looking}{absent}{last}"));
            assert!(!kept.printed.contains("parser"), "{}", kept.printed);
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
            let kept = run(&app(&fake), &[&[held.as_str()], more].concat());
            let nothing = run(&app(&fake), &[&[empty.as_str()], more].concat());

            kept.exits_with(0);
            nothing.exits_with(0);
            kept.says(
                "  [ ] api/.venv                  4 KB       skipped: nothing here says which \
                 packages to install again\n",
            );
            kept.says("\nNothing to clean now.\n");
            let expected =
                looking(&["empty"]) + "No build folders that desilt knows were found there.\n";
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

        let ran = Script::default().clean(&app, &[&[code.as_str()], &arguments[..]].concat());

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
    fn lost_evidence() -> [(Change, &'static str); 7] {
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
                "it also holds `samples`, which desilt does not know as something Cargo makes",
            ),
            (
                |fake| lose(fake, "code/one/.gitignore"),
                "Git does not ignore everything in it",
            ),
            (
                |fake| repository(fake, "code/one/target/debug/deep", ""),
                "it holds a repository or a checkout",
            ),
            (
                |fake| drop(fake.folder("code/one/target/debug/deep/.svn")),
                "it holds a repository or a checkout",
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

    // The environment itself stays as it was. Only what is beside it has changed.
    #[test]
    fn an_environment_that_another_command_makes_again_after_the_plan_is_left_alone() {
        let fake = Fake::new();
        fake.file("code/api/requirements.txt", 1);
        fake.file("code/api/.venv/pyvenv.cfg", 1);
        let venv = "names = [\".venv\"]\nmarks = [\"pyvenv.cfg\"]";
        let pip = "command = \"pip install\"\nfile = \"requirements.txt\"";
        let mut rule = project_rule("python-venv", venv, "Python", pip);
        let mut uv = rule.again[0].clone();
        uv.command = "uv sync".to_owned();
        uv.file = Some("uv.lock".to_owned());
        rule.again.push(uv);
        let mut script = choosing(&[0], || {
            lose(&fake, "code/api/requirements.txt");
            fake.file("code/api/uv.lock", 1);
        });
        let arguments = [&below(&fake, "code"), "--permanent"];

        let ran = script.clean(&fake.app(Vec::new(), vec![rule]), &arguments);
        drop(script);

        ran.exits_with(3);
        ran.says("; to get it back, run `pip install` in the project\n");
        ran.says(": skipped: the command to get it back has changed since the scan\n");
        assert!(fake.home.join("code/api/.venv/pyvenv.cfg").exists());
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

        let ran = script.clean(&app, &[&code, "--permanent"]);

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
    fn spell_code_otherwise(fake: &Fake) {
        fs::rename(fake.home.join("code"), fake.home.join("Code")).unwrap();
    }

    // Both policies hold the folder, so it is the reason that tells which one was asked. By the
    // one of the search, `Code` is outside of the `code` that the user named.
    #[test]
    fn a_folder_is_held_against_the_policy_from_after_the_question() {
        let fake = Fake::new();
        for file in ["Cargo.toml", "target/CACHEDIR.TAG", "target/debug/app"] {
            fake.file(&format!("code/{file}"), 1);
        }
        let mut script = choosing(&[0], || spell_code_otherwise(&fake));

        let ran = clean(&fake, &["--permanent"], &mut script);
        drop(script);

        ran.exits_with(3);
        ran.says(": skipped: it changed since the scan\n");
        assert!(fake.home.join("Code/target/debug/app").exists());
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

    // How a folder had to be named at first. Taken for nothing, it would clean the caches.
    #[test]
    fn a_folder_after_projects_is_cleaned_like_one_that_is_named_alone() {
        let fake = two_targets();
        let code = below(&fake, "code");
        let expected = run(&app(&fake), &[&code, "--dry-run"]);

        let ran = run(&app(&fake), &["--projects", &code, "--dry-run"]);

        assert_eq!(ran.printed, expected.printed);
        ran.says("one/target");
        ran.never_says("alpha");
    }

    #[test]
    fn refuses_what_does_not_go_together_before_anything_is_looked_for() {
        let fake = Fake::new();
        fake.file("code/Cargo.toml", 1);
        fake.file("code/target/CACHEDIR.TAG", 1);
        let [code, gone] = ["code", "gone"].map(|path| below(&fake, path));
        let projects = [code.as_str()];
        let flagged = ["--projects", &code];
        // A folder that is not there would be the next thing to be told.
        let nowhere = [gone.as_str()];
        let needs_only = "with a folder, --yes needs --only: name what to remove";
        let ids: Vec<String> = rule::embedded_projects()
            .into_iter()
            .map(|rule| rule.id.0)
            .collect();
        let ids = ids.join(", ");
        let not_a_project = format!("`npm-cache` is not about projects. For projects: {ids}");
        let unknown = format!("no rule is called `nothing`. Known rules: {ids}");
        for (named, more, why) in [
            (&projects[..], &["--yes"][..], needs_only),
            (&nowhere, &["--yes"], needs_only),
            (&flagged, &["--yes"], needs_only),
            (&projects, &["--yes", "--dry-run"], needs_only),
            (&projects, &["--only", "npm-cache"], &not_a_project),
            (
                &nowhere,
                &["--only", "cargo-target,npm-cache", "--yes"],
                &not_a_project,
            ),
            (&projects, &["--only", "nothing", "--dry-run"], &unknown),
            (
                &[],
                &["--only", "npm-cache,cargo-target", "--yes"],
                "`cargo-target` is about projects: name the folder to look in",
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
            let arguments = [&["clean", "--permanent", &code], more].concat();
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

            let (_, cleaned) = refused(&fake, &["clean", "--dry-run", &typed]);
            let (_, scanned) = refused(&fake, &["scan", &typed]);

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
        let app = fake.app(Vec::new(), rules().into_iter().map(untried).collect());
        let code = below(&fake, "code");
        let mut arguments = vec![code.as_str(), "--permanent"];
        arguments.extend(["--only", "cargo-target", "--yes"]);

        let ran = run(&app, &arguments);

        let expected = format!(
            "{}
LEFT ALONE                       at least   why
  [ ] target                     4 KB       shown only: removing it has not been tested yet

Left alone: Cargo folder: none that was found can be chosen.
Nothing to clean now.
",
            looking(&["code"])
        );
        assert_eq!(ran.printed, expected);
        ran.exits_with(0);
        assert_eq!(contents(&fake), before);
    }

    #[test]
    fn help_of_clean_is_about_caches_and_build_folders() {
        let output = Fake::new().output(&["clean", "--help"]);

        let help = text(&output.stdout);
        for part in [
            "Remove caches, or build folders in your projects, after showing the plan",
            "goes to the Trash",
            "With a folder, --only is needed",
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
}
