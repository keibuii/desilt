//! Sees which programs run.
//!
//! Missing a running program would let its cache be removed, so whatever cannot be read of a
//! process of this user is an error. A program that starts after the list was made is not seen.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use desilt_core::ports::{PortError, RunningApps};

use super::paths::effective_user;
use super::process::{self, ProcessInfo};

/// How often something of a process is read before that counts as a failure. A process that is
/// ending or starting another program cannot be read for a moment.
const ATTEMPTS: u32 = 10;
const PAUSE: Duration = Duration::from_millis(2);
/// Programs that run a script, so that their own name tells nothing. So does every name that
/// begins with `python` or `pypy`.
const INTERPRETERS: [&str; 3] = ["node", "bun", "deno"];

/// The processes of this Mac.
///
/// A name ending in `.app` matches any part of the path of a running executable. Any other name
/// matches the file name, also when that goes on after a `-`, as in `rust-analyzer-2026-12-21`.
/// Behind an interpreter the arguments are matched in the same way. Names compare without ASCII
/// case.
///
/// An application built on Electron can run a script as `node` does. It is not seen as an
/// interpreter.
pub struct MacApps;

impl RunningApps for MacApps {
    fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
        any_running_in(&System, effective_user(), names)
    }
}

/// What is read about processes, so that tests can stand in for the system.
trait ProcessTable {
    fn ids(&self) -> io::Result<Vec<i32>>;
    fn path(&self, pid: i32) -> io::Result<PathBuf>;
    fn info(&self, pid: i32) -> io::Result<ProcessInfo>;
    fn arguments(&self, pid: i32, buffer: &mut Vec<u8>) -> io::Result<()>;
}

struct System;

impl ProcessTable for System {
    fn ids(&self) -> io::Result<Vec<i32>> {
        process::all_pids()
    }

    fn path(&self, pid: i32) -> io::Result<PathBuf> {
        process::executable_path(pid)
    }

    fn info(&self, pid: i32) -> io::Result<ProcessInfo> {
        process::info(pid)
    }

    fn arguments(&self, pid: i32, buffer: &mut Vec<u8>) -> io::Result<()> {
        process::arguments(pid, buffer)
    }
}

fn any_running_in(
    table: &dyn ProcessTable,
    user: u32,
    names: &[String],
) -> Result<bool, PortError> {
    if names.is_empty() {
        return Ok(false);
    }
    let search = Search { table, user, names };
    let ids = table
        .ids()
        .map_err(|error| PortError::Other(format!("cannot list the running programs: {error}")))?;
    let mut buffer = Vec::new();
    for pid in ids {
        let found = search.runs(pid, &mut buffer).map_err(|error| {
            PortError::Other(format!("cannot see what process {pid} runs: {error}"))
        })?;
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What a process runs.
enum Program {
    File(PathBuf),
    /// Its file has been removed, as an update does, so only the process name is left.
    Removed(Vec<u8>),
}

impl Program {
    fn file_name(&self) -> &[u8] {
        match self {
            Program::File(path) => path.file_name().map_or(b"", OsStr::as_bytes),
            Program::Removed(name) => name,
        }
    }

    fn is_called(&self, name: &str) -> bool {
        let stem = app_stem(name);
        match (self, stem) {
            (Program::File(path), Some(_)) => path
                .components()
                .any(|part| same(part.as_os_str().as_bytes(), name)),
            (Program::File(_), None) => is_named(self.file_name(), name),
            (Program::Removed(process), Some(stem)) => same(process, stem),
            (Program::Removed(process), None) => is_named(process, name),
        }
    }

    fn is_interpreter(&self) -> bool {
        let name = self.file_name().to_ascii_lowercase();
        let is_one = INTERPRETERS.iter().any(|one| name == one.as_bytes());
        is_one || name.starts_with(b"python") || name.starts_with(b"pypy")
    }
}

/// `name` without its `.app`, when it ends in that.
fn app_stem(name: &str) -> Option<&str> {
    let (stem, end) = name.split_at_checked(name.len().checked_sub(4)?)?;
    end.eq_ignore_ascii_case(".app").then_some(stem)
}

fn same(one: &[u8], other: &str) -> bool {
    one.eq_ignore_ascii_case(other.as_bytes())
}

/// Whether `found` is `name`, or goes on after it with a `-`, as `npm-cli` does after `npm`. A
/// bundle name is not followed by anything.
fn is_named(found: &[u8], name: &str) -> bool {
    let Some((start, rest)) = found.split_at_checked(name.len()) else {
        return false;
    };
    let goes_on = rest.starts_with(b"-") && app_stem(name).is_none();
    same(start, name) && (rest.is_empty() || goes_on)
}

/// One look through the processes for any of `names`.
struct Search<'a> {
    table: &'a dyn ProcessTable,
    user: u32,
    names: &'a [String],
}

impl Search<'_> {
    fn runs(&self, pid: i32, buffer: &mut Vec<u8>) -> io::Result<bool> {
        let Some(program) = self.settled(pid, || self.program(pid))? else {
            return Ok(false);
        };
        if self.names.iter().any(|name| program.is_called(name)) {
            return Ok(true);
        }
        if !program.is_interpreter() {
            return Ok(false);
        }
        let read = self.settled(pid, || self.table.arguments(pid, buffer))?;
        if read.is_none() {
            return Ok(false);
        }
        let arguments = parse_arguments(buffer)
            .ok_or_else(|| io::Error::other("its arguments make no sense"))?;
        Ok(self.names.iter().any(|name| is_script(&arguments, name)))
    }

    fn program(&self, pid: i32) -> io::Result<Program> {
        match self.table.path(pid) {
            Ok(path) => Ok(Program::File(path)),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                let info = self.table.info(pid)?;
                Ok(Program::Removed(info.name))
            }
            Err(error) => Err(error),
        }
    }

    /// What `read` gives for `pid`. `None` when the process can be passed over: it has ended,
    /// or it cannot be read and is another user's.
    fn settled<T>(
        &self,
        pid: i32,
        mut read: impl FnMut() -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let mut attempt = 1;
        loop {
            let error = match read() {
                Ok(value) => return Ok(Some(value)),
                Err(error) => error,
            };
            if !self.is_own_and_alive(pid)? {
                return Ok(None);
            }
            if attempt == ATTEMPTS {
                return Err(error);
            }
            attempt += 1;
            thread::sleep(PAUSE);
        }
    }

    fn is_own_and_alive(&self, pid: i32) -> io::Result<bool> {
        match self.table.info(pid) {
            Ok(info) => Ok(!info.is_zombie && info.uid == self.user),
            Err(error) if matches!(error.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) => {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
}

/// The arguments in what `KERN_PROCARGS2` returns: the count, the path of the executable,
/// zeros up to the first argument, then each argument with a zero after it. The environment
/// follows. `None` when the layout is not that.
///
/// A program may write over this area, as `node` does for `process.title`, so the count is only
/// an upper limit.
fn parse_arguments(raw: &[u8]) -> Option<Vec<&[u8]>> {
    let (count, rest) = raw.split_first_chunk()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).unwrap_or(0);
    let path_end = rest.iter().position(|&byte| byte == 0)?;
    let rest = &rest[path_end..];
    let start = rest.iter().position(|&byte| byte != 0);
    let arguments = start.map_or(&[][..], |start| &rest[start..]);
    let each = arguments.split_inclusive(|&byte| byte == 0);
    let without_zero = each.map(|one| one.strip_suffix(b"\0").unwrap_or(one));
    Some(without_zero.take(count).collect())
}

/// Whether the arguments of an interpreter say that it runs `name`: as the first word of a
/// title it gave itself, as the module after `-m`, or as a script. Every argument that is no
/// option counts as one, since options before the script may take values.
fn is_script(arguments: &[&[u8]], name: &str) -> bool {
    let title = arguments.first().and_then(|first| {
        let mut words = first.split(u8::is_ascii_whitespace);
        words.find(|word| !word.is_empty())
    });
    let after_m = arguments.windows(2).filter(|pair| pair[0] == b"-m");
    let joined_to_m = arguments.iter().filter_map(|one| one.strip_prefix(b"-m"));
    let scripts = arguments
        .iter()
        .skip(1)
        .filter(|one| !one.is_empty() && !one.starts_with(b"-"))
        .filter_map(|one| Path::new(OsStr::from_bytes(one)).file_stem())
        .map(OsStr::as_bytes);
    title
        .into_iter()
        .chain(after_m.map(|pair| pair[1]))
        .chain(joined_to_m)
        .chain(scripts)
        .any(|found| is_named(found, name))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, Command, Stdio};

    use tempfile::TempDir;

    use super::*;

    const ME: u32 = 501;

    fn running(name: &str) -> bool {
        MacApps.any_running(&[name.to_owned()]).unwrap()
    }

    /// A process of the test's own, stopped by its handle.
    struct Started(Child);

    impl Drop for Started {
        fn drop(&mut self) {
            // Both fail only when it is gone already.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Started {
        #[expect(clippy::disallowed_methods, reason = "a test starts what it looks for")]
        fn new(program: &Path, arguments: &[&str], folder: &Path) -> Started {
            let child = Command::new(program)
                .args(arguments)
                .current_dir(folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            Started(child)
        }

        /// Waits for the line that a script prints once it is as the test wants it.
        fn ready(mut self) -> Started {
            let mut line = String::new();
            let stdout = self.0.stdout.take().unwrap();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            self
        }
    }

    const PYTHON_SLEEPER: &str = "import time\nprint('ready', flush=True)\ntime.sleep(30)\n";

    fn python(folder: &TempDir, arguments: &[&str]) -> Started {
        Started::new(Path::new("/usr/bin/python3"), arguments, folder.path()).ready()
    }

    fn folder_with(script: &str, body: &str) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(script), body).unwrap();
        folder
    }

    fn unique(word: &str) -> String {
        format!("{word}{}", std::process::id())
    }

    #[test]
    fn detects_a_running_program() {
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_str().unwrap();
        assert!(running(own));
        assert!(running(&own.to_ascii_uppercase()));
        assert!(!running("NoSuch.app"));
        // Well below the 31 bytes the system keeps, as a name cut there would match.
        assert!(!running(&own[..10]));
    }

    #[test]
    fn detects_a_script_behind_its_interpreter() {
        let npm = folder_with("npm", PYTHON_SLEEPER);
        let script = npm.path().join("npm");
        let _npm = python(&npm, &[script.to_str().unwrap()]);
        let pip = folder_with("fakepip.py", PYTHON_SLEEPER);
        let _pip = python(&pip, &["-m", "fakepip"]);

        assert!(running("npm"));
        assert!(running("fakepip"));
        assert!(running("FakePip"));
    }

    #[test]
    fn detects_a_script_behind_an_option_with_a_value() {
        let name = unique("dcoption");
        let folder = folder_with(&name, PYTHON_SLEEPER);
        let _script = python(&folder, &["-W", "ignore", &name]);

        assert!(running(&name));
    }

    #[test]
    fn detects_a_tool_that_renames_itself() {
        let on_path = std::env::var_os("PATH").unwrap_or_default();
        let node = std::env::split_paths(&on_path)
            .map(|folder| folder.join("node"))
            .find(|file| file.is_file());
        // The same layout is read from a buffer in reads_a_title_written_over_the_arguments.
        let Some(node) = node else { return };
        let title = unique("dctitle");
        let body = format!(
            "process.title = '{title} install x';\nconsole.log('ready');\n\
             setTimeout(() => {{}}, 30000);\n"
        );
        let folder = folder_with("tool.js", &body);
        let _tool = Started::new(&node, &["tool.js", "install", "left-pad"], folder.path()).ready();

        assert!(running(&title));
    }

    /// A copy of `cat`, which waits for input. Signed again, because macOS kills a copy of one
    /// of its own programs.
    #[expect(clippy::disallowed_methods, reason = "signs the test's own copy")]
    fn copy_of_cat(file: &Path) {
        fs::copy("/bin/cat", file).unwrap();
        let mut sign = Command::new("/usr/bin/codesign");
        sign.args(["-f", "-s", "-"]).arg(file);
        assert!(sign.output().unwrap().status.success());
    }

    #[expect(clippy::disallowed_methods, reason = "removes the test's own copy")]
    fn remove_own(file: &Path) {
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn detects_a_deleted_running_executable() {
        let name = unique("DcGone");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(&name);
        copy_of_cat(&file);
        // Removed while macOS still checks a new program, it would be killed. It has passed
        // once it echoes.
        let mut echo = Started::new(&file, &[], folder.path());
        echo.0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"ready\n")
            .unwrap();
        let echo = echo.ready();

        remove_own(&file);

        let error = process::executable_path(echo.0.id() as i32).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOENT));
        assert!(running(&name));
        assert!(running(&format!("{}.app", name.to_ascii_lowercase())));
    }

    /// What a fake process answers: `Err` holds an error number.
    #[derive(Clone)]
    struct Fake {
        path: Result<&'static str, i32>,
        info: Result<(u32, &'static str), i32>,
        arguments: Result<Vec<&'static str>, i32>,
    }

    impl Fake {
        fn program(path: &'static str) -> Fake {
            Fake {
                path: Ok(path),
                info: Ok((ME, "")),
                arguments: Ok(Vec::new()),
            }
        }
    }

    struct Table(Vec<Fake>);

    impl Table {
        fn of(&self, pid: i32) -> &Fake {
            &self.0[pid as usize]
        }
    }

    impl ProcessTable for Table {
        fn ids(&self) -> io::Result<Vec<i32>> {
            Ok((0..self.0.len() as i32).collect())
        }

        fn path(&self, pid: i32) -> io::Result<PathBuf> {
            let path = self.of(pid).path.map(PathBuf::from);
            path.map_err(io::Error::from_raw_os_error)
        }

        fn info(&self, pid: i32) -> io::Result<ProcessInfo> {
            let info = self.of(pid).info.map(|(uid, name)| ProcessInfo {
                uid,
                name: name.into(),
                is_zombie: false,
            });
            info.map_err(io::Error::from_raw_os_error)
        }

        fn arguments(&self, pid: i32, buffer: &mut Vec<u8>) -> io::Result<()> {
            let arguments = self.of(pid).arguments.clone();
            *buffer = raw(&arguments.map_err(io::Error::from_raw_os_error)?);
            Ok(())
        }
    }

    /// Arguments as KERN_PROCARGS2 lays them out, with an environment after them.
    fn raw(arguments: &[&str]) -> Vec<u8> {
        let mut raw = (arguments.len() as i32).to_ne_bytes().to_vec();
        raw.extend(b"/usr/local/bin/node\0\0\0\0");
        for argument in arguments {
            raw.extend(argument.as_bytes());
            raw.push(0);
        }
        raw.extend(b"npm=environment\0");
        raw
    }

    fn seen(fakes: &[Fake], name: &str) -> Result<bool, PortError> {
        any_running_in(&Table(fakes.to_vec()), ME, &[name.to_owned()])
    }

    fn interpreted(arguments: &[&'static str], name: &str) -> bool {
        let fake = Fake {
            arguments: Ok(arguments.to_vec()),
            ..Fake::program("/usr/local/bin/node")
        };
        seen(&[fake], name).unwrap()
    }

    #[test]
    fn reads_a_title_written_over_the_arguments() {
        let renamed = ["npm install left-pad", "", "", ""];
        assert!(interpreted(&renamed, "npm"));
        assert!(!interpreted(&renamed, "left-pad"));
        assert!(!interpreted(&["", "", ""], "npm"));
    }

    #[test]
    fn reads_the_module_and_every_script() {
        assert!(interpreted(&["python3", "-m", "pip", "install"], "pip"));
        assert!(interpreted(&["python3", "-mpip"], "pip"));
        let option = ["node", "--max-old-space-size", "4096", "/x/bin/pnpm.cjs"];
        assert!(interpreted(&option, "pnpm"));
        assert!(interpreted(
            &["node", "--trace-warnings", "/x/bin/NPM"],
            "npm"
        ));
        let options = ["python3", "-X", "utf8", "-W", "ignore", "/x/pip3"];
        assert!(interpreted(&options, "pip3"));
        assert!(interpreted(&["node", "a.js", "b.js", "/x/npm"], "npm"));
        assert!(!interpreted(&["npm", "x"], "npm2"));
        assert!(!interpreted(&["node", "--npm"], "npm"));
    }

    #[test]
    fn does_not_trust_the_argument_count() {
        for count in [i32::MAX, -1, 0] {
            let mut buffer = raw(&["node", "/x/npm"]);
            buffer[..4].copy_from_slice(&count.to_ne_bytes());
            let found = parse_arguments(&buffer).unwrap();
            assert!(found.len() <= 6, "{count}: {found:?}");
        }
        for broken in [&b""[..], b"\x01\0\0", b"\x01\0\0\0no end"] {
            assert_eq!(parse_arguments(broken), None);
        }
        assert_eq!(parse_arguments(b"\x05\0\0\0/bin/x\0\0"), Some(Vec::new()));
    }

    #[test]
    fn reads_no_arguments_of_a_program_that_is_no_interpreter() {
        let fake = Fake {
            arguments: Ok(vec!["cat", "/x/npm"]),
            ..Fake::program("/bin/cat")
        };
        assert_eq!(seen(&[fake], "npm"), Ok(false));
        let interpreters = ["bun", "deno", "Python", "python3.13", "pypy", "PyPy3.10"];
        for interpreter in interpreters {
            let path: &'static str = format!("/x/{interpreter}").leak();
            let fake = Fake {
                arguments: Ok(vec!["x", "/x/npm"]),
                ..Fake::program(path)
            };
            assert_eq!(seen(&[fake], "npm"), Ok(true), "{interpreter}");
        }
    }

    #[test]
    fn matches_whole_names_only() {
        let uvicorn = [Fake::program("/x/uvicorn")];
        assert_eq!(seen(&uvicorn, "uv"), Ok(false));
        let chrome = [Fake::program(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        )];
        assert_eq!(seen(&chrome, "Chrome.app"), Ok(false));
        assert_eq!(seen(&chrome, "google chrome.APP"), Ok(true));
    }

    #[test]
    fn matches_a_name_that_goes_on_after_a_dash() {
        let file = |path, name| seen(&[Fake::program(path)], name).unwrap();
        assert!(file("/x/rust-analyzer-2026-12-21", "rust-analyzer"));
        assert!(file(
            "/x/Rust-Analyzer-aarch64-apple-darwin",
            "rust-analyzer"
        ));
        assert!(file("/x/cargo-watch", "cargo"));
        assert!(!file("/x/uvicorn", "uv"));
        assert!(!file("/x/pip3", "pip"));
        assert!(!file("/x/rust", "rust-analyzer"));
        assert!(!file("/x/my-cargo", "cargo"));
        // A bundle is named exactly.
        assert!(!file("/x/Firefox.app-old/firefox", "Firefox.app"));
        assert!(!file("/x/Firefox-beta.app/firefox", "Firefox.app"));

        assert!(interpreted(&["node", "/x/npm-cli.js"], "npm"));
        assert!(interpreted(&["npm-cli install"], "npm"));
        assert!(interpreted(&["python3", "-m", "pip-run"], "pip"));
        assert!(interpreted(&["python3", "-mpip-run"], "pip"));
        assert!(!interpreted(&["node", "/x/uvicorn"], "uv"));
        assert!(!interpreted(&["python3", "-m", "pip3"], "pip"));
    }

    #[test]
    fn matches_a_deleted_name_that_goes_on_after_a_dash() {
        let gone = |process| Fake {
            path: Err(libc::ENOENT),
            info: Ok((ME, process)),
            arguments: Ok(Vec::new()),
        };
        let analyzer = [gone("rust-analyzer-2026-12-21")];
        assert_eq!(seen(&analyzer, "rust-analyzer"), Ok(true));
        assert_eq!(seen(&[gone("uvicorn")], "uv"), Ok(false));
        assert_eq!(seen(&[gone("Firefox-beta")], "Firefox.app"), Ok(false));
    }

    #[test]
    fn matches_a_deleted_executable_by_its_process_name() {
        let gone = Fake {
            path: Err(libc::ENOENT),
            info: Ok((ME, "Google Chrome")),
            arguments: Ok(Vec::new()),
        };
        assert_eq!(
            seen(std::slice::from_ref(&gone), "Google Chrome.app"),
            Ok(true)
        );
        assert_eq!(seen(std::slice::from_ref(&gone), "Chrome.app"), Ok(false));
        let node = Fake {
            info: Ok((ME, "node")),
            arguments: Ok(vec!["npm ci"]),
            ..gone
        };
        assert_eq!(seen(&[node], "npm"), Ok(true));
    }

    #[test]
    fn passes_over_ended_processes_and_those_of_others() {
        let unreadable = |path, info| Fake {
            path: Err(path),
            info,
            arguments: Err(libc::EINVAL),
        };
        let fakes = [
            unreadable(libc::ESRCH, Err(libc::ESRCH)),
            unreadable(libc::EPERM, Err(libc::EPERM)),
            unreadable(libc::ENOENT, Err(libc::EPERM)),
            unreadable(libc::EPERM, Ok((ME + 1, "uv"))),
            // Another user's interpreter, and one that ended before its arguments were read.
            Fake {
                info: Err(libc::EPERM),
                arguments: Err(libc::EINVAL),
                ..Fake::program("/x/node")
            },
            Fake {
                info: Err(libc::ESRCH),
                arguments: Err(libc::EINVAL),
                ..Fake::program("/x/node")
            },
        ];
        assert_eq!(seen(&fakes, "uv"), Ok(false));
    }

    #[test]
    fn fails_when_an_own_process_cannot_be_read() {
        let hidden = Fake {
            path: Err(libc::EPERM),
            info: Ok((ME, "x")),
            arguments: Ok(Vec::new()),
        };
        let silent = Fake {
            arguments: Err(libc::EINVAL),
            ..Fake::program("/x/node")
        };
        let odd = Fake {
            path: Err(libc::EIO),
            info: Err(libc::EIO),
            arguments: Ok(Vec::new()),
        };
        for fake in [hidden, silent, odd] {
            assert!(matches!(seen(&[fake], "uv"), Err(PortError::Other(_))));
        }
    }

    #[test]
    fn asks_nothing_when_no_name_is_given() {
        let odd = Fake {
            path: Err(libc::EIO),
            info: Err(libc::EIO),
            arguments: Ok(Vec::new()),
        };
        assert_eq!(any_running_in(&Table(vec![odd]), ME, &[]), Ok(false));
    }
}
