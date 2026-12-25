//! Runs the tools that own a cache. The only place that starts programs.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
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

/// Keep a tool that is asked a question from writing files or downloading anything.
const QUIET: &[(&str, &str)] = &[
    // `npm` writes a log file on every run, and removes old ones.
    ("npm_config_logs_dir", "/dev/null"),
    ("npm_config_update_notifier", "false"),
    ("PYTHONDONTWRITEBYTECODE", "1"),
    // `pnpm` would download the version that a `package.json` asks for.
    ("COREPACK_ENABLE_NETWORK", "0"),
    ("pnpm_config_pm_on_fail", "ignore"),
    // The same for pnpm 10 and older.
    ("npm_config_manage_package_manager_versions", "false"),
];

const OUTPUT_LIMIT: usize = 64 * 1024;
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
    /// started and left running is killed.
    pub fn capture(&self, command: &OwnerCommand, limit: Duration) -> Result<String, PortError> {
        let program = &command.program;
        let mut child = self.start(command)?;
        let answer = listen(&mut child, program, limit);
        // Before `wait` reaps the child: until then its id, which names the group, is not reused.
        process::kill_group(child.id());
        let status = child.wait();
        let output = answer?;
        let status = status.map_err(|error| failure(program, error))?;
        if !status.success() {
            return Err(failure(program, status));
        }
        String::from_utf8(output).map_err(|_| failure(program, "the output is not UTF-8"))
    }

    /// Starts `command` in home, as the leader of its own process group.
    #[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
    fn start(&self, command: &OwnerCommand) -> Result<Child, PortError> {
        let program = &command.program;
        let path =
            std::env::join_paths(self.search_folders()).map_err(|error| failure(program, error))?;
        Command::new(self.resolve(program)?)
            .args(&command.args)
            // A config file in the current folder could change the answer.
            .current_dir(&self.home)
            .env("HOME", &self.home)
            .env("PATH", path)
            .envs(QUIET.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| failure(program, error))
    }
}

/// Whether `file` is a regular file, or leads to one, that may be executed.
fn is_executable(file: &Path) -> bool {
    fs::metadata(file)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Whether running `file` would offer to install the developer tools.
#[expect(clippy::disallowed_methods, reason = "this is platform::tools")]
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
    let installed = Command::new(xcode_select)
        .arg("-p")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    !installed.is_ok_and(|status| status.success())
}

/// Reads what `child` prints and waits for it to exit, both within `limit`. It does not reap.
fn listen(child: &mut Child, program: &str, limit: Duration) -> Result<Vec<u8>, PortError> {
    let start = Instant::now();
    let too_late = || PortError::TimedOut(program.to_owned());
    let received = read_in_background(child.stdout.take()).recv_timeout(limit);
    let output = received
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
fn read_in_background(stdout: Option<ChildStdout>) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        let read = match stdout {
            Some(stdout) => stdout
                .take(OUTPUT_LIMIT as u64 + 1)
                .read_to_end(&mut output),
            None => Err(io::Error::other("its output cannot be read")),
        };
        // Nobody listens any more after the deadline.
        let _ = sender.send(read.map(|_| output));
    });
    receiver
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
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    use desilt_core::ports::PortError;

    use super::Tools;
    use super::fakes::{Fakes, command, write_script};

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
            ("npm_config_manage_package_manager_versions", "false"),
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
        let up: std::path::PathBuf = here.components().skip(1).map(|_| "..").collect();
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

    #[test]
    fn stops_a_tool_that_hangs() {
        let fake = Fakes::new();
        fake.script("tool", "(sleep 1; : > survived) &\n: > started\nsleep 30");
        let asked = Instant::now();
        let output = fake
            .tools()
            .capture(&command("tool"), Duration::from_millis(300));
        assert_eq!(output, Err(PortError::TimedOut("tool".to_owned())));
        assert!(asked.elapsed() < Duration::from_secs(2));
        assert!(fake.home.join("started").exists());
        thread::sleep(Duration::from_millis(1500));
        assert!(!fake.home.join("survived").exists());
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
        assert!(asked.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn does_not_wait_for_a_child_that_holds_the_output_open() {
        let fake = Fakes::new();
        fake.script("tool", "(sleep 1; : > survived) &\necho /cache");
        let asked = Instant::now();
        let output = fake
            .tools()
            .capture(&command("tool"), Duration::from_millis(300));
        assert_eq!(output, Err(PortError::TimedOut("tool".to_owned())));
        assert!(asked.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(1500));
        assert!(!fake.home.join("survived").exists());
    }

    #[test]
    fn leaves_nothing_running_after_an_answer() {
        let fake = Fakes::new();
        let body = "(sleep 1; : > survived) >/dev/null &\necho /cache";
        assert_eq!(answer(&fake, body), Ok("/cache\n".to_owned()));
        thread::sleep(Duration::from_millis(1500));
        assert!(!fake.home.join("survived").exists());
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
