//! Keeps the log of removals: one JSON object on each line.

use std::cell::Cell;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use desilt_core::clean::{Outcome, Status};
use desilt_core::guard::Refusal;
use desilt_core::plan::{Operation, Step};
use desilt_core::ports::{Journal, PortError};
use desilt_core::survey::Hold;
use serde_json::{Value, json};

const FILE_NAME: &str = "operations.jsonl";

/// The log in one folder. Each event is one line, added at the end in one write, so that two
/// runs at once do not mix their lines. A line that was cut, as a full disk does, is left to
/// stand alone.
pub struct FileJournal {
    file: File,
    /// Whether the log may end inside a line, so that the next one needs a break first.
    cut: Cell<bool>,
}

impl FileJournal {
    /// Opens the log in `folder`. Both are made when they are missing, the log readable by the
    /// user alone. Anything but a regular file in the place of the log is refused, a link
    /// too. The folder may be a link.
    pub fn open(folder: &Path) -> Result<FileJournal, PortError> {
        let path = folder.join(FILE_NAME);
        let unusable = |error: io::Error| {
            let path = path.display();
            PortError::Other(format!("cannot open the log `{path}`: {error}"))
        };
        fs::create_dir_all(folder).map_err(unusable)?;
        let file = OpenOptions::new()
            // To see how it ends.
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            // A link could lead the log into any file of the user. A FIFO would be waited
            // for, for ever.
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(unusable)?;
        let cut = Cell::new(ends_inside_a_line(&file).map_err(unusable)?);
        Ok(FileJournal { file, cut })
    }

    fn append(&self, event: &Value) -> io::Result<()> {
        let start = if self.cut.get() { "\n" } else { "" };
        let line = format!("{start}{event}\n");
        let written = (&self.file).write_all(line.as_bytes());
        // A write that failed may have left a part of the line.
        self.cut.set(written.is_err());
        written
    }
}

/// Whether `file` ends in something else than a line break. Fails unless it is a regular
/// file.
fn ends_inside_a_line(file: &File) -> io::Result<bool> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("it is not a regular file"));
    }
    let Some(last) = metadata.len().checked_sub(1) else {
        return Ok(false);
    };
    let mut byte = [0];
    file.read_exact_at(&mut byte, last)?;
    Ok(byte != *b"\n")
}

impl Journal for FileJournal {
    fn started(&self, step: &Step) -> Result<(), PortError> {
        let event = json!({
            "at": unix_seconds(),
            "event": "started",
            "rule": step.rule_id().0,
            // A path that is not UTF-8 is written as well as it can be.
            "path": step.target.as_path().to_string_lossy(),
            "operation": operation(&step.operation),
            "at_least": step.expected.map(|expected| expected.at_least.0),
        });
        let written = self.append(&event);
        written.map_err(|error| {
            let text = "cannot write the log, so nothing was removed";
            PortError::Other(format!("{text}: {error}"))
        })
    }

    fn finished(&self, outcome: &Outcome) {
        let (status, reason) = match &outcome.status {
            Status::Done => ("done", None),
            Status::Skipped(hold) => ("skipped", Some(reason(hold))),
            Status::Failed(error) => ("failed", Some(error.to_string())),
        };
        let mut event = json!({
            "at": unix_seconds(),
            "event": "finished",
            "rule": outcome.rule.0,
            "path": outcome.target.as_path().to_string_lossy(),
            "status": status,
        });
        if let Some(reason) = reason {
            event["reason"] = reason.into();
        }
        if let Some(moved_to) = &outcome.moved_to {
            event["moved_to"] = moved_to.to_string_lossy().into();
        }
        // The removal is over, and nothing can be undone: there is nobody to tell.
        let _ = self.append(&event);
    }
}

/// `None` when the clock is set before 1970.
fn unix_seconds() -> Option<u64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.ok().map(|since| since.as_secs())
}

fn operation(operation: &Operation) -> String {
    match operation {
        Operation::Trash => "trash".to_owned(),
        Operation::Delete => "delete".to_owned(),
        Operation::Command(command) => {
            format!("{} {}", command.program, command.args.join(" "))
        }
    }
}

/// Why a step was skipped. It starts with the word that `scan --json` has for the hold.
fn reason(hold: &Hold) -> String {
    match hold {
        Hold::AppRunning => "app_running".to_owned(),
        Hold::InUse => "in_use".to_owned(),
        Hold::Refused(refusal) => format!("refused: {}", refused(*refusal)),
        Hold::Unreadable(error) => format!("unreadable: {error}"),
        Hold::Overlaps(rule) => format!("overlaps: {}", rule.0),
        Hold::PrecheckFailed(_) => "precheck_failed".to_owned(),
        Hold::NotVerified => "not_verified".to_owned(),
        Hold::ToolMissing(tool) => format!("tool_missing: {tool}"),
        Hold::ToolFailed(tool, error) => format!("tool_failed: {tool}: {error}"),
        Hold::NoMark => "no_mark".to_owned(),
        Hold::Foreign(name) => format!("foreign_entry: {name}"),
        Hold::NoRecord => "no_record".to_owned(),
        Hold::OtherRecord => "record_of_another_tool".to_owned(),
        Hold::SeveralRecords => "records_of_several_tools".to_owned(),
        Hold::SeenByGit => "seen_by_git".to_owned(),
        Hold::GitUnknown(error) => format!("git_unknown: {error}"),
        Hold::ProjectInUse => "project_in_use".to_owned(),
        Hold::UseUnknown(error) => format!("use_unknown: {error}"),
        Hold::WayBackChanged => "way_back_changed".to_owned(),
    }
}

fn refused(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::NotPlainPath => "not_plain_path",
        Refusal::OutsideHome => "outside_home",
        Refusal::Protected => "protected",
        Refusal::NotACacheFolder => "not_a_cache_folder",
        Refusal::OutsideProjects => "outside_projects",
        Refusal::InACache => "in_a_cache",
        Refusal::Symlink => "symlink",
        Refusal::OtherVolume => "other_volume",
        Refusal::NotOwned => "not_owned",
        Refusal::ContainsRepository => "contains_repository",
        Refusal::ChangedSinceScan => "changed_since_scan",
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use std::cell::Cell;
    use std::fs::File;

    use desilt_core::clean::{Outcome, Status};
    use desilt_core::guard::Refusal;
    use desilt_core::plan::{Plan, Removal, Step};
    use desilt_core::ports::{Journal, PortError};
    use desilt_core::rule::Precheck;
    use desilt_core::rule::RuleId;
    use desilt_core::survey::Hold;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::FileJournal;
    use crate::homes::Home;

    /// A temporary folder, and the folder for a log inside it, which does not exist yet.
    fn folder() -> (TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let logs = temp.path().join("Logs/desilt");
        (temp, logs)
    }

    fn lines(logs: &Path) -> Vec<Value> {
        let text = fs::read_to_string(logs.join("operations.jsonl")).unwrap();
        assert!(text.ends_with('\n'));
        let parse = |line: &str| serde_json::from_str(line).unwrap();
        text.lines().map(parse).collect()
    }

    fn outcome(step: &Step, status: Status) -> Outcome {
        Outcome {
            rule: step.rule_id().clone(),
            target: step.target.clone(),
            status,
            moved_to: None,
        }
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// The line without `at`, which has to lie between `since` and now.
    fn without_time(mut line: Value, since: u64) -> Value {
        let at = line.as_object_mut().unwrap().remove("at").unwrap();
        let at = at.as_u64().unwrap();
        assert!((since..=now()).contains(&at), "{at}");
        line
    }

    #[test]
    fn writes_one_json_line_per_event() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        let journal = FileJournal::open(&logs).unwrap();
        let statuses = [
            Status::Done,
            Status::Skipped(Hold::Refused(Refusal::ChangedSinceScan)),
            Status::Failed(PortError::Other("`pnpm` failed: no".to_owned())),
        ];
        let since = now();

        for (step, status) in plan.steps().iter().zip(statuses) {
            journal.started(step).unwrap();
            journal.finished(&outcome(step, status));
        }

        let written: Vec<Value> = lines(&logs)
            .into_iter()
            .map(|line| without_time(line, since))
            .collect();
        assert_eq!(written, expected_lines(&home, &plan));
    }

    /// The lines of the three steps as `writes_one_json_line_per_event` ends them, without
    /// their times.
    fn expected_lines(home: &Home, plan: &Plan) -> [Value; 6] {
        let path = |below: &str| home.path(below).to_str().unwrap().to_owned();
        let trashed = path("Library/Caches/Test");
        let npm = path(".npm/_cacache");
        let pnpm = path("Library/pnpm/store");
        let size = |step: usize| plan.steps()[step].expected.unwrap().at_least.0;
        assert!(size(0) > 0);
        [
            json!({"event": "started", "rule": "test-cache", "path": trashed,
                "operation": "trash", "at_least": size(0)}),
            json!({"event": "finished", "rule": "test-cache", "path": trashed,
                "status": "done"}),
            json!({"event": "started", "rule": "npm-cache", "path": npm,
                "operation": "npm cache clean --force", "at_least": size(1)}),
            json!({"event": "finished", "rule": "npm-cache", "path": npm,
                "status": "skipped", "reason": "refused: changed_since_scan"}),
            json!({"event": "started", "rule": "pnpm-store", "path": pnpm,
                "operation": "pnpm store prune", "at_least": null}),
            json!({"event": "finished", "rule": "pnpm-store", "path": pnpm,
                "status": "failed", "reason": "`pnpm` failed: no"}),
        ]
    }

    // Twenty of them can be called `node_modules` there.
    #[test]
    fn says_where_in_the_trash_a_folder_lies_when_it_is_known() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        let journal = FileJournal::open(&logs).unwrap();
        let mut moved = outcome(&plan.steps()[0], Status::Done);
        journal.finished(&moved);
        moved.moved_to = Some(home.path(".Trash/target 18.22.31"));
        journal.finished(&moved);

        let [unknown, known] = &lines(&logs)[..] else {
            panic!("not two lines");
        };

        assert_eq!(unknown.get("moved_to"), None);
        let there = home.path(".Trash/target 18.22.31");
        assert_eq!(known["moved_to"], there.to_str().unwrap());
        assert_eq!(known["path"], unknown["path"]);
    }

    #[test]
    fn tells_every_hold_from_the_others() {
        let id = || RuleId("other".to_owned());
        let tool = || "uv".to_owned();
        let holds = [
            Hold::AppRunning,
            Hold::Refused(Refusal::NotPlainPath),
            Hold::Refused(Refusal::OutsideHome),
            Hold::Refused(Refusal::Protected),
            Hold::Refused(Refusal::NotACacheFolder),
            Hold::Refused(Refusal::Symlink),
            Hold::Refused(Refusal::OtherVolume),
            Hold::Refused(Refusal::NotOwned),
            Hold::Refused(Refusal::ContainsRepository),
            Hold::Refused(Refusal::ChangedSinceScan),
            Hold::Refused(Refusal::OutsideProjects),
            Hold::Unreadable(PortError::Denied),
            Hold::Overlaps(id()),
            Hold::ToolMissing(tool()),
            Hold::ToolFailed(tool(), PortError::Denied),
            Hold::PrecheckFailed(Precheck::UvLinkModeNotSymlink),
            Hold::NotVerified,
            Hold::InUse,
            Hold::UseUnknown(PortError::Denied),
        ];
        let mut reasons: Vec<String> = holds.iter().map(super::reason).collect();
        assert_eq!(reasons[10], "refused: outside_projects");
        assert_eq!(reasons[11], "unreadable: permission denied");
        assert_eq!(reasons[12], "overlaps: other");
        assert_eq!(reasons[14], "tool_failed: uv: permission denied");
        assert_eq!(reasons[18], "use_unknown: permission denied");
        for check in [Precheck::NoGoFuzzInputs, Precheck::Pnpm12_23OrLater] {
            let failed = Hold::PrecheckFailed(check);
            assert_eq!(super::reason(&failed), "precheck_failed");
        }
        reasons.extend(of_a_build_folder().map(|(_, reason)| reason.to_owned()));
        reasons.sort();
        reasons.dedup();
        assert_eq!(reasons.len(), holds.len() + of_a_build_folder().len());
    }

    /// The holds that only a build folder in a project has.
    fn of_a_build_folder() -> [(Hold, &'static str); 10] {
        [
            (Hold::Refused(Refusal::InACache), "refused: in_a_cache"),
            (Hold::NoMark, "no_mark"),
            (
                Hold::Foreign("samples".to_owned()),
                "foreign_entry: samples",
            ),
            (Hold::NoRecord, "no_record"),
            (Hold::OtherRecord, "record_of_another_tool"),
            (Hold::SeveralRecords, "records_of_several_tools"),
            (Hold::SeenByGit, "seen_by_git"),
            (
                Hold::GitUnknown(PortError::Denied),
                "git_unknown: permission denied",
            ),
            (Hold::ProjectInUse, "project_in_use"),
            (Hold::WayBackChanged, "way_back_changed"),
        ]
    }

    #[test]
    fn says_why_a_build_folder_was_held() {
        for (hold, expected) in of_a_build_folder() {
            assert_eq!(super::reason(&hold), expected);
        }
    }

    #[test]
    fn appends_to_an_existing_log() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("operations.jsonl"), "{\"kept\":true}\n").unwrap();

        for _ in 0..2 {
            let journal = FileJournal::open(&logs).unwrap();
            journal.started(&plan.steps()[0]).unwrap();
        }

        let written = lines(&logs);
        assert_eq!(written.len(), 3);
        assert_eq!(written[0], json!({"kept": true}));
    }

    #[test]
    fn creates_a_log_that_only_the_user_can_read() {
        let (_temp, logs) = folder();

        FileJournal::open(&logs).unwrap();

        let file = fs::metadata(logs.join("operations.jsonl")).unwrap();
        assert_eq!(file.mode() & 0o777, 0o600);
    }

    // To a file that is there, and to one that would be made through it.
    #[test]
    fn does_not_follow_a_link_in_the_place_of_the_log() {
        let temp = tempfile::tempdir().unwrap();
        let other = temp.path().join("other");
        fs::write(&other, "kept").unwrap();
        for target in ["other", "missing"] {
            let logs = temp.path().join(format!("logs-to-{target}"));
            fs::create_dir(&logs).unwrap();
            symlink(temp.path().join(target), logs.join("operations.jsonl")).unwrap();

            let opened = FileJournal::open(&logs);

            assert!(opened.is_err(), "{target}");
        }
        assert_eq!(fs::read_to_string(other).unwrap(), "kept");
        assert!(!temp.path().join("missing").exists());
    }

    fn set_mode(folder: &Path, mode: u32) {
        fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn opening_fails_when_the_folder_is_read_only() {
        let (_temp, logs) = folder();
        fs::create_dir_all(&logs).unwrap();
        set_mode(&logs, 0o500);

        let opened = FileJournal::open(&logs);
        let below = FileJournal::open(&logs.join("new"));

        set_mode(&logs, 0o700);
        for opened in [opened, below] {
            let message = opened.err().unwrap().to_string();
            assert!(message.contains("cannot open the log"), "{message}");
        }
    }

    // Each writer has a handle of its own, as two runs at once would.
    #[test]
    fn two_writers_of_one_log_do_not_mix_lines() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        let journals = [(); 2].map(|()| FileJournal::open(&logs).unwrap());
        let status = Status::Failed(PortError::Other("x".repeat(10_000)));
        let outcomes = [(); 2].map(|()| outcome(&plan.steps()[0], status.clone()));

        thread::scope(|scope| {
            for (journal, outcome) in journals.into_iter().zip(outcomes) {
                scope.spawn(move || (0..200).for_each(|_| journal.finished(&outcome)));
            }
        });

        assert_eq!(lines(&logs).len(), 400);
    }

    /// A log whose file can only be read, so that no line can be written.
    fn unwritable(file: &Path) -> FileJournal {
        FileJournal {
            file: File::open(file).unwrap(),
            cut: Cell::new(false),
        }
    }

    // Nothing is removed when the line cannot be written, so this has to say so.
    #[test]
    fn says_when_a_step_cannot_be_logged() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (temp, _logs) = folder();
        let file = temp.path().join("log");
        fs::write(&file, "").unwrap();
        let journal = unwritable(&file);

        let started = journal.started(&plan.steps()[0]);
        journal.finished(&outcome(&plan.steps()[0], Status::Done));

        let message = started.unwrap_err().to_string();
        let said = "cannot write the log, so nothing was removed: ";
        assert!(message.starts_with(said), "{message}");
        assert_eq!(fs::read_to_string(file).unwrap(), "");
    }

    /// The lines of the log, as they are.
    fn raw_lines(logs: &Path) -> Vec<String> {
        let text = fs::read_to_string(logs.join("operations.jsonl")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn starts_a_new_line_after_one_that_was_cut() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("operations.jsonl"), "{\"at\":1,\"ev").unwrap();
        let journal = FileJournal::open(&logs).unwrap();

        journal.started(&plan.steps()[0]).unwrap();
        journal.started(&plan.steps()[0]).unwrap();

        let written = raw_lines(&logs);
        assert_eq!(written.len(), 3, "{written:?}");
        assert_eq!(written[0], "{\"at\":1,\"ev");
        for line in &written[1..] {
            serde_json::from_str::<Value>(line).unwrap();
        }
    }

    // A write that failed may have left a part of its line.
    #[test]
    fn starts_a_new_line_after_a_write_that_failed() {
        let home = Home::new();
        let plan = home.plan(Removal::Trash);
        let (_temp, logs) = folder();
        fs::create_dir_all(&logs).unwrap();
        let file = logs.join("operations.jsonl");
        fs::write(&file, "part").unwrap();
        let mut journal = unwritable(&file);
        journal.started(&plan.steps()[0]).unwrap_err();
        journal.file = File::options().append(true).open(&file).unwrap();

        journal.started(&plan.steps()[0]).unwrap();
        journal.started(&plan.steps()[0]).unwrap();

        let written = raw_lines(&logs);
        assert_eq!(written.len(), 3, "{written:?}");
        assert_eq!(written[0], "part");
    }

    #[expect(clippy::disallowed_methods, reason = "a test makes its own FIFO")]
    fn make_fifo(path: &Path) {
        let made = Command::new("/usr/bin/mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    }

    // Opening one for writing waits for a reader, for ever.
    #[test]
    fn refuses_a_fifo_in_the_place_of_the_log_at_once() {
        let (_temp, logs) = folder();
        fs::create_dir_all(&logs).unwrap();
        make_fifo(&logs.join("operations.jsonl"));
        let (sender, opened) = mpsc::channel();
        thread::spawn(move || sender.send(FileJournal::open(&logs).map(drop)));

        let opened = opened.recv_timeout(Duration::from_secs(5));

        let message = opened.expect("still waiting").unwrap_err().to_string();
        assert!(message.contains("not a regular file"), "{message}");
    }

    // A folder for logs that is kept elsewhere stays usable.
    #[test]
    fn opens_the_log_in_a_linked_folder() {
        let (temp, _logs) = folder();
        let real = temp.path().join("real");
        fs::create_dir(&real).unwrap();
        symlink(&real, temp.path().join("linked")).unwrap();

        FileJournal::open(&temp.path().join("linked")).unwrap();

        assert!(real.join("operations.jsonl").is_file());
    }
}
