//! `clean` on a made-up home. Nothing of the user's is read or written, and every run that
//! may remove something deletes it for good: moved files would end up in the user's Trash.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs::{self, Permissions};
    use std::io::{self, Write};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::{ExitCode, Stdio};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use clap::Parser;
    use desilt::args::Args;
    use desilt::prompt::{Entry, Prompt};
    use desilt::{App, AppError, Console, render};
    use desilt_core::rule::{self, Rule, Verified};
    use desilt_platform::MacPlatform;

    use crate::common::{Fake, Idle, npm_rule, parsed, pnpm_rule, snapshot, text, trash_rule};

    type Answer<T> = io::Result<Option<T>>;
    type Choose<'a> = Box<dyn FnMut(&[Entry]) -> Answer<Vec<usize>> + 'a>;
    type Confirm<'a> = Box<dyn FnMut() -> Answer<bool> + 'a>;

    /// Answers as the test says, and fails the test when asked what it did not expect.
    #[derive(Default)]
    struct Script<'a> {
        choose: Option<Choose<'a>>,
        confirm: Option<Confirm<'a>>,
        /// How often it was asked to confirm.
        confirmed: usize,
        /// The last question.
        question: String,
        /// Where the output of the run goes.
        screen: Screen,
    }

    impl<'a> Script<'a> {
        fn saying(answer: Option<bool>) -> Script<'a> {
            Script {
                confirm: Some(Box::new(move || Ok(answer))),
                ..Script::default()
            }
        }

        fn choosing(mut self, choose: impl FnMut(&[Entry]) -> Answer<Vec<usize>> + 'a) -> Self {
            self.choose = Some(Box::new(choose));
            self
        }
    }

    impl Prompt for Script<'_> {
        fn choose(&mut self, entries: &[Entry]) -> Answer<Vec<usize>> {
            let choose = self.choose.as_mut().expect("not to be asked to choose");
            choose(entries)
        }

        fn confirm(&mut self, question: &str) -> Answer<bool> {
            self.confirmed += 1;
            self.question = question.to_owned();
            let confirm = self.confirm.as_mut().expect("not to be asked to confirm");
            confirm()
        }
    }

    struct Ran {
        result: Result<ExitCode, AppError>,
        printed: String,
    }

    impl Ran {
        fn code(&self) -> String {
            match &self.result {
                Ok(code) => format!("{code:?}"),
                Err(error) => panic!("{error:?}\n{}", self.printed),
            }
        }

        #[track_caller]
        fn exits_with(&self, code: u8) {
            let expected = format!("{:?}", ExitCode::from(code));
            assert_eq!(self.code(), expected, "{}", self.printed);
        }

        #[track_caller]
        fn says(&self, part: &str) {
            assert!(self.printed.contains(part), "{part:?}:\n{}", self.printed);
        }

        #[track_caller]
        fn never_says(&self, part: &str) {
            assert!(!self.printed.contains(part), "{part:?}:\n{}", self.printed);
        }
    }

    /// Where the output goes. Once `closed_after` has been written, whatever follows fails, as
    /// on a pipe whose reader has gone.
    #[derive(Clone, Default)]
    struct Screen {
        printed: Rc<RefCell<Vec<u8>>>,
        closed_after: Option<&'static str>,
    }

    impl Screen {
        fn closed_after(text: &'static str) -> Screen {
            Screen {
                closed_after: Some(text),
                ..Screen::default()
            }
        }

        fn text(&self) -> String {
            String::from_utf8(self.printed.borrow().clone()).unwrap()
        }

        fn check_open(&self) -> io::Result<()> {
            match self.closed_after {
                Some(last) if self.text().contains(last) => Err(io::ErrorKind::BrokenPipe.into()),
                _ => Ok(()),
            }
        }
    }

    impl Write for Screen {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.check_open()?;
            self.printed.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Runs `clean` through the whole of `desilt::run`.
    fn clean(fake: &Fake, rules: Vec<Rule>, arguments: &[&str], script: &mut Script<'_>) -> Ran {
        let mut screen = script.screen.clone();
        let harmless = ["--permanent", "--dry-run"];
        let is_harmless = arguments.iter().any(|a| harmless.contains(a));
        assert!(is_harmless, "a test may not move files to the Trash");
        let platform = MacPlatform::new(&fake.home, fake.bin.clone().into_os_string());
        let app = App {
            rules,
            platform: platform.unwrap().with_apps(Box::new(Idle)),
        };
        let args = Args::parse_from([&["desilt", "clean"], arguments].concat());
        let mut console = Console {
            out: &mut screen,
            interactive: true,
            prompt: script,
        };
        let result = desilt::run(args, &app, &mut console);
        Ran {
            result,
            printed: screen.text(),
        }
    }

    /// Runs `clean` where nobody is asked anything.
    fn unasked(fake: &Fake, rules: Vec<Rule>, arguments: &[&str]) -> Ran {
        clean(fake, rules, arguments, &mut Script::default())
    }

    /// A real rule, as if it had been tested.
    fn tried(id: &str) -> Rule {
        let mut tried = rule::find(&rule::embedded(), id).unwrap().clone();
        tried.evidence.verified = Verified::On("test".to_owned());
        tried
    }

    fn cargo_rule() -> Rule {
        tried("cargo-registry")
    }

    /// A `uv` that names its cache in home, and only notes what it is told to clean.
    fn with_uv() -> Fake {
        let fake = Fake::new();
        fake.file(".cache/uv/archive-v0/x", 1_000_000);
        let body = "case \"$*\" in 'cache dir') echo \"$HOME/.cache/uv\";; \
                    *) echo \"$*\" >> \"$HOME/told\";; esac";
        fake.tool("uv", body);
        fake
    }

    const BOTH_OF_UV: &str = "uv-cache,uv-cache-unused";

    #[test]
    fn a_plan_with_both_rules_of_uv_says_that_one_covers_the_other() {
        let fake = with_uv();
        let mut rules = vec![tried("uv-cache"), tried("uv-cache-unused")];
        for _ in 0..2 {
            let arguments = ["--only", BOTH_OF_UV, "--dry-run"];

            let ran = unasked(&fake, rules.clone(), &arguments);

            ran.exits_with(0);
            let cache = fake.home.join(".cache/uv");
            let uv = fake.bin.join("uv");
            ran.says(&format!(
                "  uv download cache: would free at least 1 MB\n    {}\n    \
                 Covers: uv unused cache entries\n    runs: {} cache clean\n",
                cache.display(),
                uv.display()
            ));
            ran.says("In all: would free at least 1 MB\n");
            ran.never_says("cache prune");
            ran.never_says("not counting");
            rules.reverse();
        }
    }

    #[test]
    fn cleaning_with_both_rules_of_uv_runs_only_the_full_one() {
        let fake = with_uv();
        let rules = vec![tried("uv-cache"), tried("uv-cache-unused")];
        let arguments = ["--only", BOTH_OF_UV, "--yes", "--permanent"];

        let ran = unasked(&fake, rules, &arguments);

        ran.exits_with(0);
        ran.says("    Covers: uv unused cache entries\n");
        ran.says("Cleaned 1 of 1 folders.\n");
        ran.says("Expected to be freed by deleting and cleaning: at least 1 MB\n");
        ran.never_says("not counting");
        ran.never_says("Not done");
        let told = fs::read_to_string(fake.home.join("told")).unwrap();
        assert_eq!(told, "cache clean\n");
    }

    /// A home with a file in each folder of the Cargo registry.
    fn with_registry() -> Fake {
        let fake = Fake::new();
        fake.file(".cargo/registry/cache/index/a.crate", 2_000_000);
        fake.file(".cargo/registry/src/index/a/lib.rs", 1_000_000);
        fake
    }

    fn is_there(fake: &Fake, below_home: &str) -> bool {
        fake.home.join(below_home).exists()
    }

    const CRATE: &str = ".cargo/registry/cache/index/a.crate";

    /// The caches of a safe and of a rebuild rule.
    fn two_tiers() -> (Fake, Vec<Rule>) {
        let fake = Fake::new();
        fake.file("Library/Caches/alpha/data", 1_000_000);
        fake.file("Library/Caches/beta/data", 1_000_000);
        let rules = vec![trash_rule("alpha", "safe"), trash_rule("beta", "rebuild")];
        (fake, rules)
    }

    /// An `npm` that names its cache in home, and does `cleaning` when told to clean.
    fn fake_npm(fake: &Fake, cleaning: &str) {
        fake.file(".npm/_cacache/entry", 1_000_000);
        let body = format!("case \"$1\" in config) echo \"$HOME/.npm\";; *) {cleaning};; esac");
        fake.tool("npm", &body);
    }

    #[test]
    fn dry_run_changes_nothing_and_writes_no_log() {
        let fake = with_registry();
        let (mut before, mut after) = (Vec::new(), Vec::new());
        snapshot(&fake.home, &mut before);

        let ran = unasked(&fake, vec![cargo_rule()], &["--dry-run"]);

        ran.exits_with(0);
        ran.says("Looking for caches");
        ran.says("Would move to the Trash");
        for folder in ["cache", "src"] {
            let path = fake.home.join(".cargo/registry").join(folder);
            ran.says(path.to_str().unwrap());
        }
        ran.says("Cargo registry cache: would free at least 3 MB");
        assert!(
            ran.printed.ends_with("\nNothing was changed.\n"),
            "{}",
            ran.printed
        );
        let permanent = unasked(&fake, vec![cargo_rule()], &["--dry-run", "--permanent"]);
        permanent.says("Would delete for good");
        permanent.never_says("Trash");
        snapshot(&fake.home, &mut after);
        assert_eq!(before, after);
        assert!(!is_there(&fake, "Library/Logs"));
    }

    #[test]
    fn dry_run_shows_the_full_tool_path_and_that_it_is_permanent() {
        let fake = Fake::new();
        fake_npm(&fake, "exit 1");

        let ran = unasked(&fake, vec![npm_rule()], &["--dry-run"]);

        ran.exits_with(0);
        ran.says("Would clean with its own tool (for good, not through the Trash)");
        let command = format!("{} cache clean --force", fake.bin.join("npm").display());
        ran.says(&command);
        ran.says(fake.home.join(".npm/_cacache").to_str().unwrap());
    }

    #[test]
    fn cleans_only_the_named_rule() {
        let (fake, rules) = two_tiers();
        fake.file("Library/Caches/gamma/data", 1_000);
        let rules = [rules, vec![trash_rule("gamma", "safe")]].concat();

        let ran = unasked(&fake, rules, &["--only", "gamma", "--yes", "--permanent"]);

        ran.exits_with(0);
        assert!(!is_there(&fake, "Library/Caches/gamma/data"));
        assert!(is_there(&fake, "Library/Caches/alpha/data"));
        assert!(is_there(&fake, "Library/Caches/beta/data"));
    }

    #[test]
    fn yes_does_not_include_rebuild_rules() {
        let (fake, rules) = two_tiers();

        let ran = unasked(&fake, rules, &["--yes", "--permanent"]);

        ran.exits_with(0);
        assert!(!is_there(&fake, "Library/Caches/alpha/data"));
        assert!(is_there(&fake, "Library/Caches/beta/data"));
        ran.never_says("The beta cache");
    }

    #[test]
    fn yes_with_only_includes_a_named_rebuild_rule() {
        let (fake, rules) = two_tiers();

        let ran = unasked(
            &fake,
            rules,
            &["--only", "alpha,beta", "--yes", "--permanent"],
        );

        ran.exits_with(0);
        assert!(!is_there(&fake, "Library/Caches/alpha/data"));
        assert!(!is_there(&fake, "Library/Caches/beta/data"));
        ran.says("Cost: Slower the first time");
    }

    #[test]
    fn says_what_a_rebuild_rule_costs_before_it_asks() {
        let (fake, mut rules) = two_tiers();
        rules[1].text.after = Some("make again".to_owned());
        let mut script = Script::saying(Some(false));

        let ran = clean(
            &fake,
            rules,
            &["--only", "beta", "--permanent"],
            &mut script,
        );

        ran.exits_with(0);
        ran.says("Cost: Slower the first time");
        ran.says("Afterwards: run `make again`");
    }

    #[test]
    fn an_unknown_id_is_a_usage_error() {
        let (fake, rules) = two_tiers();

        let ran = unasked(&fake, rules, &["--only", "alpha,nothing", "--permanent"]);

        let Err(AppError::Usage(message)) = &ran.result else {
            panic!("{:?}", ran.result);
        };
        assert!(message.contains("`nothing`"), "{message}");
        assert!(message.contains("alpha, beta"), "{message}");
        assert_eq!(ran.printed, "");
    }

    #[test]
    fn without_a_terminal_it_refuses_and_says_what_to_pass() {
        let fake = with_registry();
        let started = Instant::now();

        let output = fake
            .binary(&["clean", "--permanent"])
            .stdin(Stdio::null())
            .output()
            .unwrap();

        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        assert_eq!(text(&output.stdout), "");
        for part in ["--yes", "--dry-run"] {
            assert!(
                text(&output.stderr).contains(part),
                "{}",
                text(&output.stderr)
            );
        }
    }

    #[test]
    fn reports_predicted_and_measured_space() {
        let fake = with_registry();

        let ran = unasked(&fake, vec![cargo_rule()], &["--yes", "--permanent"]);

        ran.exits_with(0);
        ran.says("Expected to be freed by deleting and cleaning: at least 3 MB");
        ran.says("Free space");
        ran.says("other programs change it too");
        ran.never_says("Trash");
        assert!(!is_there(&fake, CRATE));
        assert!(is_there(&fake, ".cargo/registry/src"));
        assert!(is_there(&fake, "Library/Logs/desilt/operations.jsonl"));
    }

    #[test]
    fn exit_code_is_3_when_something_was_skipped() {
        let fake = with_registry();
        let link = fake.home.join("Documents");
        // After the yes, the folder of one step becomes protected.
        let mut script = Script {
            confirm: Some(Box::new(|| {
                symlink(fake.home.join(".cargo/registry/src"), &link)?;
                Ok(Some(true))
            })),
            ..Script::default()
        };
        let arguments = ["--only", "cargo-registry", "--permanent"];

        let ran = clean(&fake, vec![cargo_rule()], &arguments, &mut script);
        drop(script);

        ran.exits_with(3);
        let src = fake.home.join(".cargo/registry/src");
        ran.says(&format!(
            "Not done: Cargo registry cache, {}: skipped: this folder is protected",
            src.display()
        ));
        assert!(is_there(&fake, ".cargo/registry/src/index/a/lib.rs"));
        assert!(!is_there(&fake, CRATE));
        ran.says("Expected to be freed by deleting and cleaning: at least 2 MB");
    }

    #[test]
    fn a_step_that_fails_is_reported_and_the_others_go_on() {
        let fake = with_registry();
        fake_npm(&fake, "echo broken >&2; exit 1");
        let rules = vec![npm_rule(), cargo_rule()];

        let ran = unasked(&fake, rules, &["--yes", "--permanent"]);

        ran.exits_with(3);
        ran.says("Not done: The npm-cache cache");
        ran.says("broken");
        ran.says("part of it may already be removed");
        assert!(!is_there(&fake, CRATE));
    }

    #[test]
    fn a_no_or_a_cancel_leaves_the_files_and_no_log() {
        for answer in [Some(false), None] {
            let fake = with_registry();
            let mut script = Script::saying(answer);
            let arguments = ["--only", "cargo-registry", "--permanent"];

            let ran = clean(&fake, vec![cargo_rule()], &arguments, &mut script);

            ran.exits_with(0);
            assert_eq!(script.confirmed, 1, "{answer:?}");
            ran.says("Will delete for good");
            ran.says("Nothing was changed.");
            assert!(is_there(&fake, CRATE), "{answer:?}");
            assert!(!is_there(&fake, "Library/Logs"), "{answer:?}");
        }
    }

    #[test]
    fn an_answer_that_cannot_be_read_is_not_a_yes() {
        let fake = with_registry();
        let mut script = Script {
            confirm: Some(Box::new(|| Err(io::ErrorKind::UnexpectedEof.into()))),
            ..Script::default()
        };
        let arguments = ["--only", "cargo-registry", "--permanent"];

        let ran = clean(&fake, vec![cargo_rule()], &arguments, &mut script);

        assert!(
            matches!(ran.result, Err(AppError::Prompt(_))),
            "{:?}",
            ran.result
        );
        assert!(is_there(&fake, CRATE));
        assert!(!is_there(&fake, "Library/Logs"));
    }

    #[test]
    fn an_empty_or_cancelled_choice_changes_nothing() {
        for answer in [Some(Vec::new()), None] {
            let fake = with_registry();
            let mut script = Script::default().choosing(|_| Ok(answer.clone()));

            let ran = clean(&fake, vec![cargo_rule()], &["--permanent"], &mut script);
            drop(script);

            ran.exits_with(0);
            ran.says("Nothing was changed.");
            ran.never_says("Will delete");
            assert!(is_there(&fake, CRATE));
            assert!(!is_there(&fake, "Library/Logs"));
        }
    }

    #[test]
    fn cleans_what_the_person_chose() {
        let (fake, mut rules) = two_tiers();
        // Held, and so not in the list.
        fake.file("Library/Caches/held/data", 1_000);
        let mut held = trash_rule("held", "safe");
        held.evidence.verified = Verified::Pending;
        rules.push(held);
        let mut offered = Vec::new();
        let mut script = Script::saying(Some(true)).choosing(|entries| {
            let of = |entry: &Entry| (entry.label.clone(), entry.checked);
            offered = entries.iter().map(of).collect();
            Ok(Some(vec![1]))
        });

        let ran = clean(&fake, rules, &["--permanent"], &mut script);
        drop(script);

        ran.exits_with(0);
        let expected = [
            ("The alpha cache, at least 1 MB".to_owned(), true),
            ("The beta cache, at least 1 MB (REBUILD)".to_owned(), false),
        ];
        assert_eq!(offered, expected);
        // Printed as `scan` prints them, before the choice.
        ran.says("[x] The alpha cache");
        ran.says("[ ] The held cache");
        ran.never_says("Looking for caches");
        assert!(is_there(&fake, "Library/Caches/alpha/data"));
        assert!(!is_there(&fake, "Library/Caches/beta/data"));
        assert!(is_there(&fake, "Library/Caches/held/data"));
    }

    #[test]
    fn only_without_yes_still_asks() {
        let (fake, rules) = two_tiers();
        let mut script = Script::saying(Some(true));

        let ran = clean(
            &fake,
            rules,
            &["--only", "beta", "--permanent"],
            &mut script,
        );

        ran.exits_with(0);
        assert_eq!(script.confirmed, 1);
        assert!(!is_there(&fake, "Library/Caches/beta/data"));
        assert!(is_there(&fake, "Library/Caches/alpha/data"));
    }

    #[test]
    fn a_named_rule_that_is_held_is_said_and_exits_with_three() {
        for mode in ["--dry-run", "--yes"] {
            let (fake, mut rules) = two_tiers();
            rules[1].evidence.verified = Verified::Pending;
            let arguments = ["--only", "beta", mode, "--permanent"];

            let ran = unasked(&fake, rules, &arguments);

            ran.exits_with(3);
            ran.says("Left alone: The beta cache: shown only: removing it has not been tested");
            ran.says(NOTHING_NOW);
            assert!(is_there(&fake, "Library/Caches/beta/data"));
            assert!(!is_there(&fake, "Library/Logs"));
        }
    }

    #[test]
    fn a_held_rule_that_was_not_named_does_not_change_the_exit_code() {
        let (fake, mut rules) = two_tiers();
        rules[0].evidence.verified = Verified::Pending;

        let ran = unasked(&fake, rules, &["--yes", "--permanent"]);

        ran.exits_with(0);
        ran.says(NOTHING_NOW);
        ran.never_says("Left alone");
        assert!(!is_there(&fake, "Library/Logs"));
    }

    #[test]
    fn stops_before_anything_is_removed_when_a_tool_is_gone() {
        let fake = with_registry();
        fake_npm(&fake, "exit 1");
        let npm = fake.bin.join("npm");
        let mut script = Script::default().choosing(|_| {
            fs::set_permissions(&npm, Permissions::from_mode(0o644))?;
            Ok(Some(vec![0, 1]))
        });

        let ran = clean(
            &fake,
            vec![npm_rule(), cargo_rule()],
            &["--permanent"],
            &mut script,
        );
        drop(script);

        assert!(
            matches!(ran.result, Err(AppError::Tool(_))),
            "{:?}",
            ran.result
        );
        ran.never_says("Will ");
        assert!(is_there(&fake, CRATE));
        assert!(!is_there(&fake, "Library/Logs"));
    }

    #[test]
    fn says_that_cleaning_could_not_start_when_the_log_cannot_be_opened() {
        let fake = with_registry();
        fake.file("Library/Logs", 1);

        let ran = unasked(&fake, vec![cargo_rule()], &["--yes", "--permanent"]);

        let error = ran.result.expect_err("cleaning cannot start");
        let mut said = Vec::new();
        render::error(&mut said, &error).unwrap();
        let said = String::from_utf8(said).unwrap();
        assert!(said.contains("cannot start cleaning"), "{said}");
        assert!(!said.contains("look at this Mac"), "{said}");
        assert!(is_there(&fake, CRATE));
    }

    #[test]
    fn an_output_that_closes_before_the_removal_is_a_failure() {
        for last in ["", "Looking for caches", "In all:"] {
            let fake = with_registry();
            let mut script = Script {
                screen: Screen::closed_after(last),
                ..Script::default()
            };
            let arguments = ["--yes", "--permanent"];

            let ran = clean(&fake, vec![cargo_rule()], &arguments, &mut script);

            let error = ran.result.expect_err(last);
            assert!(matches!(error, AppError::Unshown(_)), "{last}: {error:?}");
            assert!(is_there(&fake, CRATE), "{last}");
            assert!(!is_there(&fake, "Library/Logs"), "{last}");
        }
    }

    #[test]
    fn an_output_that_closes_after_the_removal_does_not_change_the_exit_code() {
        for (link, code) in [(false, 0), (true, 3)] {
            let fake = with_registry();
            let documents = fake.home.join("Documents");
            let src = fake.home.join(".cargo/registry/src");
            // With the link, the folder of one step is protected once it is cleaned.
            let protect = || match link {
                true => symlink(&src, &documents),
                false => Ok(()),
            };
            let mut script = Script {
                confirm: Some(Box::new(move || protect().map(|()| Some(true)))),
                screen: Screen::closed_after("Cleaning...\n"),
                ..Script::default()
            };
            let arguments = ["--only", "cargo-registry", "--permanent"];

            let ran = clean(&fake, vec![cargo_rule()], &arguments, &mut script);

            ran.exits_with(code);
            drop(script);
            ran.never_says("folders.");
            assert!(!is_there(&fake, CRATE));
        }
    }

    #[test]
    fn a_closed_pipe_fails_a_cleaning_and_not_a_dry_run() {
        let fake = with_registry();
        for (mode, code) in [("--yes", 1), ("--dry-run", 0)] {
            let (reader, writer) = io::pipe().unwrap();
            drop(reader);
            let child = fake
                .binary(&["clean", mode, "--permanent"])
                .stdout(writer)
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();

            let output = child.wait_with_output().unwrap();

            let said = text(&output.stderr);
            assert_eq!(output.status.code(), Some(code), "{mode}: {said}");
            assert_eq!(said.contains("nothing was removed"), code == 1, "{said}");
        }
    }

    #[test]
    fn says_that_it_is_cleaning_after_the_yes() {
        let fake = with_registry();

        let ran = unasked(&fake, vec![cargo_rule()], &["--yes", "--permanent"]);

        ran.says("\nCleaning...\n");
    }

    // A rule that was not named can still hold the one that was.
    #[test]
    fn only_surveys_every_rule() {
        let (fake, mut rules) = two_tiers();
        let shared = "action = \"trash\"\nlocation.paths = [\"{user_caches}/alpha\"]";
        rules.push(parsed("twin", "safe", shared));

        let ran = unasked(&fake, rules, &["--only", "alpha", "--yes", "--permanent"]);

        ran.exits_with(3);
        ran.says("Left alone: The alpha cache: skipped: shares a folder with The twin cache");
        assert!(is_there(&fake, "Library/Caches/alpha/data"));
    }

    #[test]
    fn the_plan_is_on_the_screen_when_it_asks() {
        let fake = with_registry();
        let screen = Screen::default();
        let seen = screen.clone();
        let mut at_the_question = String::new();
        let mut script = Script {
            confirm: Some(Box::new(|| {
                at_the_question = seen.text();
                Ok(Some(false))
            })),
            screen,
            ..Script::default()
        };
        let arguments = ["--only", "cargo-registry", "--permanent"];

        clean(&fake, vec![cargo_rule()], &arguments, &mut script).exits_with(0);
        drop(script);

        let src = fake.home.join(".cargo/registry/src");
        assert!(at_the_question.contains("Will delete for good"));
        assert!(
            at_the_question.contains(src.to_str().unwrap()),
            "{at_the_question}"
        );
    }

    const NOTHING_NOW: &str = "Nothing to clean now. `desilt scan` shows what was found \
                               and why it is left alone.\n";

    // A rebuild cache that nobody named is found and not held, yet it is left.
    #[test]
    fn does_not_say_there_is_nothing_when_a_cache_waits_to_be_named() {
        let (fake, mut rules) = two_tiers();
        rules.remove(0);

        let ran = unasked(&fake, rules, &["--yes", "--permanent"]);

        ran.says("Nothing to clean now. `desilt scan` shows what was found.\n");
        assert!(is_there(&fake, "Library/Caches/beta/data"));
    }

    #[test]
    fn does_not_say_there_is_nothing_when_something_is_held() {
        let (fake, mut rules) = two_tiers();
        rules[0].evidence.verified = Verified::Pending;

        let held = unasked(&fake, rules, &["--yes", "--permanent"]);
        let empty = unasked(&Fake::new(), vec![cargo_rule()], &["--yes", "--permanent"]);

        held.says(NOTHING_NOW);
        empty.says("Nothing to clean.\n");
    }

    #[test]
    fn names_a_named_rule_whose_cache_is_not_there() {
        let (fake, mut rules) = two_tiers();
        rules.push(cargo_rule());
        let arguments = [
            "--only",
            "cargo-registry,alpha,cargo-registry",
            "--yes",
            "--permanent",
        ];

        let ran = unasked(&fake, rules, &arguments);

        ran.exits_with(0);
        let said = "Not found on this Mac: Cargo registry cache.\n";
        assert_eq!(ran.printed.matches(said).count(), 1, "{}", ran.printed);
        assert!(!is_there(&fake, "Library/Caches/alpha/data"));
    }

    #[test]
    fn the_plan_says_what_each_item_frees_costs_and_when() {
        let (fake, rules) = two_tiers();
        let arguments = ["--only", "alpha,beta", "--permanent"];
        let mut script = Script::saying(Some(false));

        let ran = clean(&fake, rules.clone(), &arguments, &mut script);

        ran.says("The alpha cache: frees at least 1 MB\n");
        ran.says("In all: frees at least 2 MB\n");
        assert_eq!(
            ran.printed.matches("Cost: Slower the first time").count(),
            2
        );
        let dry = unasked(&fake, rules, &["--dry-run"]);
        dry.says("Would move to the Trash (space is freed only once the Trash is emptied)\n");
        dry.says("The alpha cache: would free at least 1 MB\n");
        dry.says("In all: would free at least 1 MB\n");
    }

    #[test]
    fn names_what_is_counted_only_after_cleaning() {
        let fake = with_registry();
        fake.pnpm("12.23.0");

        let ran = unasked(&fake, vec![cargo_rule(), pnpm_rule()], &["--dry-run"]);

        ran.says("The pnpm-store cache: what it would free is known only after cleaning\n");
        ran.says("In all: would free at least 3 MB, not counting The pnpm-store cache\n");
    }

    #[test]
    fn lets_only_a_new_enough_pnpm_clean() {
        let arguments = ["--only", "pnpm-store", "--yes", "--permanent"];
        let fake = Fake::new();
        fake.pnpm("12.22.0");

        let ran = unasked(&fake, vec![pnpm_rule()], &arguments);

        ran.exits_with(3);
        ran.says(
            "Left alone: The pnpm-store cache: skipped: it needs pnpm 12.23 or later, \
             which could not be confirmed\n",
        );
        assert!(!is_there(&fake, "told"));

        fake.pnpm("12.23.0");
        unasked(&fake, vec![pnpm_rule()], &arguments).exits_with(0);
        let told = fs::read_to_string(fake.home.join("told")).unwrap();
        assert_eq!(told, "store prune\n");
    }

    #[test]
    fn the_question_says_for_good_when_anything_is() {
        let fake = with_registry();
        fake_npm(&fake, "exit 1");
        // Only `--permanent` runs are allowed here, so the Trash side is the unit test's.
        let mut script = Script::saying(Some(false));
        let arguments = ["--only", "npm-cache", "--permanent"];

        clean(&fake, vec![npm_rule()], &arguments, &mut script).exits_with(0);

        assert!(script.question.contains("for good"), "{}", script.question);
    }

    #[test]
    fn says_of_a_tool_that_is_gone_at_its_step_that_it_is_not_installed() {
        let fake = Fake::new();
        fake_npm(&fake, "exit 1");
        let npm = fake.bin.join("npm");
        let mut script = Script {
            confirm: Some(Box::new(|| {
                fs::set_permissions(&npm, Permissions::from_mode(0o644))?;
                Ok(Some(true))
            })),
            ..Script::default()
        };
        let arguments = ["--only", "npm-cache", "--permanent"];

        let ran = clean(&fake, vec![npm_rule()], &arguments, &mut script);
        drop(script);

        ran.exits_with(3);
        ran.says(": skipped: npm is not installed\n");
        ran.never_says("not checked");
        ran.says("Cleaned 0 of 1 folders.\n");
    }

    #[test]
    fn help_of_only_says_where_the_ids_are() {
        let output = Fake::new().output(&["clean", "--help"]);

        let printed = text(&output.stdout);
        assert!(printed.contains("`scan --json`"), "{printed}");
    }

    #[test]
    fn help_says_that_permanent_cannot_be_undone() {
        let output = Fake::new().output(&["clean", "--help"]);

        assert_eq!(output.status.code(), Some(0));
        let printed = text(&output.stdout);
        assert!(printed.contains("cannot be undone"), "{printed}");
    }
}
