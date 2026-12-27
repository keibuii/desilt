//! Runs the tools that own a cache. The only place that starts programs.
//!
//! A tool is asked inside a sandbox that keeps it from changing anything. To clean, it is run
//! without one.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use desilt_core::guard::ClearedPath;
use desilt_core::ports::{PortError, ToolRunner};
use desilt_core::rule::{OwnerCommand, is_cleaning_command};

use crate::macos::paths::leads_to_cleared;
use crate::macos::{port_error, process};

mod errors;
mod questions;

use errors::{ErrorEnd, error_line};
pub(crate) use questions::Question;

/// Programs that only forward to Apple's developer tools. Without those, running one opens a
/// dialog that offers to install them.
const FORWARDERS: &[&str] = &[GIT_FORWARDER, "/usr/bin/pip3"];
const GIT_FORWARDER: &str = "/usr/bin/git";
/// Prints where the developer tools are, and succeeds only when they are installed.
const XCODE_SELECT: &str = "/usr/bin/xcode-select";
const XCODE_SELECT_LIMIT: Duration = Duration::from_secs(2);

/// Runs a program under rules that macOS itself enforces on it and on everything it starts.
/// Apple calls it deprecated, but still ships it.
const SANDBOX: &str = "/usr/bin/sandbox-exec";
/// What a tool that is asked may not do: write a file or use the network. `pnpm` would write one
/// to choose its store, and `npm` would create its cache folder. Nor may it have another process
/// act for it: open an application, send it an event, change a setting, or bring up the dialog
/// that installs the developer tools, which a shim can reach by way of `/usr/bin/pip3`.
///
/// Folders may be opened for writing, because `pip3` does not answer when `access(W_OK)` on its
/// folder fails. That creates and removes nothing in them, which stays refused.
const PROFILE: &str = concat!(
    "(version 1)(allow default)",
    "(deny file-write*)",
    r#"(allow file-write* (literal "/dev/null"))"#,
    "(allow file-write-data (vnode-type DIRECTORY))",
    "(deny network*)",
    "(deny lsopen)",
    "(deny appleevent-send)",
    "(deny user-preference-write)",
    r#"(deny mach-lookup (global-name "com.apple.dt.CommandLineTools.installondemand"))"#,
);

/// Keep a tool that is asked a question from trying to write files or to download anything,
/// which the sandbox would refuse, and the tool might then fail. A tool that cleans gets them
/// too, so that both times it speaks of the same cache. The Go ones also keep the user's own
/// flags from widening what a cleaning command removes.
const QUIET: &[(&str, &str)] = &[
    // `npm` writes a log file on every run, and removes old ones.
    ("npm_config_logs_dir", "/dev/null"),
    ("npm_config_update_notifier", "false"),
    ("PYTHONDONTWRITEBYTECODE", "1"),
    // `pnpm` would download the version that a `package.json` asks for.
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("pnpm_config_pm_on_fail", "ignore"),
    // `go` takes flags such as `-modcache` from `GOFLAGS`, from its settings file, which
    // `GOENV` turns off, and from `$GOROOT/go.env`, which it reads while `GOFLAGS` is empty.
    // `-n=false` is the default of a flag that every command asked or run here accepts.
    ("GOENV", "off"),
    ("GOFLAGS", "-n=false"),
    // `go` would download the version that a `go.mod` or `go.work` asks for.
    ("GOTOOLCHAIN", "local"),
    ("GOWORK", "off"),
    // Once a day `go` may start a copy of itself that outlives the command and uses the
    // network. The variable is internal: `2` means "do nothing" in
    // `golang.org/x/telemetry/start.go`.
    ("GO_TELEMETRY_CHILD", "2"),
];

const OUTPUT_LIMIT: usize = 64 * 1024;
/// How long a tool may take to clean its cache.
const CLEAN_LIMIT: Duration = Duration::from_secs(600);
/// How often to look whether a tool has exited.
const POLL: Duration = Duration::from_millis(5);

/// Where programs are looked for, and the home they are run in.
#[derive(Clone)]
pub struct Tools {
    pub home: PathBuf,
    pub search_path: OsString,
}

impl Tools {
    /// The file to run for `program`: itself when it is absolute, else the first one in the
    /// absolute folders of the search path. Links are not resolved, because shims look at their
    /// own name.
    pub fn resolve(&self, program: &str) -> Result<PathBuf, PortError> {
        self.find(program, Path::new(XCODE_SELECT))
    }

    fn find(&self, program: &str, xcode_select: &Path) -> Result<PathBuf, PortError> {
        let candidates: Vec<PathBuf> = if Path::new(program).is_absolute() {
            vec![PathBuf::from(program)]
        } else {
            let folders = self.search_folders();
            folders.map(|folder| folder.join(program)).collect()
        };
        candidates
            .into_iter()
            .find(|file| is_executable(file) && !opens_a_dialog(file, xcode_select))
            .ok_or_else(|| PortError::ToolMissing(program.to_owned()))
    }

    /// A relative folder would depend on where this program was started.
    fn search_folders(&self) -> impl Iterator<Item = PathBuf> {
        std::env::split_paths(&self.search_path).filter(|folder| folder.is_absolute())
    }

    /// Everything `command` prints, when it exits with success within `limit`. Whatever it
    /// left running in its process group is killed. A process that starts a session of its own
    /// survives, still inside the sandbox.
    ///
    /// For questions only: the program runs where it cannot write a file or use the network, so a
    /// command that has to change something needs a function of its own. When the sandbox is
    /// missing or fails, this is an error. The program never runs without it.
    pub fn capture(&self, command: &OwnerCommand, limit: Duration) -> Result<String, PortError> {
        self.capture_in(command, limit, Path::new(SANDBOX))
    }

    fn capture_in(
        &self,
        command: &OwnerCommand,
        limit: Duration,
        sandbox: &Path,
    ) -> Result<String, PortError> {
        let program = &command.program;
        let child = self.start(command, sandbox)?;
        let (status, output) = finish(child, program, limit, OUTPUT_LIMIT)?;
        if !status.success() {
            let reason = format!(
                "{status}; it was asked where it may not write or connect, which some older \
                 versions need"
            );
            return Err(failure(program, reason));
        }
        String::from_utf8(output).map_err(|_| failure(program, "the output is not UTF-8"))
    }

    /// Starts `command` in home, inside `sandbox`, as the leader of its own process group.
    fn start(&self, command: &OwnerCommand, sandbox: &Path) -> Result<Child, PortError> {
        let program = &command.program;
        let mut run = self.sandboxed(program, &self.resolve(program)?, sandbox)?;
        run.args(&command.args);
        start_asked(run, program, Stdio::null())
    }

    /// `file`, found for `program`, inside `sandbox` and set up to be asked. Its arguments are yet
    /// to be added.
    #[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
    fn sandboxed(&self, program: &str, file: &Path, sandbox: &Path) -> Result<Command, PortError> {
        let mut sandboxed = Command::new(sandbox);
        sandboxed.args(["-p", PROFILE]).arg(file);
        self.set_up(&mut sandboxed, program)?;
        Ok(sandboxed)
    }

    /// What a tool gets whether it is asked or cleans: home as its folder and as `HOME`, the
    /// search path, the [`QUIET`] variables and nothing to read.
    fn set_up(&self, run: &mut Command, program: &str) -> Result<(), PortError> {
        let path =
            std::env::join_paths(self.search_folders()).map_err(|error| failure(program, error))?;
        // A config file in the current folder could change the answer.
        run.current_dir(&self.home)
            .env("HOME", &self.home)
            .env("PATH", path)
            .envs(QUIET.iter().copied())
            .stdin(Stdio::null());
        Ok(())
    }
}

/// Lets a tool clean: it may write, so it runs without the sandbox. It stays in the process
/// group of this program, so that Ctrl-C in the terminal stops both.
impl ToolRunner for Tools {
    fn run(&self, command: &OwnerCommand, target: ClearedPath) -> Result<(), PortError> {
        // Before the program is even looked for.
        if !is_cleaning_command(command) {
            let reason = "it is not a command that cleans a cache, so it was not run";
            return Err(failure(&command.program, reason));
        }
        self.clean(command, target, CLEAN_LIMIT)
    }
}

impl Tools {
    /// Runs `command`, which [`ToolRunner::run`] has found to be one that cleans.
    fn clean(
        &self,
        command: &OwnerCommand,
        target: ClearedPath,
        limit: Duration,
    ) -> Result<(), PortError> {
        let program = &command.program;
        let child = self.start_cleaning(command, &target)?;
        let (status, errors) = wait_for_cleaning(child, program, limit)?;
        if status.success() {
            return Ok(());
        }
        let reason = error_line(&errors).unwrap_or_else(|| status.to_string());
        Err(failed_after_running(program, reason))
    }

    #[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
    fn start_cleaning(
        &self,
        command: &OwnerCommand,
        target: &ClearedPath,
    ) -> Result<Child, PortError> {
        let program = &command.program;
        let mut tool = Command::new(self.resolve(program)?);
        tool.args(&command.args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        self.set_up(&mut tool, program)?;
        // Last, so that as little as possible can change before the tool starts.
        if !leads_to_cleared(target).map_err(port_error)? {
            let text = "the folder was replaced after it was checked, so nothing was cleaned";
            return Err(PortError::Other(text.to_owned()));
        }
        spawn(&mut tool).map_err(|error| failure(program, error))
    }
}

/// Waits at most `limit` for `child` to exit, and returns how it did and the end of what it
/// wrote to stderr. A child that takes longer is killed, itself alone. It is reaped in any case.
fn wait_for_cleaning(
    mut child: Child,
    program: &str,
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>), PortError> {
    let waited = ErrorEnd::follow(child.stderr.take())
        .and_then(|errors| Ok((exit_within(&mut child, limit)?, errors)));
    match waited {
        Ok((Some(status), errors)) => Ok((status, errors.take())),
        Ok((None, _)) => {
            stop(child);
            Err(PortError::TimedOut(program.to_owned()))
        }
        Err(error) => {
            stop(child);
            Err(failed_after_running(program, error))
        }
    }
}

/// How `child` exited, or `None` when it still runs after `limit`.
fn exit_within(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    loop {
        let status = child.try_wait()?;
        if status.is_some() || start.elapsed() >= limit {
            return Ok(status);
        }
        thread::sleep(POLL);
    }
}

/// Kills and reaps a child that leads no process group, so no group is signalled.
fn stop(mut child: Child) {
    // Both fail only when it is gone already.
    let _ = child.kill();
    let _ = child.wait();
}

/// Whether `file` is a regular file, or leads to one, that may be executed.
fn is_executable(file: &Path) -> bool {
    fs::metadata(file)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Whether running `file` would offer to install the developer tools.
fn opens_a_dialog(file: &Path, xcode_select: &Path) -> bool {
    leads_to_any(file, FORWARDERS) && developer_tools(xcode_select).is_none()
}

/// Whether `file` is one of `programs` or a link to one.
fn leads_to_any(file: &Path, programs: &[&str]) -> bool {
    let real = fs::canonicalize(file);
    real.is_ok_and(|real| programs.iter().any(|&program| real == Path::new(program)))
}

/// What `xcode_select` prints when it says in time that they are installed.
#[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
fn developer_tools(xcode_select: &Path) -> Option<Vec<u8>> {
    let mut ask = Command::new(xcode_select);
    ask.arg("-p")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let (status, printed) = finish(
        spawn(&mut ask).ok()?,
        "xcode-select",
        XCODE_SELECT_LIMIT,
        OUTPUT_LIMIT,
    )
    .ok()?;
    status.success().then_some(printed)
}

/// Starts what [`Tools::sandboxed`] made, as the leader of its own process group.
fn start_asked(mut run: Command, program: &str, stderr: Stdio) -> Result<Child, PortError> {
    run.stdout(Stdio::piped()).stderr(stderr).process_group(0);
    spawn(&mut run).map_err(|error| failure(program, format!("its sandbox did not start: {error}")))
}

/// Starts one program at a time. On macOS a program that another thread starts meanwhile can
/// inherit the pipes of this one, and then they stay open until it ends as well.
fn spawn(program: &mut Command) -> io::Result<Child> {
    static STARTING: Mutex<()> = Mutex::new(());
    let _alone = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    program.spawn()
}

/// Waits at most `limit` for `child`, which must lead a process group of its own, and returns how
/// it exited and what it printed, at most `most` bytes. In every case it and its group are
/// killed, and it is reaped.
fn finish(
    child: Child,
    program: &str,
    limit: Duration,
    most: usize,
) -> Result<(ExitStatus, Vec<u8>), PortError> {
    finish_with(child, program, |child| listen(child, program, limit, most))
}

/// Lets `listen` hear `child`, which must lead a process group of its own, and returns how it
/// exited and what was heard. In every case it and its group are killed, and it is reaped.
fn finish_with<T>(
    mut child: Child,
    program: &str,
    listen: impl FnOnce(&mut Child) -> Result<T, PortError>,
) -> Result<(ExitStatus, T), PortError> {
    let answer = listen(&mut child);
    // Before `wait` reaps the child: until then its id, which names the group, is not reused.
    process::kill_group(child.id());
    // It may have left the group, and `wait` has no limit. This fails only when it is gone.
    let _ = child.kill();
    // The signal misses a process that the child is just starting. Once the child is dead it
    // starts no more, and what it started is in the group.
    if is_dead_and_unreaped(&child) {
        process::kill_group(child.id());
    }
    let status = child.wait();
    let output = answer?;
    let status = status.map_err(|error| failure(program, error))?;
    Ok((status, output))
}

/// Waits for `child`, which was killed, to be dead, and says whether its id is still its own. Where
/// `SIGCHLD` is ignored, macOS reaps a child by itself, and the id may name another by now.
fn is_dead_and_unreaped(child: &Child) -> bool {
    loop {
        match process::has_exited(child.id()) {
            Ok(false) => thread::sleep(POLL),
            Ok(true) => return true,
            Err(_) => return false,
        }
    }
}

/// Reads what `child` prints and waits for it to exit, both within `limit`. It does not reap.
fn listen(
    child: &mut Child,
    program: &str,
    limit: Duration,
    most: usize,
) -> Result<Vec<u8>, PortError> {
    let start = Instant::now();
    let too_late = || PortError::TimedOut(program.to_owned());
    // One byte more than the limit, to tell that there was more.
    let reading = read_in_background(child.stdout.take(), most as u64 + 1)
        .map_err(|error| failure(program, error))?;
    let output = reading
        .recv_timeout(limit)
        .map_err(|_| too_late())?
        .map_err(|error| failure(program, error))?;
    if output.len() > most {
        let reason = format!("it printed more than {} KiB", most / 1024);
        return Err(failure(program, reason));
    }
    wait_until_exited(child, program, start, limit)?;
    Ok(output)
}

/// Waits until `limit` after `start` for `child` to exit. It does not reap.
fn wait_until_exited(
    child: &Child,
    program: &str,
    start: Instant,
    limit: Duration,
) -> Result<(), PortError> {
    while !process::has_exited(child.id()).map_err(|error| failure(program, error))? {
        if start.elapsed() >= limit {
            return Err(PortError::TimedOut(program.to_owned()));
        }
        thread::sleep(POLL);
    }
    Ok(())
}

/// Reads in a thread of its own, because a read cannot be given a deadline. Sends what comes up
/// to the end of the output, at most `most` bytes of it.
fn read_in_background(
    stdout: Option<ChildStdout>,
    most: u64,
) -> io::Result<Receiver<io::Result<Vec<u8>>>> {
    let (sender, receiver) = mpsc::channel();
    // `thread::spawn` would panic, and leave the child running.
    thread::Builder::new().spawn(move || {
        let mut output = Vec::new();
        let read = match stdout {
            Some(stdout) => stdout.take(most).read_to_end(&mut output),
            None => Err(io::Error::other("its output cannot be read")),
        };
        // Nobody listens any more after the deadline.
        let _ = sender.send(read.map(|_| output));
    })?;
    Ok(receiver)
}

fn failure(program: &str, reason: impl std::fmt::Display) -> PortError {
    PortError::Other(format!("`{program}` failed: {reason}"))
}

/// The failure of a tool that ran to clean: only then may something be gone.
fn failed_after_running(program: &str, reason: impl std::fmt::Display) -> PortError {
    let part = "(part of it may already be removed)";
    failure(program, format!("{reason} {part}"))
}

/// Fake tools for the tests of this crate.
#[cfg(test)]
pub(crate) mod fakes {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use desilt_core::guard::{ClearedPath, approve, clear};
    use desilt_core::ports::PathInspector;
    use desilt_core::rule::OwnerCommand;
    use tempfile::TempDir;

    use super::Tools;
    use crate::macos::paths::{MacPaths, policy_for};

    /// A home and a folder of shell scripts, inside a temporary folder of their own.
    pub(crate) struct Fakes {
        pub(crate) temp: TempDir,
        pub(crate) home: PathBuf,
        pub(crate) bin: PathBuf,
    }

    impl Fakes {
        pub(crate) fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp.path()).unwrap();
            let (home, bin) = (root.join("home"), root.join("bin"));
            fs::create_dir(&home).unwrap();
            fs::create_dir(&bin).unwrap();
            Self { temp, home, bin }
        }

        /// A script named `name` in `bin`, which `body` makes up.
        pub(crate) fn script(&self, name: &str, body: &str) -> PathBuf {
            write_script(&self.bin.join(name), body)
        }

        /// Looks in `bin` alone, for a fake that is named as a real tool is.
        pub(crate) fn only_tools(&self) -> Tools {
            Tools {
                home: self.home.clone(),
                search_path: self.bin.clone().into_os_string(),
            }
        }

        /// The clearance of a cache folder in `home`, got the way the program gets it.
        pub(crate) fn cleared_cache(&self) -> ClearedPath {
            let cache = self.home.join("Library/Caches/selected");
            fs::create_dir_all(&cache).unwrap();
            let paths = MacPaths {
                home: self.home.clone(),
            };
            let policy = policy_for(&self.home).unwrap();
            let approved = approve(paths.facts(&cache).unwrap(), &policy).unwrap();
            clear(&approved, paths.facts(&cache).unwrap(), &policy).unwrap()
        }

        /// Looks in `bin`, then where the scripts find `sleep` and `dd`.
        pub(crate) fn tools(&self) -> Tools {
            let mut search_path = self.bin.clone().into_os_string();
            search_path.push(":/bin");
            Tools {
                home: self.home.clone(),
                search_path,
            }
        }
    }

    pub(crate) fn write_script(path: &Path, body: &str) -> PathBuf {
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }

    pub(crate) fn command(program: &str) -> OwnerCommand {
        OwnerCommand {
            program: program.to_owned(),
            args: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, Permissions};
    use std::io::ErrorKind;
    use std::net::TcpListener;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use desilt_core::guard::ClearedPath;
    use desilt_core::ports::{PortError, ToolRunner};
    use desilt_core::rule::OwnerCommand;

    use super::fakes::{Fakes, command, write_script};
    use super::{CLEAN_LIMIT, PROFILE, Question, Tools, is_dead_and_unreaped};

    const LIMIT: Duration = Duration::from_secs(10);
    /// How long a busy Mac may take for what is over in a moment. Still well below the 30 s that
    /// the programs here sleep, so that none of them can have ended by itself.
    const PATIENCE: Duration = Duration::from_secs(15);

    fn answer(fake: &Fakes, body: &str) -> Result<String, PortError> {
        fake.script("tool", body);
        fake.tools().capture(&command("tool"), LIMIT)
    }

    fn searching(fake: &Fakes, entries: &[&Path]) -> Tools {
        Tools {
            home: fake.home.clone(),
            search_path: std::env::join_paths(entries).unwrap(),
        }
    }

    #[test]
    fn returns_the_whole_output_and_passes_the_arguments() {
        let fake = Fakes::new();
        fake.script("tool", r#"echo "$1 $2"; echo second; echo error >&2"#);
        let mut asked = command("tool");
        asked.args = vec!["a b".to_owned(), "$HOME".to_owned()];
        let output = fake.tools().capture(&asked, LIMIT);
        assert_eq!(output, Ok("a b $HOME\nsecond\n".to_owned()));
    }

    #[test]
    fn runs_tools_from_home() {
        let fake = Fakes::new();
        let output = answer(&fake, "pwd -P");
        assert_eq!(output, Ok(format!("{}\n", fake.home.display())));
    }

    #[test]
    fn gives_tools_nothing_to_read() {
        let fake = Fakes::new();
        assert_eq!(answer(&fake, "read line; echo $?"), Ok("1\n".to_owned()));
    }

    #[test]
    fn sets_home_and_only_the_absolute_part_of_the_search_path() {
        let fake = Fakes::new();
        fake.script("tool", r#"echo "$HOME"; echo "$PATH""#);
        let relative = [Path::new("."), Path::new(""), Path::new("relative")];
        let entries = [&relative[..], &[&fake.bin, Path::new("/bin")]].concat();
        let output = searching(&fake, &entries).capture(&command("tool"), LIMIT);
        let expected = format!("{}\n{}:/bin\n", fake.home.display(), fake.bin.display());
        assert_eq!(output, Ok(expected));
    }

    #[test]
    fn asks_tools_without_letting_them_write() {
        let fake = Fakes::new();
        let names = [
            ("npm_config_logs_dir", "/dev/null"),
            ("npm_config_update_notifier", "false"),
            ("PYTHONDONTWRITEBYTECODE", "1"),
            ("COREPACK_ENABLE_NETWORK", "0"),
            ("pnpm_config_pm_on_fail", "ignore"),
            ("GOENV", "off"),
            ("GOFLAGS", "-n=false"),
            ("GOTOOLCHAIN", "local"),
            ("GOWORK", "off"),
            ("GO_TELEMETRY_CHILD", "2"),
        ];
        let body: Vec<String> = names
            .iter()
            .map(|(name, _)| format!(r#"echo "{name}=${name}""#))
            .collect();
        let expected: String = names
            .iter()
            .map(|(name, value)| format!("{name}={value}\n"))
            .collect();
        assert_eq!(answer(&fake, &body.join("\n")), Ok(expected));
    }

    #[test]
    fn does_not_open_the_developer_tools_dialog() {
        let fake = Fakes::new();
        let pip = fake.script("pip3", "true");
        let without = write_script(&fake.temp.path().join("without"), "exit 2");
        let with = write_script(&fake.temp.path().join("with"), r#"[ "$1" = -p ]"#);
        let system = Path::new("/usr/bin/pip3");
        let tools = searching(&fake, &[Path::new("/usr/bin"), &fake.bin]);
        assert_eq!(tools.find("pip3", &without), Ok(pip));
        assert_eq!(tools.find("pip3", &with), Ok(system.to_path_buf()));
        let missing = Err(PortError::ToolMissing("/usr/bin/pip3".to_owned()));
        assert_eq!(tools.find("/usr/bin/pip3", &without), missing);
        // A link to the forwarder forwards all the same.
        symlink(system, fake.home.join("pip3")).unwrap();
        let linked = searching(&fake, &[&fake.home]);
        let missing = Err(PortError::ToolMissing("pip3".to_owned()));
        assert_eq!(linked.find("pip3", &without), missing);
    }

    #[test]
    fn asks_apples_git_itself_and_not_the_file_that_forwards_to_it() {
        let fake = Fakes::new();
        let developer = fake.home.join("developer tools");
        let git = developer.join("usr/bin/git");
        fs::create_dir_all(git.parent().unwrap()).unwrap();
        let body = format!(r#"[ "$1" = -p ] && echo '{}'"#, developer.display());
        let select = write_script(&fake.temp.path().join("select"), &body);
        let link = fake.home.join("git");
        symlink("/usr/bin/git", &link).unwrap();
        let system = searching(&fake, &[Path::new("/usr/bin"), &fake.bin]);
        let linked = searching(&fake, &[&fake.home]);
        let missing = Err(PortError::ToolMissing("git".to_owned()));
        // It is not looked for any further.
        let other = fake.script("git", "true");

        assert_eq!(system.find_to_ask("git", &select), missing);
        fs::write(&git, "").unwrap();
        fs::set_permissions(&git, Permissions::from_mode(0o644)).unwrap();
        assert_eq!(system.find_to_ask("git", &select), missing);
        write_script(&git, "true");
        for tools in [&system, &linked] {
            assert_eq!(tools.find_to_ask("git", &select), Ok(git.clone()));
        }

        // Every other program is asked as it is found, and a cache is asked about as before.
        let first = searching(&fake, &[&fake.bin, Path::new("/usr/bin")]);
        assert_eq!(first.find_to_ask("git", &select), Ok(other));
        let pip = PathBuf::from("/usr/bin/pip3");
        assert_eq!(system.find_to_ask("pip3", &select), Ok(pip));
        assert_eq!(linked.find("git", &select), Ok(link));
    }

    #[test]
    fn takes_git_for_missing_when_it_is_not_said_where_apples_is() {
        let fake = Fakes::new();
        let system = searching(&fake, &[Path::new("/usr/bin")]);
        fs::create_dir_all(fake.home.join("usr/bin")).unwrap();
        write_script(&fake.home.join("usr/bin/git"), "true");
        let relative = from_here(&fake.home);
        assert!(relative.join("usr/bin/git").is_file(), "{relative:?}");
        let relative = format!("echo '{}'", relative.display());
        // The last leads back to the file that forwards.
        let bodies = ["exit 2", "true", "echo", &relative, "echo /"];
        for (number, body) in bodies.into_iter().enumerate() {
            let select = write_script(&fake.temp.path().join(format!("select{number}")), body);
            let missing = Err(PortError::ToolMissing("git".to_owned()));
            assert_eq!(system.find_to_ask("git", &select), missing, "{body}");
        }
    }

    /// The path that leads to `folder` from the current one.
    fn from_here(folder: &Path) -> PathBuf {
        let here = std::env::current_dir().unwrap();
        let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
        up.join(folder.strip_prefix("/").unwrap())
    }

    #[test]
    fn ignores_relative_entries_in_path() {
        let fake = Fakes::new();
        fake.script("tool", "true");
        let relative = from_here(&fake.bin);
        assert!(relative.join("tool").is_file(), "{relative:?}");
        let tools = searching(&fake, &[Path::new("."), &relative]);
        let missing = Err(PortError::ToolMissing("tool".to_owned()));
        assert_eq!(tools.resolve("tool"), missing);
    }

    #[test]
    fn passes_over_what_cannot_be_run() {
        let fake = Fakes::new();
        let tool = fake.script("tool", "true");
        let folder = fake.temp.path().join("folder");
        fs::create_dir_all(folder.join("tool")).unwrap();
        let plain = fake.temp.path().join("plain");
        fs::create_dir(&plain).unwrap();
        fs::write(plain.join("tool"), "").unwrap();
        fs::set_permissions(plain.join("tool"), Permissions::from_mode(0o644)).unwrap();
        let tools = searching(&fake, &[&folder, &plain, &fake.bin]);
        assert_eq!(tools.resolve("tool"), Ok(tool));
    }

    #[test]
    fn returns_a_link_as_it_was_found() {
        let fake = Fakes::new();
        let real = fake.script("real", "true");
        symlink(real, fake.bin.join("shim")).unwrap();
        assert_eq!(fake.tools().resolve("shim"), Ok(fake.bin.join("shim")));
    }

    #[test]
    fn takes_an_absolute_program_as_given() {
        let fake = Fakes::new();
        let tool = fake.script("tool", "true");
        let nowhere = searching(&fake, &[]);
        let given = tool.to_str().unwrap();
        assert_eq!(nowhere.resolve(given), Ok(tool.clone()));
        let absent = format!("{given}-not");
        assert_eq!(
            nowhere.resolve(&absent),
            Err(PortError::ToolMissing(absent.clone()))
        );
    }

    /// A duration for `sleep` that no other process has, so that `ps` can tell it apart.
    fn marked_sleep(test: u32) -> String {
        format!("30.{}{test}", std::process::id())
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a test looks for what was left running"
    )]
    fn is_sleeping(duration: &str) -> bool {
        let listed = Command::new("/bin/ps")
            .args(["-A", "-o", "args="])
            .output()
            .unwrap();
        let wanted = format!("sleep {duration}");
        let listed = String::from_utf8_lossy(&listed.stdout);
        listed.lines().any(|line| line.trim_end() == wanted)
    }

    /// Whether `sleep` with this duration comes to be, or ceases to be, within [`PATIENCE`].
    fn turns(duration: &str, sleeping: bool) -> bool {
        let asked = Instant::now();
        while is_sleeping(duration) != sleeping {
            if asked.elapsed() > PATIENCE {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// Runs `body` with `sh`, given 2 s, so that a busy Mac still gets as far as starting what
    /// `body` starts. Not as a script of its own, which macOS would check before it first runs.
    fn answer_in_a_moment(fake: &Fakes, body: &str) -> Result<String, PortError> {
        let mut asked = command("/bin/sh");
        asked.args = vec!["-c".to_owned(), body.to_owned()];
        let start = Instant::now();
        let output = fake.tools().capture(&asked, Duration::from_secs(2));
        let took = start.elapsed();
        assert!(
            took < PATIENCE,
            "given 2 s, and it took {took:?}: {output:?}"
        );
        output
    }

    #[test]
    fn stops_a_tool_that_hangs() {
        let fake = Fakes::new();
        let (child, tool) = (marked_sleep(1), marked_sleep(2));
        let body = format!("sleep {child} &\nsleep {tool}");
        thread::scope(|scope| {
            let started = scope.spawn(|| turns(&child, true));
            let output = answer_in_a_moment(&fake, &body);
            let timed_out = Err(PortError::TimedOut("/bin/sh".to_owned()));
            assert_eq!(output, timed_out, "the answer of a tool that hangs");
            let has_started = started.join().unwrap();
            assert!(has_started, "the child of the tool was never seen running");
        });
        assert!(turns(&child, false), "the child of the tool still runs");
        assert!(turns(&tool, false), "what the tool waits for still runs");
    }

    #[test]
    fn stops_waiting_for_a_tool_that_closed_its_output() {
        let fake = Fakes::new();
        fake.script("tool", "exec >&-\nsleep 30");
        let asked = Instant::now();
        let output = fake
            .tools()
            .capture(&command("tool"), Duration::from_millis(300));
        assert_eq!(output, Err(PortError::TimedOut("tool".to_owned())));
        assert!(asked.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn does_not_wait_for_a_child_that_holds_the_output_open() {
        let fake = Fakes::new();
        let child = marked_sleep(3);
        let output = answer_in_a_moment(&fake, &format!("sleep {child} &\necho /cache"));
        assert_eq!(output, Err(PortError::TimedOut("/bin/sh".to_owned())));
        assert!(turns(&child, false));
    }

    #[test]
    fn leaves_nothing_running_after_an_answer() {
        let fake = Fakes::new();
        let child = marked_sleep(4);
        let body = format!("sleep {child} >/dev/null &\necho /cache");
        assert_eq!(answer(&fake, &body), Ok("/cache\n".to_owned()));
        assert!(turns(&child, false));
    }

    /// Whether `body`, run with `sh`, prints anything, asked without `without`.
    fn prints(fake: &Fakes, body: &str, without: &[&str]) -> Result<bool, PortError> {
        let args = [OsString::from("-c"), OsString::from(body)];
        let without: Vec<OsString> = without.iter().map(OsString::from).collect();
        let question = Question {
            program: "/bin/sh",
            args: &args,
            without: &without,
            with: &[("DC_GIVEN", OsStr::new("yes"))],
        };
        fake.tools()
            .prints_anything(&question, Duration::from_secs(2))
    }

    #[test]
    fn stops_listening_at_the_first_byte() {
        let fake = Fakes::new();
        let child = marked_sleep(5);
        let start = Instant::now();

        let printed = prints(&fake, &format!("printf x; sleep {child}; exit 3"), &[]);

        assert_eq!(printed, Ok(true));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(turns(&child, false));
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "a test needs a child")]
    fn signals_no_group_whose_leader_was_reaped() {
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        assert!(is_dead_and_unreaped(&child));
        // It was not reaped by that.
        assert!(child.wait().unwrap().success());
        assert!(!is_dead_and_unreaped(&child));
    }

    #[test]
    fn kills_a_silent_program_that_does_not_end() {
        let fake = Fakes::new();
        let child = marked_sleep(6);

        let printed = prints(&fake, &format!("sleep {child} & sleep {child}"), &[]);

        assert_eq!(printed, Err(PortError::TimedOut("/bin/sh".to_owned())));
        assert!(turns(&child, false));
    }

    #[test]
    fn reads_all_of_an_answer_up_to_a_limit_and_only_after_success() {
        let fake = Fakes::new();
        let read = |body: &str, most| {
            let args = [OsString::from("-c"), OsString::from(body)];
            let question = Question {
                program: "/bin/sh",
                args: &args,
                without: &[],
                with: &[],
            };
            fake.tools().read_all(&question, LIMIT, most)
        };

        assert_eq!(read("printf 'a\\0b'", 3), Ok(b"a\0b".to_vec()));
        for body in ["printf abcd", "printf abc; exit 3"] {
            let answer = read(body, 3);
            assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        }
    }

    /// What each of the two questions makes of `body`, run with `sh`: a no, or an empty answer,
    /// is `Ok`.
    fn answers(fake: &Fakes, body: &str) -> [Result<(), PortError>; 2] {
        let args = [OsString::from("-c"), OsString::from(body)];
        let question = Question {
            program: "/bin/sh",
            args: &args,
            without: &[],
            with: &[],
        };
        let printed = fake.tools().prints_anything(&question, LIMIT);
        let read = fake.tools().read_all(&question, LIMIT, 1024);
        [
            printed.map(|printed| assert!(!printed)),
            read.map(|read| assert!(read.is_empty())),
        ]
    }

    fn sh_failed(reason: &str) -> Result<(), PortError> {
        Err(PortError::Other(format!("`/bin/sh` failed: {reason}")))
    }

    #[test]
    fn a_program_that_writes_much_to_stderr_and_prints_nothing_does_not_hang() {
        let fake = Fakes::new();
        let body = "/bin/dd if=/dev/zero bs=1024 count=1024 >&2 2>/dev/null\n\
                    echo >&2; echo last >&2";
        let start = Instant::now();

        for answer in answers(&fake, body) {
            assert_eq!(answer, sh_failed("last"));
        }

        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn takes_silence_for_an_answer_only_when_stderr_is_silent_too() {
        let fake = Fakes::new();
        let unshown = "it wrote to stderr, but nothing that can be shown";
        let cases = [
            ("true", Ok(())),
            ("exit 3", sh_failed("exit status: 3")),
            ("echo 'warning: odd' >&2", sh_failed("warning: odd")),
            ("echo 'fatal: odd' >&2; exit 3", sh_failed("fatal: odd")),
            ("echo >&2; exit 3", sh_failed("exit status: 3")),
            ("echo >&2", sh_failed(unshown)),
            (r"printf '\007' >&2", sh_failed(unshown)),
        ];
        for (body, expected) in cases {
            for answer in answers(&fake, body) {
                assert_eq!(answer, expected, "{body}");
            }
        }
    }

    #[test]
    fn takes_what_is_printed_for_a_yes_whatever_is_on_stderr() {
        let fake = Fakes::new();
        for body in [
            "echo odd >&2; echo x",
            "echo x; echo odd >&2",
            "echo odd >&2; echo x; exit 3",
        ] {
            assert_eq!(prints(&fake, body, &[]), Ok(true), "{body}");
        }
    }

    // It may have more to say. The child, in a group of its own, ends by itself soon after.
    #[test]
    fn takes_no_answer_while_a_child_holds_stderr_open() {
        let fake = Fakes::new();
        let start = Instant::now();

        for answer in answers(&fake, "set -m; /bin/sleep 6 >/dev/null &") {
            assert_eq!(answer, Err(PortError::TimedOut("/bin/sh".to_owned())));
        }

        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Cargo sets `CARGO_MANIFEST_DIR` for every test it runs.
    #[test]
    fn keeps_from_a_program_what_it_is_not_to_get() {
        let fake = Fakes::new();
        let body = r#"[ -n "$CARGO_MANIFEST_DIR" ] && echo x; true"#;
        assert_eq!(prints(&fake, body, &[]), Ok(true));
        assert_eq!(prints(&fake, body, &["CARGO_MANIFEST_DIR"]), Ok(false));
        let given = r#"[ "$DC_GIVEN" = yes ] && echo x"#;
        assert_eq!(prints(&fake, given, &[]), Ok(true));
    }

    /// The name, mode, modification time and content of `folder` and of everything in it.
    fn snapshot(folder: &Path) -> Vec<(PathBuf, u32, SystemTime, Vec<u8>)> {
        let mut paths: Vec<PathBuf> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        paths.insert(0, folder.to_path_buf());
        let read = |path: PathBuf| {
            let metadata = fs::symlink_metadata(&path).unwrap();
            let content = fs::read(&path).unwrap_or_default();
            let mode = metadata.permissions().mode();
            (path, mode, metadata.modified().unwrap(), content)
        };
        paths.into_iter().map(read).collect()
    }

    #[test]
    fn a_tool_that_is_asked_cannot_change_files() {
        let fake = Fakes::new();
        let kept = fake.temp.path().join("kept");
        fs::create_dir_all(kept.join("empty")).unwrap();
        fs::write(kept.join("file"), "content").unwrap();
        fs::set_permissions(kept.join("file"), Permissions::from_mode(0o600)).unwrap();
        let before = snapshot(&kept);
        let attempts = [
            "echo new > new",
            "mkdir folder",
            "echo more >> file",
            "mv file moved",
            "ln file hard",
            "ln -s file soft",
            "chmod 777 file",
            "touch file",
            "rm file",
            "rmdir empty",
        ];
        let body = format!(
            "cd '{}' || exit 1\n{}\necho /cache",
            kept.display(),
            attempts.join("\n")
        );
        assert_eq!(answer(&fake, &body), Ok("/cache\n".to_owned()));
        assert_eq!(snapshot(&kept), before);
    }

    #[test]
    fn a_tool_that_is_asked_has_no_network() {
        let fake = Fakes::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = format!("/usr/bin/nc -z -w 2 127.0.0.1 {port}; echo $?");
        assert_eq!(answer(&fake, &body), Ok("1\n".to_owned()));
        let arrived = listener.accept().map_err(|error| error.kind());
        assert_eq!(arrived.err(), Some(ErrorKind::WouldBlock));
    }

    // `pip3` does not answer when it may not write its folder.
    #[test]
    fn a_tool_may_ask_whether_a_folder_is_writable() {
        let fake = Fakes::new();
        assert_eq!(
            answer(&fake, r#"[ -w "$HOME" ]; echo $?"#),
            Ok("0\n".to_owned())
        );
    }

    #[test]
    fn does_not_run_a_tool_without_the_sandbox() {
        let fake = Fakes::new();
        // It can write only when it runs outside the sandbox, which is what must not happen.
        fake.script("tool", r#"echo > "$HOME/ran"; echo /cache"#);
        let missing = fake.temp.path().join("no-sandbox");
        let failing = write_script(&fake.temp.path().join("failing"), "exit 65");
        for sandbox in [missing, failing] {
            let output = fake.tools().capture_in(&command("tool"), LIMIT, &sandbox);
            assert_names_the_tool(output);
            assert!(!fake.home.join("ran").exists(), "{sandbox:?}");
        }
    }

    // pnpm 11 and older do this to choose their store.
    #[test]
    fn explains_why_a_tool_that_has_to_write_fails() {
        let fake = Fakes::new();
        fake.script("pnpm", "echo > probe || exit 1\necho /store");
        let output = fake.tools().capture(&command("pnpm"), LIMIT);
        let text = "`pnpm` failed: exit status: 1; it was asked where it may not write or \
                    connect, which some older versions need";
        assert_eq!(output, Err(PortError::Other(text.to_owned())));
        assert_eq!(fs::read_dir(&fake.home).unwrap().count(), 0);
    }

    #[test]
    fn does_not_wait_for_a_tool_that_left_its_group() {
        let fake = Fakes::new();
        // It joins the group of a child, where killing its own group does not reach it.
        let code = "use POSIX; my $p = fork; \
                    if (!$p) { POSIX::setpgid(0, 0); sleep 1; exit 0 } \
                    select(undef, undef, undef, 0.1); POSIX::setpgid(0, $p) or die; sleep 6";
        let mut asked = command("/usr/bin/perl");
        asked.args = vec!["-e".to_owned(), code.to_owned()];
        let start = Instant::now();
        let output = fake.tools().capture(&asked, Duration::from_millis(500));
        assert_eq!(output, Err(PortError::TimedOut("/usr/bin/perl".to_owned())));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn takes_developer_tools_that_do_not_answer_for_missing() {
        let fake = Fakes::new();
        let pip = fake.script("pip3", "true");
        let silent = write_script(&fake.temp.path().join("silent"), "sleep 8");
        let tools = searching(&fake, &[Path::new("/usr/bin"), &fake.bin]);
        let start = Instant::now();
        assert_eq!(tools.find("pip3", &silent), Ok(pip));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    // Compared as text: a test that tried one of these would do it for real if it failed, and
    // open an application or a dialog, or change a setting of the user.
    #[test]
    fn a_tool_that_is_asked_may_not_have_others_act_for_it() {
        for rule in [
            "(deny lsopen)",
            "(deny appleevent-send)",
            "(deny user-preference-write)",
            r#"(deny mach-lookup (global-name "com.apple.dt.CommandLineTools.installondemand"))"#,
        ] {
            assert!(PROFILE.contains(rule), "{rule}");
        }
    }

    #[test]
    fn refuses_more_output_than_it_reads() {
        let fake = Fakes::new();
        let full = answer(&fake, "dd if=/dev/zero bs=1024 count=64 2>/dev/null");
        assert_eq!(full.map(|output| output.len()), Ok(64 * 1024));
        let asked = Instant::now();
        let more = answer(&fake, "dd if=/dev/zero bs=1024 count=1024 2>/dev/null");
        assert!(asked.elapsed() < Duration::from_secs(5));
        assert_names_the_tool(more);
    }

    fn assert_names_the_tool(output: Result<String, PortError>) {
        let Err(PortError::Other(text)) = output else {
            panic!("{output:?}");
        };
        assert!(text.contains("`tool`"), "{text}");
    }

    #[test]
    fn fails_when_the_tool_does_not_succeed() {
        let fake = Fakes::new();
        assert_names_the_tool(answer(&fake, "echo /cache; exit 1"));
        assert_names_the_tool(answer(&fake, "echo /cache; kill -9 $$"));
    }

    #[test]
    fn fails_on_output_that_is_not_utf8() {
        let fake = Fakes::new();
        assert_names_the_tool(answer(&fake, r"printf '/cache\377\n'"));
    }

    #[test]
    fn fails_when_the_tool_cannot_start() {
        let fake = Fakes::new();
        let tool = fake.script("tool", "true");
        fs::write(tool, "#!/nowhere\n").unwrap();
        assert_names_the_tool(fake.tools().capture(&command("tool"), LIMIT));
    }

    #[test]
    fn reports_a_missing_tool() {
        let tools = Tools {
            home: Fakes::new().home,
            search_path: OsString::new(),
        };
        let missing = Err(PortError::ToolMissing("tool".to_owned()));
        assert_eq!(tools.capture(&command("tool"), LIMIT), missing);
    }

    /// Cleans with `command`, which need not be one of the list, within `limit`.
    fn cleaned_within(
        fake: &Fakes,
        command: &OwnerCommand,
        limit: Duration,
    ) -> Result<(), PortError> {
        fake.tools().clean(command, fake.cleared_cache(), limit)
    }

    /// Cleans with a fake named `tool`, which `body` makes up.
    fn cleaned(fake: &Fakes, body: &str) -> Result<(), PortError> {
        fake.script("tool", body);
        cleaned_within(fake, &command("tool"), LIMIT)
    }

    /// The failure of a tool that ran, which may have removed something before it failed.
    fn failed(message: &str) -> Result<(), PortError> {
        let part = "(part of it may already be removed)";
        Err(PortError::Other(format!("`tool` failed: {message} {part}")))
    }

    fn with_args(program: &str, args: &[&str]) -> OwnerCommand {
        OwnerCommand {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }

    // Every script names what it writes by its full path: a runner that set no `HOME` would
    // else send it to the real one.
    fn written(fake: &Fakes, name: &str) -> String {
        fake.home.join(name).display().to_string()
    }

    fn read(fake: &Fakes, name: &str) -> String {
        fs::read_to_string(fake.home.join(name)).unwrap()
    }

    #[test]
    fn passes_exact_arguments_without_a_shell() {
        let fake = Fakes::new();
        let args = written(&fake, "args");
        fake.script("tool", &format!(r#"printf '[%s]\n' "$@" > '{args}'"#));
        let asked = with_args("tool", &["a b; $(x)", "$HOME", "*", ""]);

        assert_eq!(cleaned_within(&fake, &asked, LIMIT), Ok(()));

        assert_eq!(read(&fake, "args"), "[a b; $(x)]\n[$HOME]\n[*]\n[]\n");
    }

    #[test]
    fn runs_only_a_command_that_cleans() {
        let fake = Fakes::new();
        let ran = written(&fake, "ran");
        for name in ["npm", "tool"] {
            fake.script(name, &format!("echo > '{ran}'"));
        }
        let refused = [
            with_args("npm", &["config", "get", "cache"]),
            with_args("npm", &["cache", "clean"]),
            with_args("npm", &["cache", "clean", "--force", "x"]),
            with_args("tool", &["cache", "clean", "--force"]),
            // Refused before it is looked for.
            with_args("missing", &[]),
        ];
        for asked in refused {
            let result = fake.only_tools().run(&asked, fake.cleared_cache());
            let message = result.unwrap_err().to_string();
            assert!(message.contains("not a command that cleans"), "{message}");
            assert!(!fake.home.join("ran").exists(), "{asked:?}");
        }
        let listed = with_args("npm", &["cache", "clean", "--force"]);
        let tools = fake.only_tools();
        assert_eq!(tools.resolve("npm"), Ok(fake.bin.join("npm")));
        assert_eq!(tools.run(&listed, fake.cleared_cache()), Ok(()));
        assert!(fake.home.join("ran").exists());
    }

    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn move_away(folder: &Path, to: &Path) {
        fs::rename(folder, to).unwrap();
    }

    /// Cleans after `replace` has put something else where the cleared folder was.
    fn assert_does_not_run_after(replace: fn(&Fakes, &Path)) {
        let fake = Fakes::new();
        let cleared: ClearedPath = fake.cleared_cache();
        replace(&fake, cleared.as_path());
        let ran = written(&fake, "ran");
        fake.script("tool", &format!("echo > '{ran}'"));

        let result = fake.tools().clean(&command("tool"), cleared, LIMIT);

        let message = result.unwrap_err().to_string();
        assert!(message.contains("replaced"), "{message}");
        assert!(!message.contains("may already be removed"), "{message}");
        assert!(!fake.home.join("ran").exists());
    }

    #[test]
    fn does_not_run_when_the_folder_was_replaced() {
        assert_does_not_run_after(|fake, cache| {
            move_away(cache, &fake.home.join("aside"));
            fs::create_dir(cache).unwrap();
        });
        assert_does_not_run_after(|fake, cache| {
            move_away(cache, &fake.home.join("aside"));
            symlink(fake.home.join("aside"), cache).unwrap();
        });
        assert_does_not_run_after(|fake, cache| {
            move_away(cache, &fake.home.join("aside"));
        });
    }

    #[test]
    fn a_tool_that_cleans_sees_home_and_the_quiet_variables() {
        let fake = Fakes::new();
        let seen = written(&fake, "seen");
        let names = "npm_config_logs_dir npm_config_update_notifier PYTHONDONTWRITEBYTECODE \
                     COREPACK_ENABLE_NETWORK pnpm_config_pm_on_fail GOENV GOFLAGS GOTOOLCHAIN \
                     GOWORK GO_TELEMETRY_CHILD";
        let body = format!(
            "{{ echo \"$HOME\"; echo \"$PATH\"; pwd -P; read line; echo $?\n\
             for name in {names}; do eval echo \\$$name; done; }} > '{seen}'"
        );

        assert_eq!(cleaned(&fake, &body), Ok(()));

        let (home, bin) = (fake.home.display(), fake.bin.display());
        let quiet = "/dev/null\nfalse\n1\n0\nignore\noff\n-n=false\nlocal\noff\n2\n";
        let expected = format!("{home}\n{bin}:/bin\n{home}\n1\n{quiet}");
        assert_eq!(read(&fake, "seen"), expected);
    }

    // The environment of this process must not be changed, so the two tests above are run again
    // in a process of their own, which has the flags of a user who would widen `go clean`.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "runs this test program again")]
    fn the_go_settings_of_the_user_reach_no_tool() {
        let tests = [
            "tools::tests::asks_tools_without_letting_them_write",
            "tools::tests::a_tool_that_cleans_sees_home_and_the_quiet_variables",
        ];
        let output = Command::new(std::env::current_exe().unwrap())
            .args(tests)
            .arg("--exact")
            .env("GOENV", "/tmp/nothing")
            .env("GOFLAGS", "-modcache")
            .env("GOTOOLCHAIN", "auto")
            .env("GOWORK", "/tmp/nothing")
            .env("GO_TELEMETRY_CHILD", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{said}");
        assert!(said.contains("2 passed"), "{said}");
    }

    // Ctrl-C in the terminal then stops both.
    #[test]
    fn a_tool_that_cleans_stays_in_the_group_of_its_caller() {
        let fake = Fakes::new();
        let groups = written(&fake, "groups");
        let body = format!("{{ /bin/ps -o pgid= -p $$; /bin/ps -o pgid= -p $PPID; }} > '{groups}'");

        assert_eq!(cleaned(&fake, &body), Ok(()));

        let groups = read(&fake, "groups");
        let groups: Vec<&str> = groups.lines().map(str::trim).collect();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0], groups[1]);
    }

    #[test]
    fn a_non_zero_exit_is_a_failure_with_the_last_error_line() {
        let fake = Fakes::new();
        let result = cleaned(
            &fake,
            "echo first >&2; echo 'error: no.' >&2; echo out; exit 2",
        );
        assert_eq!(result, failed("error: no."));
        let fake = Fakes::new();
        assert_eq!(cleaned(&fake, "exit 2"), failed("exit status: 2"));
    }

    #[test]
    fn shows_an_error_line_without_what_would_change_the_terminal() {
        let fake = Fakes::new();
        let body = r"printf 'first\n\033[1;31merror:\033[0m\tbad\007 \033]0;title\007th\033(Bing\r\n \n\n' >&2
exit 1";

        assert_eq!(cleaned(&fake, body), failed("error: bad thing"));
    }

    #[test]
    fn cuts_a_long_error_line() {
        let fake = Fakes::new();
        let body = format!("echo {} >&2; exit 1", "x".repeat(500));

        let result = cleaned(&fake, &body);

        assert_eq!(result, failed(&format!("{}...", "x".repeat(200))));
    }

    #[test]
    fn a_tool_that_prints_much_to_stderr_does_not_hang() {
        let fake = Fakes::new();
        let body = "/bin/dd if=/dev/zero bs=1024 count=1024 >&2 2>/dev/null\n\
                    echo >&2; echo last >&2; exit 1";
        let start = Instant::now();

        assert_eq!(cleaned(&fake, body), failed("last"));

        assert!(start.elapsed() < Duration::from_secs(5));
    }

    // The child ends by itself soon after.
    #[test]
    fn does_not_wait_for_a_child_that_holds_stderr_open() {
        let fake = Fakes::new();
        let start = Instant::now();

        let result = cleaned(&fake, "/bin/sleep 6 >/dev/null &\necho boom >&2; exit 1");

        assert_eq!(result, failed("boom"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_limit_stops_a_tool_that_cleans() {
        let fake = Fakes::new();
        let sleep = marked_sleep(7);
        // Not as a script of its own, which macOS would check before it first runs.
        let asked = with_args("/bin/sh", &["-c", &format!("exec sleep {sleep}")]);
        thread::scope(|scope| {
            let started = scope.spawn(|| turns(&sleep, true));
            let start = Instant::now();
            let result = cleaned_within(&fake, &asked, Duration::from_secs(2));
            assert_eq!(result, Err(PortError::TimedOut("/bin/sh".to_owned())));
            assert!(start.elapsed() < Duration::from_secs(5));
            assert!(started.join().unwrap());
        });
        assert!(turns(&sleep, false));
    }

    #[test]
    fn a_tool_that_cleans_and_cannot_start_is_a_failure() {
        let fake = Fakes::new();
        let tool = fake.script("tool", "true");
        fs::write(tool, "#!/nowhere\n").unwrap();
        let result = cleaned_within(&fake, &command("tool"), LIMIT);
        assert!(matches!(&result, Err(PortError::Other(text)) if text.contains("`tool`")));
        let message = result.unwrap_err().to_string();
        assert!(!message.contains("removed"), "{message}");
        let missing = Err(PortError::ToolMissing("gone".to_owned()));
        assert_eq!(cleaned_within(&fake, &command("gone"), LIMIT), missing);
    }

    /// What `npm` 11 writes when its cache holds files of root: `lib/utils/error-message.js`,
    /// and the closing lines of `exitErrorMessage` in `lib/npm.js`, as they read when
    /// [`super::QUIET`] points its logs at `/dev/null`.
    const NPM_DENIED: &str = r#"npm error code EACCES
npm error syscall unlink
npm error path /Users/u/.npm/_cacache/index-v5/00/ab
npm error errno -13
npm error
npm error Your cache folder contains root-owned files, due to a bug in
npm error previous versions of npm which has since been addressed.
npm error
npm error To permanently fix this problem, please run:
npm error   sudo chown -R 501:20 "/Users/u/.npm"
npm error Log files were not written due to an error writing to the directory: /dev/null
npm error You can rerun the command with `--loglevel=verbose` to see the logs in your terminal"#;

    /// The same error for a folder outside the cache, whose advice ends by naming root.
    const NPM_DENIED_ELSEWHERE: &str = r#"npm error code EACCES
npm error syscall open
npm error path /Users/u/project/package-lock.json
npm error errno -13
npm error Error: EACCES: permission denied, open '/Users/u/project/package-lock.json'
npm error
npm error The operation was rejected by your operating system.
npm error It is likely you do not have the permissions to access this file as the current user
npm error
npm error If you believe this might be a permissions issue, please double-check the
npm error permissions of the file and its containing directories, or try running
npm error the command again as root/Administrator.
npm error Log files were not written due to an error writing to the directory: /dev/null
npm error You can rerun the command with `--loglevel=verbose` to see the logs in your terminal"#;

    /// The same from an older `npm`, which marks its lines `ERR!` and names a log on a line of
    /// its own.
    const OLD_NPM_DENIED: &str = "npm ERR! code EACCES
npm ERR! the cause
npm ERR!
npm ERR! A complete log of this run can be found in:
npm ERR!     /Users/u/.npm/_logs/debug-0.log
";

    /// Fails with `errors` on stderr, given as a file so that the shell reads nothing in it.
    fn failed_with(errors: &str) -> Result<(), PortError> {
        let fake = Fakes::new();
        fs::write(fake.home.join("errors"), format!("{errors}\n")).unwrap();
        let body = format!("/bin/cat '{}' >&2; exit 243", written(&fake, "errors"));
        cleaned(&fake, &body)
    }

    #[test]
    fn says_why_npm_failed_by_its_first_error_line() {
        for errors in [NPM_DENIED, NPM_DENIED_ELSEWHERE] {
            assert_eq!(failed_with(errors), failed("npm error code EACCES"));
        }
        assert_eq!(failed_with(OLD_NPM_DENIED), failed("npm ERR! code EACCES"));
        let uncoded = "npm error\nnpm error Exit handler never called!\n\
                       npm error This is an error with npm itself.";
        assert_eq!(
            failed_with(uncoded),
            failed("npm error Exit handler never called!")
        );
    }

    #[test]
    fn passes_over_the_warnings_of_npm() {
        let warning = "npm warn using --force Recommended protections disabled.";
        let errors = format!("{warning}\n{NPM_DENIED}");
        assert_eq!(failed_with(&errors), failed("npm error code EACCES"));
        let older = "npm WARN using --force I sure hope you know what you are doing.";
        for warnings in [warning, older] {
            assert_eq!(failed_with(warnings), failed("exit status: 243"));
        }
    }

    #[test]
    fn lets_the_exit_status_speak_when_npm_says_nothing_else() {
        let closing: Vec<&str> = NPM_DENIED.lines().rev().take(2).collect();
        let only = format!("npm error\n{}\n{}", closing[1], closing[0]);
        assert_eq!(failed_with(&only), failed("exit status: 243"));
        let closing = &OLD_NPM_DENIED[OLD_NPM_DENIED.find("npm ERR! A complete").unwrap()..];
        assert_eq!(failed_with(closing), failed("exit status: 243"));
    }

    // Only the end of stderr is kept.
    #[test]
    fn does_not_show_half_a_line_as_a_whole_one() {
        let long = "x".repeat(5000);
        assert_eq!(failed_with(&long), failed("exit status: 243"));
        let errors = format!("{long}\nwhole");
        assert_eq!(failed_with(&errors), failed("whole"));
    }

    // Only npm's own lines are passed over.
    #[test]
    fn shows_such_a_line_of_another_tool() {
        let line = "You can rerun the command with --force";
        assert_eq!(failed_with(line), failed(line));
    }

    #[test]
    fn gives_a_tool_ten_minutes_to_clean() {
        assert_eq!(CLEAN_LIMIT, Duration::from_secs(600));
    }

    /// The state that `ps` gives for `pid`: nothing once it is reaped, `Z` while it is not.
    #[expect(clippy::disallowed_methods, reason = "a test looks for what was left")]
    fn state(pid: &str) -> String {
        let listed = Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        String::from_utf8_lossy(&listed.stdout).trim().to_owned()
    }

    #[test]
    fn a_tool_that_was_stopped_is_reaped() {
        let fake = Fakes::new();
        let id = written(&fake, "pid");
        let body = format!("echo $$ > '{id}'; exec sleep 30");
        let asked = with_args("/bin/sh", &["-c", &body]);

        let result = cleaned_within(&fake, &asked, Duration::from_secs(2));

        assert_eq!(result, Err(PortError::TimedOut("/bin/sh".to_owned())));
        assert_eq!(state(read(&fake, "pid").trim()), "");
    }

    // A pipe that nobody reads would fill, and the tool would never end.
    #[test]
    fn a_tool_that_prints_much_to_stdout_ends_well() {
        let fake = Fakes::new();
        let body = "/bin/dd if=/dev/zero bs=1024 count=1024 2>/dev/null";

        assert_eq!(cleaned(&fake, body), Ok(()));
    }
}
