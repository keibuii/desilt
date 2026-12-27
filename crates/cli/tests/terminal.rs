//! The questions of `clean` as a person meets them, on a pseudo-terminal that
//! `/usr/bin/script` provides. The program under test is this test program itself, started
//! again for [`tests::terminal_helper`], over a made-up home. Whatever it removes it deletes
//! for good.

#![cfg(target_os = "macos")]

#[cfg(test)]
mod common;
#[cfg(test)]
#[path = "common/model.rs"]
mod model;

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use clap::Parser;
    use desilt::args::Args;
    use desilt::prompt::Terminal;
    use desilt::{App, Console};
    use desilt_core::rule::{self, Verified};
    use desilt_platform::MacPlatform;

    use crate::common::{Fake, Idle, npm_rule};
    use crate::model::Model;

    /// Set only for the helper: the temporary folder that holds the made-up home.
    const ROOT: &str = "DC_TERMINAL_TEST";
    /// Made by a test of this file. Holds the arguments of the run, a line for each.
    const MARK: &str = "made-by-a-terminal-test";
    const CRATE: &str = ".cargo/registry/cache/index/a.crate";
    const LIST: &str = "What to clean";
    const QUESTION: &str = "Clean these now";
    const CANCELLED: &str = "Cancelled. Nothing was changed.";
    const PATIENCE: Duration = Duration::from_secs(20);
    /// Rows and columns that are taken for a terminal which reports 0 x 0, as the one of these
    /// tests does when it is not told a size.
    const USUAL: [usize; 2] = [24, 80];

    fn wait_until(mut done: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > PATIENCE {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// The program on the terminal. It does nothing in a plain test run.
    #[test]
    fn terminal_helper() {
        let Some(root) = env::var_os(ROOT).map(PathBuf::from) else {
            return;
        };
        // Only a folder that a test of this file made.
        let arguments = fs::read_to_string(root.join(MARK)).unwrap();
        let mut cargo = rule::find(&rule::embedded(), "cargo-registry")
            .unwrap()
            .clone();
        cargo.evidence.verified = Verified::On("test".to_owned());
        let mut target = rule::find_project(&rule::embedded_projects(), "cargo-target")
            .unwrap()
            .clone();
        for recipe in &mut target.again {
            recipe.evidence.verified = Verified::On("test".to_owned());
        }
        let platform = MacPlatform::new(&root.join("home"), root.join("bin").into_os_string());
        let app = App {
            rules: vec![cargo, npm_rule()],
            project_rules: vec![target],
            platform: platform.unwrap().with_apps(Box::new(Idle)),
        };
        // Waits, so that a test can type before anything is asked.
        fs::write(root.join("ready"), "").unwrap();
        assert!(wait_until(|| root.join("go").exists()));
        let mut console = Console {
            out: &mut io::stdout().lock(),
            interactive: true,
            prompt: &mut Terminal,
        };
        let args = ["desilt", "clean", "--permanent"].into_iter();
        let args = Args::parse_from(args.chain(arguments.lines()));
        let result = desilt::run(args, &app, &mut console);
        fs::write(root.join("result"), format!("{result:?}")).unwrap();
    }

    /// One run of the helper, and the person in front of it.
    struct Session {
        fake: Fake,
        child: Child,
        keys: ChildStdin,
        screen: Arc<Mutex<Vec<u8>>>,
    }

    impl Drop for Session {
        /// Only the process that this session started.
        fn drop(&mut self) {
            // Both fail only when it is gone already.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "runs the test program on a terminal"
    )]
    fn on_a_terminal(root: &Path, size: [usize; 2]) -> Child {
        let [rows, columns] = size;
        let set_size = match size {
            USUAL => String::new(),
            _ => format!("/bin/stty rows {rows} columns {columns} && "),
        };
        Command::new("/usr/bin/script")
            .args(["-q", "/dev/null", "/bin/sh", "-c"])
            .arg(format!("{set_size}exec \"$0\" \"$@\""))
            .arg(env::current_exe().unwrap())
            .args(["--exact", "tests::terminal_helper", "--nocapture"])
            .env_clear()
            .env(ROOT, root)
            .env("TERM", "xterm")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Reads all the time: the program cannot set up the terminal while output waits.
    fn follow(mut output: impl Read + Send + 'static) -> Arc<Mutex<Vec<u8>>> {
        let screen = Arc::new(Mutex::new(Vec::new()));
        let shown = Arc::clone(&screen);
        thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(read @ 1..) = output.read(&mut chunk) {
                shown.lock().unwrap().extend_from_slice(&chunk[..read]);
            }
        });
        screen
    }

    impl Session {
        fn start(fake: Fake) -> Session {
            Session::start_with(fake, &[])
        }

        fn start_with(fake: Fake, arguments: &[&str]) -> Session {
            Session::start_on(USUAL, fake, arguments)
        }

        fn start_on(size: [usize; 2], fake: Fake, arguments: &[&str]) -> Session {
            fake.file(CRATE, 100_000);
            let root = fake.home.parent().unwrap().to_owned();
            fs::write(root.join(MARK), arguments.join("\n")).unwrap();
            let mut child = on_a_terminal(&root, size);
            let keys = child.stdin.take().unwrap();
            let screen = follow(child.stdout.take().unwrap());
            let session = Session {
                fake,
                child,
                keys,
                screen,
            };
            assert!(wait_until(|| root.join("ready").exists()));
            session
        }

        fn root(&self) -> &Path {
            self.fake.home.parent().unwrap()
        }

        /// Lets the program go on to its scan.
        fn go(&self) {
            fs::write(self.root().join("go"), "").unwrap();
        }

        fn screen(&self) -> String {
            String::from_utf8_lossy(&self.screen.lock().unwrap()).into_owned()
        }

        #[track_caller]
        fn shows(&self, part: &str) {
            let seen = wait_until(|| self.screen().contains(part));
            assert!(seen, "{part:?} was not shown:\n{}", self.screen());
            // The terminal is set up to read a key only after the question is written.
            thread::sleep(Duration::from_millis(300));
        }

        fn types(&mut self, keys: &str) {
            self.keys.write_all(keys.as_bytes()).unwrap();
            self.keys.flush().unwrap();
        }

        /// What `clean` returned, once it has.
        #[track_caller]
        fn ends(&mut self) -> String {
            let ended = wait_until(|| self.child.try_wait().unwrap().is_some());
            assert!(ended, "still running:\n{}", self.screen());
            fs::read_to_string(self.root().join("result")).unwrap_or_default()
        }

        fn is_running(&mut self) -> bool {
            self.child.try_wait().unwrap().is_none()
        }

        fn kept_the_files(&self) -> bool {
            self.fake.home.join(CRATE).exists()
        }

        #[track_caller]
        fn was_cancelled(&mut self) {
            let result = self.ends();
            assert_eq!(
                result,
                "Ok(ExitCode(unix_exit_status(0)))",
                "{}",
                self.screen()
            );
            // The reader may still be behind the program.
            self.shows(CANCELLED);
            let screen = self.screen();
            // In the first column: after a line break or a return to it.
            let written = without_codes(&screen);
            let (before, _) = written.split_once(CANCELLED).unwrap();
            assert!(before.ends_with(['\n', '\r']), "{screen:?}");
            assert!(self.kept_the_files());
            // The cursor, hidden for a question, is there again.
            let last = |code: &str| screen.rfind(code);
            assert!(last("\x1b[?25h") >= last("\x1b[?25l"), "{screen:?}");
        }
    }

    /// `screen` without the sequences that move the cursor or show it.
    fn without_codes(screen: &str) -> String {
        let mut parts = screen.split("\x1b[");
        let mut text = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            // A sequence ends with its first letter.
            let after = part.split_once(|c: char| c.is_ascii_alphabetic());
            text.push_str(after.map_or("", |(_, after)| after));
        }
        text
    }

    /// A session that has reached the question.
    fn at_the_question() -> Session {
        let mut session = Session::start(Fake::new());
        session.go();
        session.shows(LIST);
        session.types("\r");
        session.shows(QUESTION);
        session.shows("Clean these now, for good where the plan says so? [y/N] ");
        session
    }

    // Enter and then y would choose and confirm.
    #[test]
    fn keys_typed_before_the_list_do_not_answer_it() {
        let mut session = Session::start(Fake::new());
        session.types("\ry\r");
        // Time for the keys to reach the terminal, before the scan starts.
        thread::sleep(Duration::from_millis(500));
        session.go();
        session.shows(LIST);

        session.types("\x1b");

        session.was_cancelled();
        assert!(!session.screen().contains(QUESTION), "{}", session.screen());
    }

    #[test]
    fn keys_typed_before_the_question_do_not_answer_it() {
        let mut session = Session::start(Fake::new());
        session.go();
        session.shows(LIST);
        session.shows("Space turns a line on or off, Enter shows the plan, Esc cancels");
        // In one write: the first Enter is for the list, the rest comes too early.
        session.types("\ry\r");
        session.shows(QUESTION);
        assert!(session.is_running());

        session.types("\r");

        session.was_cancelled();
    }

    #[test]
    fn ctrl_c_at_the_list_is_a_cancel() {
        let mut session = Session::start(Fake::new());
        session.go();
        session.shows(LIST);

        session.types("\x03");

        session.was_cancelled();
    }

    // The question reads a line, so the terminal itself sends the signal, and it ends the
    // program as anywhere else.
    #[test]
    fn ctrl_c_at_the_question_ends_the_program() {
        let mut session = at_the_question();

        session.types("\x03");

        // `script` exits with the number of the signal, and nothing was returned.
        let result = session.ends();
        assert_eq!(result, "", "{}", session.screen());
        assert_eq!(session.child.wait().unwrap().code(), Some(2));
        assert!(session.kept_the_files());
        assert!(!session.fake.home.join("Library/Logs").exists());
    }

    // A tool would inherit that Ctrl-C is ignored, and could then not be stopped.
    #[test]
    fn a_tool_that_cleans_after_the_questions_can_be_interrupted() {
        let fake = Fake::new();
        fake.file(".npm/_cacache/entry", 100_000);
        let cleaning = "kill -INT $$; : > \"$HOME/interrupt-was-ignored\"";
        let body = format!("case \"$1\" in config) echo \"$HOME/.npm\";; *) {cleaning};; esac");
        fake.tool("npm", &body);
        let mut session = Session::start(fake);
        session.go();
        session.shows(LIST);
        session.types("\r");
        session.shows(QUESTION);

        session.types("y\r");

        let result = session.ends();
        assert_eq!(
            result,
            "Ok(ExitCode(unix_exit_status(3)))",
            "{}",
            session.screen()
        );
        let ignored = session.fake.home.join("interrupt-was-ignored");
        assert!(!ignored.exists(), "or this test run itself ignores Ctrl-C");
        assert!(!session.kept_the_files());
    }

    #[test]
    fn a_yes_counts_only_with_enter() {
        for yes in [["y", "\r"], ["ye", "s\r"]] {
            let mut session = at_the_question();

            session.types(yes[0]);
            thread::sleep(Duration::from_millis(500));
            assert!(session.is_running() && session.kept_the_files(), "{yes:?}");
            session.types(yes[1]);

            session.ends();
            assert!(!session.kept_the_files(), "{yes:?}");
        }
    }

    #[test]
    fn esc_and_then_enter_is_a_cancel() {
        let mut session = at_the_question();

        session.types("y\x1b\r");

        session.was_cancelled();
    }

    // Each of these removed the files when single keys decided.
    #[test]
    fn a_line_that_is_not_yes_removes_nothing() {
        for line in ["no way\r", "not today\r", "y\x7f\r"] {
            let mut session = at_the_question();

            session.types(line);

            session.was_cancelled();
        }
    }

    #[test]
    fn a_yes_line_removes() {
        for line in ["y\r", "yes\r"] {
            let mut session = at_the_question();

            session.types(line);

            let result = session.ends();
            assert_eq!(result, "Ok(ExitCode(unix_exit_status(0)))");
            assert!(!session.kept_the_files(), "{}", session.screen());
        }
    }

    // Keys with which the terminal hands over a part of a line: what comes after can no
    // longer correct it.
    #[test]
    fn a_line_handed_over_in_parts_removes_nothing() {
        let sequences: [&[&str]; 5] = [
            // Ctrl-D, then Backspace or Ctrl-U to take the y back.
            &["y\x04", "\x7f\r"],
            &["y\x04", "\x15\r"],
            &["y\x04", "\r"],
            // Ctrl-Y.
            &["y\x19", "\r"],
            // Ctrl-V and Ctrl-J put a line break inside the line.
            &["y\x16\nno way\r"],
        ];
        for parts in sequences {
            let mut session = at_the_question();

            for part in parts {
                // The program may have ended, and then nothing takes the rest.
                let _ = session.keys.write_all(part.as_bytes());
                let _ = session.keys.flush();
                thread::sleep(Duration::from_millis(300));
            }

            session.was_cancelled();
        }
    }

    #[test]
    fn an_end_of_input_is_a_no_also_after_a_y() {
        for keys in ["\x04", "y\x04"] {
            let mut session = at_the_question();

            session.types(keys);

            session.was_cancelled();
        }
    }

    #[test]
    fn enter_alone_is_a_no() {
        let mut session = at_the_question();

        session.types("\r");

        session.was_cancelled();
    }

    /// A session that has reached the list of the build folders in `~/code`, first `one`.
    fn at_the_build_folders() -> Session {
        let fake = Fake::new();
        for (project, size) in [("one", 2_000_000), ("two", 1_000_000)] {
            fake.file(&format!("code/{project}/Cargo.toml"), 1);
            fake.file(&format!("code/{project}/target/CACHEDIR.TAG"), 1);
            fake.file(&format!("code/{project}/target/debug/app"), size);
        }
        at_the_list_of(fake)
    }

    /// A session that looks for the build folders in `~/code`.
    fn searching(fake: Fake, size: [usize; 2]) -> Session {
        let code = fake.home.join("code");
        let arguments = ["--projects", code.to_str().unwrap()];
        let session = Session::start_on(size, fake, &arguments);
        session.go();
        session
    }

    /// A session that has reached the list of the build folders in `~/code`.
    fn at_the_list_of(fake: Fake) -> Session {
        let session = searching(fake, USUAL);
        session.shows(LIST);
        session.shows("Esc cancels");
        session
    }

    fn are_there(session: &Session) -> [bool; 2] {
        ["one", "two"].map(|project| {
            let built = format!("code/{project}/target/debug/app");
            session.fake.home.join(built).exists()
        })
    }

    #[test]
    fn enter_at_the_build_folders_chooses_none_of_them() {
        for keys in ["\r", "\x1b", "\x03", " \x1b"] {
            let mut session = at_the_build_folders();

            session.types(keys);

            session.was_cancelled();
            assert!(!session.screen().contains(QUESTION), "{}", session.screen());
            assert_eq!(are_there(&session), [true, true]);
        }
    }

    #[test]
    fn space_chooses_one_build_folder_and_only_that_one_is_removed() {
        for (keys, left) in [(" \r", [false, true]), ("\x1b[B \r", [true, false])] {
            let mut session = at_the_build_folders();
            session.types(keys);
            session.shows(QUESTION);
            assert_eq!(are_there(&session), [true, true]);

            session.types("y\r");

            let result = session.ends();
            assert_eq!(result, "Ok(ExitCode(unix_exit_status(0)))");
            assert_eq!(are_there(&session), left, "{}", session.screen());
            assert!(session.kept_the_files());
        }
    }

    #[test]
    fn a_no_or_an_end_of_input_keeps_the_chosen_build_folder() {
        for keys in ["n\r", "\r", "\x04", "y\x04"] {
            let mut session = at_the_build_folders();
            session.types(" \r");
            session.shows(QUESTION);

            session.types(keys);

            session.was_cancelled();
            assert_eq!(are_there(&session), [true, true]);
            assert!(!session.fake.home.join("Library/Logs").exists());
        }
    }

    /// A list of build folders on a terminal, and how many of them should be on a page.
    struct Case<'a> {
        size: [usize; 2],
        parent: &'a str,
        count: usize,
        page: usize,
    }

    impl Case<'_> {
        /// A session that looks for the projects 0, 1 and so on.
        fn start(&self) -> Session {
            let fake = Fake::new();
            for number in 0..self.count {
                let project = format!("code/{}/project-{number:02}", self.parent);
                fake.file(&format!("{project}/Cargo.toml"), 1);
                fake.file(&format!("{project}/target/CACHEDIR.TAG"), 1);
            }
            searching(fake, self.size)
        }

        /// The page that the cursor is on.
        fn entries(&self, cursor: usize, chosen: &[usize]) -> Vec<String> {
            let first = cursor / self.page * self.page;
            let entry = |number| {
                let cursor = [' ', '>'][usize::from(number == cursor)];
                let mark = [' ', 'x'][usize::from(chosen.contains(&number))];
                let folder = format!("{}/project-{number:02}/target", self.parent);
                format!("{cursor} [{mark}] {folder}, at least 4 KB, last changed today")
            };
            let end = self.count.min(first + self.page);
            (first..end).map(entry).collect()
        }

        /// Waits until this page is on the screen, whole, and nothing of a list above it.
        #[track_caller]
        fn shows(&self, session: &Session, cursor: usize, chosen: &[usize]) {
            let expected = self.entries(cursor, chosen);
            let model = || Model::of(&session.screen(), self.size);
            let is_right = |model: &Model| {
                let entries = model.entries(LIST);
                // Each project stands once in the list that was printed before.
                let is_once = |number| model.count(&format!("project-{number:02}/target")) <= 2;
                entries.as_ref() == Some(&expected) && (0..self.count).all(is_once)
            };
            let seen = wait_until(|| is_right(&model()));
            assert!(seen, "{expected:#?} was not shown:\n{:#?}", model().rows);
            // As in `Session::shows`.
            thread::sleep(Duration::from_millis(100));
        }
    }

    // What scrolls out of the screen, or is not counted, stays there with an old mark. And
    // nobody should choose what cannot be seen.
    fn a_choice_is_seen(case: &Case<'_>) {
        let mut session = case.start();
        let next_page = if case.count > case.page { case.page } else { 0 };
        case.shows(&session, 0, &[]);
        for (key, cursor, chosen) in [
            (" ", 0, &[0][..]),
            ("\x1b[B", 1, &[0]),
            (" ", 1, &[0, 1]),
            ("\x1b[A", 0, &[0, 1]),
            ("\x1b[C", next_page, &[0, 1]),
            ("\x1b[D", 0, &[0, 1]),
        ] {
            session.types(key);
            case.shows(&session, cursor, chosen);
        }

        session.types("\r");
        session.shows(QUESTION);

        let screen = session.screen();
        let model = Model::of(&screen, case.size);
        assert_eq!([LIST, "[x]"].map(|part| model.count(part)), [0, 0]);
        let screen = without_codes(&screen);
        let (_, plan) = screen.split_once("Will delete for good").unwrap();
        for number in 0..case.count {
            let is_planned = plan.contains(&format!("project-{number:02}/target\r\n"));
            assert_eq!(is_planned, number < 2, "{number}:\n{plan}");
        }
        session.types("\r");
        session.was_cancelled();
    }

    #[test]
    fn long_paths_stay_on_the_screen_with_their_marks() {
        for (count, page) in [(2, 2), (12, 10), (30, 10)] {
            a_choice_is_seen(&Case {
                size: USUAL,
                parent: &"a-long-name".repeat(5),
                count,
                page,
            });
        }
    }

    #[test]
    fn short_paths_on_several_pages_stay_on_the_screen_with_their_marks() {
        for (count, page) in [(22, 22), (23, 21), (50, 21)] {
            a_choice_is_seen(&Case {
                size: USUAL,
                parent: "app",
                count,
                page,
            });
        }
    }

    // On the last one a single entry fills the screen.
    #[test]
    fn a_list_fits_terminals_of_other_sizes() {
        for (size, page) in [([50, 80], 23), ([40, 100], 19), ([10, 40], 1)] {
            a_choice_is_seen(&Case {
                size,
                parent: &"a-long-name".repeat(5),
                count: 30,
                page,
            });
        }
    }

    // An entry would be chosen unseen. With one or two rows the list even panics.
    #[test]
    fn a_terminal_too_small_for_an_entry_chooses_nothing() {
        for size in [[1, 80], [2, 80], [9, 40], [24, 1]] {
            let case = Case {
                size,
                parent: &"a-long-name".repeat(5),
                count: 2,
                page: 1,
            };
            let mut session = case.start();

            let result = session.ends();

            // Nothing was asked, so there is no answer that could not be read.
            assert!(result.contains("Err(TooSmall)"), "{size:?}: {result}");
            let kept = ["00", "01"].map(|number| {
                let project = format!("code/{}/project-{number}", case.parent);
                let built = session.fake.home.join(project).join("target/CACHEDIR.TAG");
                built.exists()
            });
            assert_eq!(kept, [true, true]);
            assert!(!session.fake.home.join("Library/Logs").exists());
        }
    }
}
