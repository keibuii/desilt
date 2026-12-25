//! Runs the tools that own a cache. The only place that starts programs.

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

use desilt_core::ports::PortError;
use desilt_core::rule::OwnerCommand;

use crate::macos::process;

/// Programs that only forward to Apple's developer tools. Without those, running one opens a
/// dialog that offers to install them.
const FORWARDERS: &[&str] = &["/usr/bin/pip3"];
/// Succeeds only when the developer tools are installed.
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
/// which the sandbox would refuse, and the tool might then fail.
const QUIET: &[(&str, &str)] = &[
    // `npm` writes a log file on every run, and removes old ones.
    ("npm_config_logs_dir", "/dev/null"),
    ("npm_config_update_notifier", "false"),
    ("PYTHONDONTWRITEBYTECODE", "1"),
    // `pnpm` would download the version that a `package.json` asks for.
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("pnpm_config_pm_on_fail", "ignore"),
];

const OUTPUT_LIMIT: usize = 64 * 1024;
/// How often to look whether a tool has exited.
const POLL: Duration = Duration::from_millis(5);
/// Held while a program is started, and for nothing else. macOS has no way to create a pipe that
/// is closed on exec in one step, so a program started at that moment could keep another's pipe
/// open, and its answer would seem to never end.
static STARTING: Mutex<()> = Mutex::new(());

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
        let (status, output) = finish(child, program, limit)?;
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
    #[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
    fn start(&self, command: &OwnerCommand, sandbox: &Path) -> Result<Child, PortError> {
        let program = &command.program;
        let path =
            std::env::join_paths(self.search_folders()).map_err(|error| failure(program, error))?;
        let mut sandboxed = Command::new(sandbox);
        sandboxed
            .args(["-p", PROFILE])
            .arg(self.resolve(program)?)
            .args(&command.args)
            // A config file in the current folder could change the answer.
            .current_dir(&self.home)
            .env("HOME", &self.home)
            .env("PATH", path)
            .envs(QUIET.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        spawn(&mut sandboxed)
            .map_err(|error| failure(program, format!("its sandbox did not start: {error}")))
    }
}

/// Starts one program at a time, whichever [`Tools`] asks.
fn spawn(command: &mut Command) -> io::Result<Child> {
    // The lock guards no data, so one that is poisoned is as good as any.
    let _one_at_a_time = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    command.spawn()
}

/// Whether `file` is a regular file, or leads to one, that may be executed.
fn is_executable(file: &Path) -> bool {
    fs::metadata(file)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Whether running `file` would offer to install the developer tools.
fn opens_a_dialog(file: &Path, xcode_select: &Path) -> bool {
    let real = fs::canonicalize(file);
    let forwards = real.is_ok_and(|real| {
        FORWARDERS
            .iter()
            .any(|&forwarder| real == Path::new(forwarder))
    });
    if !forwards {
        return false;
    }
    !has_developer_tools(xcode_select)
}

/// Whether `xcode_select` says in time that they are installed.
#[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
fn has_developer_tools(xcode_select: &Path) -> bool {
    let mut command = Command::new(xcode_select);
    command
        .arg("-p")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let asked = spawn(&mut command);
    let finished = asked
        .ok()
        .map(|child| finish(child, "xcode-select", XCODE_SELECT_LIMIT));
    matches!(finished, Some(Ok((status, _))) if status.success())
}

/// Waits at most `limit` for `child`, which must lead a process group of its own, and returns how
/// it exited and what it printed. In every case it and its group are killed, and it is reaped.
fn finish(
    mut child: Child,
    program: &str,
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>), PortError> {
    let answer = listen(&mut child, program, limit);
    // Before `wait` reaps the child: until then its id, which names the group, is not reused.
    process::kill_group(child.id());
    // It may have left the group, and `wait` has no limit. This fails only when it is gone.
    let _ = child.kill();
    let status = child.wait();
    let output = answer?;
    let status = status.map_err(|error| failure(program, error))?;
    Ok((status, output))
}

/// Reads what `child` prints and waits for it to exit, both within `limit`. It does not reap.
fn listen(child: &mut Child, program: &str, limit: Duration) -> Result<Vec<u8>, PortError> {
    let start = Instant::now();
    let too_late = || PortError::TimedOut(program.to_owned());
    let reading =
        read_in_background(child.stdout.take()).map_err(|error| failure(program, error))?;
    let output = reading
        .recv_timeout(limit)
        .map_err(|_| too_late())?
        .map_err(|error| failure(program, error))?;
    if output.len() > OUTPUT_LIMIT {
        return Err(failure(program, "it printed more than 64 KiB"));
    }
    while !process::has_exited(child.id()).map_err(|error| failure(program, error))? {
        if start.elapsed() >= limit {
            return Err(too_late());
        }
        thread::sleep(POLL);
    }
    Ok(output)
}

/// Reads in a thread of its own, because a read cannot be given a deadline. Sends at most one
/// byte more than the limit, to tell that there was more.
fn read_in_background(stdout: Option<ChildStdout>) -> io::Result<Receiver<io::Result<Vec<u8>>>> {
    let (sender, receiver) = mpsc::channel();
    // `thread::spawn` would panic, and leave the child running.
    thread::Builder::new().spawn(move || {
        let mut output = Vec::new();
        let read = match stdout {
            Some(stdout) => stdout
                .take(OUTPUT_LIMIT as u64 + 1)
                .read_to_end(&mut output),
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

/// Fake tools for the tests of this crate.
#[cfg(test)]
pub(crate) mod fakes {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use desilt_core::rule::OwnerCommand;
    use tempfile::TempDir;

    use super::Tools;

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
    use std::ffi::OsString;
    use std::fs::{self, Permissions};
    use std::io::ErrorKind;
    use std::net::TcpListener;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use desilt_core::ports::PortError;

    use super::fakes::{Fakes, command, write_script};
    use super::{PROFILE, Tools};

    const LIMIT: Duration = Duration::from_secs(10);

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
    fn ignores_relative_entries_in_path() {
        let fake = Fakes::new();
        fake.script("tool", "true");
        let here = std::env::current_dir().unwrap();
        let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
        let relative = up.join(fake.bin.strip_prefix("/").unwrap());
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

    /// Whether `sleep` with this duration comes to be, or ceases to be, within five seconds.
    fn turns(duration: &str, sleeping: bool) -> bool {
        let asked = Instant::now();
        while is_sleeping(duration) != sleeping {
            if asked.elapsed() > Duration::from_secs(5) {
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
        assert!(start.elapsed() < Duration::from_secs(5));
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
            assert_eq!(output, Err(PortError::TimedOut("/bin/sh".to_owned())));
            assert!(started.join().unwrap());
        });
        assert!(turns(&child, false));
        assert!(turns(&tool, false));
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
}
