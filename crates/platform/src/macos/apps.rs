//! Sees which programs run, and from where.
//!
//! Missing a running program would let its cache or a build folder be removed, so whatever
//! cannot be read of a process of this user is an error. A program that starts after the list
//! was made is not seen.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use desilt_core::ports::{PortError, RunningApps};

use super::command_line::{self, CommandLine};
use super::folders;
use super::paths::effective_user;
use super::process::{self, ProcessInfo};

/// How often something of a process is read before that counts as a failure. A process that is
/// ending or starting another program cannot be read for a moment.
const ATTEMPTS: u32 = 10;
const PAUSE: Duration = Duration::from_millis(2);
/// Programs that run a script, so that their own name tells nothing. So does every name that
/// begins with one of [`PYTHONS`]. `brew` is a script of `bash` that runs one of `ruby`, and
/// `bun.exe` is what npm installs as Bun, also on a Mac.
const INTERPRETERS: [&str; 6] = ["node", "bun", "bun.exe", "deno", "ruby", "bash"];
const PYTHONS: [&str; 3] = ["python", "pypy", "graalpy"];

/// The processes of this Mac.
///
/// A name ending in `.app` matches any part of the path of a running executable, or else the
/// process name without the `.app`. Any other name matches the file name or the process name,
/// also when that goes on after a `-`, as in `rust-analyzer-2026-12-21`. Behind an interpreter
/// the arguments are matched in the same way. Names compare without ASCII case.
///
/// A program works in a project when its current folder lies in it, or when one of its arguments
/// leads into it: `node app/server.js` takes its packages from `app`, wherever it was started.
/// The name of the program is matched in the same way, and also when a version follows it, as
/// `python3.13` does `python`.
///
/// The system keeps 31 bytes of a process name. A longer name, and the bundle of a longer one,
/// is therefore found by the path alone, and not once the file is removed. Nor is it when the
/// path is that of another hard link. A longer name that begins with a wanted one and a `-`
/// still matches.
///
/// An application built on Electron can run a script as `node` does. It is not seen as an
/// interpreter.
///
/// A process works from inside a folder when the file it runs is in it. A process of this user
/// also does when the path it was run from leads into it, or one of its arguments does. A
/// framework python names the path it was run from in `__PYVENV_LAUNCHER__`; no other part of the
/// environment is looked at. The process that asks is left out.
///
/// A relative path is followed from the current folder of the process. So it leads elsewhere once
/// the process has changed that folder. No argument is seen that a process has written over, and
/// none that spells the path in another way, as through a link. A process that only has a file in
/// the folder open is not seen either.
///
/// The current folder is read only of a program with a wanted name, and of one that was given
/// something relative. One that has been removed is still told by its last path, so it is no
/// error. Test: a_removed_current_folder_keeps_its_last_path.
pub struct MacApps;

impl RunningApps for MacApps {
    fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
        any_running_in(&System, effective_user(), names)
    }

    fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError> {
        // The system's ids are positive and fit.
        let asking = std::process::id() as i32;
        any_running_from_in(&System, effective_user(), asking, folders)
    }

    fn any_working_in(&self, names: &[String], project: &Path) -> Result<bool, PortError> {
        // The system's ids are positive and fit.
        let asking = std::process::id() as i32;
        let search = Search {
            table: &System,
            user: effective_user(),
        };
        any_working_in_of(&search, asking, names, project)
    }
}

/// What is read about processes, so that tests can stand in for the system.
trait ProcessTable {
    fn ids(&self) -> io::Result<Vec<i32>>;
    fn path(&self, pid: i32) -> io::Result<PathBuf>;
    fn info(&self, pid: i32) -> io::Result<ProcessInfo>;
    fn arguments(&self, pid: i32, buffer: &mut Vec<u8>) -> io::Result<()>;
    fn current_folder(&self, pid: i32) -> io::Result<PathBuf>;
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

    fn current_folder(&self, pid: i32) -> io::Result<PathBuf> {
        process::current_folder(pid)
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
    let search = Search { table, user };
    search.any_process(|pid, buffer| search.runs(pid, names, buffer))
}

/// `asking` is the id of this process, which does not count.
fn any_working_in_of(
    search: &Search<'_>,
    asking: i32,
    names: &[String],
    project: &Path,
) -> Result<bool, PortError> {
    if names.is_empty() {
        return Ok(false);
    }
    let wanted = Wanted {
        names,
        matches: is_named_or_versioned,
    };
    let projects = [project.to_owned()];
    search.any_process(|pid, buffer| {
        Ok(pid != asking && search.works_in(pid, (&wanted, &projects), buffer)?)
    })
}

/// `asking` is the id of this process, which does not count.
fn any_running_from_in(
    table: &dyn ProcessTable,
    user: u32,
    asking: i32,
    folders: &[PathBuf],
) -> Result<bool, PortError> {
    if folders.is_empty() {
        return Ok(false);
    }
    let search = Search { table, user };
    search.any_process(|pid, buffer| Ok(pid != asking && search.runs_from(pid, folders, buffer)?))
}

/// The names of what a process runs. Both count, as neither is always there or right: the system
/// gives the path of whichever hard link was looked up last, and none once the file is removed.
struct Program {
    /// `None` when its file has been removed, as an update does.
    path: Option<PathBuf>,
    /// The name it was started under, cut after 31 bytes. `None` for another user's process.
    process: Option<Vec<u8>>,
}

impl Program {
    fn names(&self) -> impl Iterator<Item = &[u8]> {
        let file = self.path.as_deref().and_then(Path::file_name);
        file.map(OsStr::as_bytes)
            .into_iter()
            .chain(self.process.as_deref())
    }

    fn is_called(&self, name: &str, matches: Matches) -> bool {
        let Some(stem) = app_stem(name) else {
            return self.names().any(|found| matches(found, name));
        };
        let mut parts = self.path.iter().flat_map(|path| path.components());
        parts.any(|part| same(part.as_os_str().as_bytes(), name))
            || self
                .process
                .as_deref()
                .is_some_and(|process| same(process, stem))
    }

    fn is_interpreter(&self) -> bool {
        self.names().any(is_interpreter_name)
    }
}

fn is_interpreter_name(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    let is_one = INTERPRETERS.iter().any(|one| name == one.as_bytes());
    is_one || PYTHONS.iter().any(|one| name.starts_with(one.as_bytes()))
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

/// Whether `found` is `name`, or goes on after it with a version, as `python3.13` does after
/// `python`. Or whether [`is_named`] says so.
fn is_named_or_versioned(found: &[u8], name: &str) -> bool {
    if is_named(found, name) {
        return true;
    }
    let Some((start, rest)) = found.split_at_checked(name.len()) else {
        return false;
    };
    same(start, name) && is_version(rest) && app_stem(name).is_none()
}

/// Whether `text` is of digits and dots, which one or two letters may follow: CPython puts `t`
/// behind the version of a build without its global lock, and `d` behind that of one for debugging.
fn is_version(text: &[u8]) -> bool {
    let is_number = |text: &[u8]| {
        let mut bytes = text.iter();
        !text.is_empty() && bytes.all(|&byte| byte.is_ascii_digit() || byte == b'.')
    };
    let builds = [&b""[..], b"t", b"d", b"td"];
    let mut numbers = builds.iter().filter_map(|build| text.strip_suffix(*build));
    numbers.any(is_number)
}

/// How the name of something found is held against a wanted one.
type Matches = fn(&[u8], &str) -> bool;

/// The names that are looked for, and how one that is found is held against them.
struct Wanted<'a> {
    names: &'a [String],
    matches: Matches,
}

/// One look through the processes.
struct Search<'a> {
    table: &'a dyn ProcessTable,
    user: u32,
}

impl Search<'_> {
    /// Whether `matches` holds for any process. It gets a buffer to read arguments into.
    fn any_process(
        &self,
        mut matches: impl FnMut(i32, &mut Vec<u8>) -> io::Result<bool>,
    ) -> Result<bool, PortError> {
        let ids = self.table.ids().map_err(|error| {
            PortError::Other(format!("cannot list the running programs: {error}"))
        })?;
        let mut buffer = Vec::new();
        for pid in ids {
            let found = matches(pid, &mut buffer).map_err(|error| {
                PortError::Other(format!("cannot see what process {pid} runs: {error}"))
            })?;
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `pid` runs any of `names`.
    fn runs(&self, pid: i32, names: &[String], buffer: &mut Vec<u8>) -> io::Result<bool> {
        let Some(program) = self.settled(pid, || self.program(pid))? else {
            return Ok(false);
        };
        let wanted = Wanted {
            names,
            matches: is_named,
        };
        self.is_one_of((pid, &program), &wanted, buffer)
    }

    /// Whether `pid`, which runs `program`, is called a wanted name, or is an interpreter that
    /// runs one.
    fn is_one_of(
        &self,
        (pid, program): (i32, &Program),
        wanted: &Wanted<'_>,
        buffer: &mut Vec<u8>,
    ) -> io::Result<bool> {
        let mut names = wanted.names.iter();
        if names.any(|name| program.is_called(name, wanted.matches)) {
            return Ok(true);
        }
        if !program.is_interpreter() {
            return Ok(false);
        }
        let Some(line) = self.command_line(pid, buffer)? else {
            return Ok(false);
        };
        let mut names = wanted.names.iter();
        Ok(names.any(|name| is_script(&line.arguments, name, wanted.matches)))
    }

    /// Whether `pid` runs a wanted name, with its current folder in one of `projects` or with an
    /// argument that leads into one.
    fn works_in(
        &self,
        pid: i32,
        (wanted, projects): (&Wanted<'_>, &[PathBuf]),
        buffer: &mut Vec<u8>,
    ) -> io::Result<bool> {
        let Some(program) = self.settled(pid, || self.program(pid))? else {
            return Ok(false);
        };
        if !self.is_one_of((pid, &program), wanted, buffer)? {
            return Ok(false);
        }
        // Only this user's can be read, and only they can be expected to work in its projects.
        if !self.is_own_and_alive(pid)? {
            return Ok(false);
        }
        let Some(current) = self.settled(pid, || self.table.current_folder(pid))? else {
            return Ok(false);
        };
        if folders::lies_in(&current, projects) {
            return Ok(true);
        }
        let line = self.command_line(pid, buffer)?;
        Ok(line.is_some_and(|line| line.leads_into(projects, &current)))
    }

    /// Whether `pid` works from inside any of `folders`.
    fn runs_from(&self, pid: i32, folders: &[PathBuf], buffer: &mut Vec<u8>) -> io::Result<bool> {
        let Some(program) = self.settled(pid, || self.program(pid))? else {
            return Ok(false);
        };
        let path = program.path.as_deref();
        if path.is_some_and(|path| folders::lies_in(path, folders)) {
            return Ok(true);
        }
        // Only those of this user can be read, and only they can be expected to use its caches.
        if !self.is_own_and_alive(pid)? {
            return Ok(false);
        }
        let Some(line) = self.command_line(pid, buffer)? else {
            return Ok(false);
        };
        let current = if line.has_relative_paths() {
            self.settled(pid, || self.table.current_folder(pid))?
        } else {
            Some(PathBuf::from("/"))
        };
        Ok(current.is_some_and(|current| {
            line.was_run_from(folders, &current) || line.leads_into(folders, &current)
        }))
    }

    /// How `pid` was run, read into `buffer`. `None` when the process can be passed over.
    fn command_line<'b>(
        &self,
        pid: i32,
        buffer: &'b mut Vec<u8>,
    ) -> io::Result<Option<CommandLine<'b>>> {
        let read = self.settled(pid, || self.table.arguments(pid, buffer))?;
        if read.is_none() {
            return Ok(None);
        }
        let line = command_line::parse(buffer)
            .ok_or_else(|| io::Error::other("its arguments make no sense"))?;
        Ok(Some(line))
    }

    fn program(&self, pid: i32) -> io::Result<Program> {
        let path = match self.table.path(pid) {
            Ok(path) => Some(path),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => None,
            Err(error) => return Err(error),
        };
        let process = match self.table.info(pid) {
            Ok(info) => Some(info.name),
            // It has ended, or is another user's, and then the path is what there is to go by.
            Err(error) if matches!(error.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) => None,
            Err(error) => return Err(error),
        };
        Ok(Program { path, process })
    }

    /// What `read` gives for `pid`. `None` when the process can be passed over: it has ended,
    /// or it cannot be read and is another user's.
    ///
    /// `EPERM` is always an error here. It does not tell whose the process is, as a sandbox that
    /// hides other processes answers so for those of this user too.
    /// Test: a_sandbox_that_hides_processes_is_an_error.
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
            if error.raw_os_error() == Some(libc::EPERM) {
                return Err(error);
            }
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

/// Whether the arguments of an interpreter say that it runs `name`: as the first word of a
/// title it gave itself, as the module after `-m`, or as a script. Every argument that is no
/// option counts as one, since options before the script may take values.
fn is_script(arguments: &[&[u8]], name: &str, matches: Matches) -> bool {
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
        .any(|found| matches(found, name))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::symlink;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    use tempfile::TempDir;

    use super::*;
    use crate::macos::command_line::tests::laid_out;

    const ME: u32 = 501;

    fn running(name: &str) -> bool {
        MacApps.any_running(&[name.to_owned()]).unwrap()
    }

    // The names under which macOS has run each kind of Python on GitHub's Mac. PyPy and GraalPy
    // have names of their own, which `python` does not stand for.
    #[test]
    fn every_kind_of_python_working_in_a_project_holds_its_environment() {
        let rules = desilt_core::rule::embedded_projects();
        let venv = desilt_core::rule::find_project(&rules, "python-venv").unwrap();

        let cpython = [
            "Python",
            "PythonT",
            "python3.8",
            "python3.15t",
            "python3.15d",
        ];
        for found in cpython.into_iter().chain(["pypy3.12", "graalpy"]) {
            let stands = |name: &String| is_named_or_versioned(found.as_bytes(), name);
            assert!(venv.running.iter().any(stands), "{found:?}");
        }
    }

    // `npm install --global bun` puts the program there under this name, also on a Mac.
    #[test]
    fn bun_from_npm_working_in_a_project_holds_what_can_be_made_with_it() {
        let rules = desilt_core::rule::embedded_projects();
        for id in ["node-modules", "next-build"] {
            let rule = desilt_core::rule::find_project(&rules, id).unwrap();
            let stands = |name: &String| is_named_or_versioned(b"bun.exe", name);
            assert!(rule.running.iter().any(stands), "{id}");
        }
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
            let mut command = Command::new(program);
            command.args(arguments).current_dir(folder);
            Started::spawn(&mut command)
        }

        /// It waits for input until it is stopped.
        fn spawn(command: &mut Command) -> Started {
            let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
            Started(command.spawn().unwrap())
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
        // Names of its own, so that a real `npm` cannot make this pass.
        let (tool, module) = (unique("npm"), unique("fakepip"));
        let npm = folder_with(&tool, PYTHON_SLEEPER);
        let script = npm.path().join(&tool);
        let _npm = python(&npm, &[script.to_str().unwrap()]);
        let pip = folder_with(&format!("{module}.py"), PYTHON_SLEEPER);
        let _pip = python(&pip, &["-m", &module]);

        assert!(running(&tool));
        assert!(running(&module));
        assert!(running(&module.to_ascii_uppercase()));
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
    #[ignore = "runs a freshly signed program, which macOS has to check; CI runs it"]
    fn detects_a_deleted_running_executable() {
        let name = unique("DcGone");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(&name);
        copy_of_cat(&file);
        // Removed while macOS still checks a new program, it would be killed. It has passed
        // once it echoes.
        let echo = echoing(&file);

        remove_own(&file);

        let error = process::executable_path(echo.0.id() as i32).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOENT));
        assert!(running(&name));
        assert!(running(&format!("{}.app", name.to_ascii_lowercase())));
    }

    /// Starts a copy of `cat` and waits until it echoes.
    fn echoing(file: &Path) -> Started {
        let folder = file.parent().unwrap();
        let mut echo = Started::new(file, &[], folder);
        let stdin = echo.0.stdin.as_mut().unwrap();
        stdin.write_all(b"ready\n").unwrap();
        echo.ready()
    }

    /// A signed copy of `cat` at `first`, under `folder`, that is also named `second`.
    fn linked(folder: &Path, first: &str, second: &str) -> (PathBuf, PathBuf) {
        let (first, second) = (folder.join(first), folder.join(second));
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::create_dir_all(second.parent().unwrap()).unwrap();
        copy_of_cat(&first);
        // After signing, which writes a new file.
        fs::hard_link(&first, &second).unwrap();
        (first, second)
    }

    /// The system gives the path of the name it looked up last, so a mere `stat` of the other
    /// name changes what a running program seems to be. pnpm 12 is one file named `pnpm`, `pn`,
    /// `pnpx` and `pnx`.
    #[test]
    #[ignore = "runs a freshly signed program, which macOS has to check; CI runs it"]
    fn a_program_is_seen_after_its_other_name_was_looked_at() {
        let folder = tempfile::tempdir().unwrap();
        let (name, other) = (unique("dcpnpm"), unique("dcpnpx"));
        let (first, second) = linked(folder.path(), &name, &other);
        let _own = echoing(&first);

        fs::metadata(&first).unwrap();
        assert!(running(&name));
        fs::metadata(&second).unwrap();
        assert!(running(&name), "after a stat of the other name");
    }

    /// Chromium links its main executable into `X.app.bundle`, in a `code_sign_clone` folder.
    #[test]
    #[ignore = "runs a freshly signed program, which macOS has to check; CI runs it"]
    fn a_bundle_is_seen_after_its_clone_was_looked_at() {
        let folder = tempfile::tempdir().unwrap();
        let app = unique("Dc Browser");
        let (first, second) = linked(
            folder.path(),
            &format!("{app}.app/Contents/MacOS/{app}"),
            &format!("clone/{app}.app.bundle/Contents/MacOS/{app}"),
        );
        let _own = echoing(&first);

        fs::metadata(&first).unwrap();
        assert!(running(&format!("{app}.app")));
        fs::metadata(&second).unwrap();
        assert!(running(&format!("{app}.app")), "after a stat of the clone");
    }

    /// What a fake process answers: `Err` holds an error number.
    #[derive(Clone)]
    struct Fake {
        path: Result<&'static str, i32>,
        info: Result<(u32, &'static str), i32>,
        arguments: Result<Vec<&'static str>, i32>,
        /// The path that is kept in front of the arguments.
        run_as: &'static str,
        /// One more entry of the environment, after the others.
        environment: &'static str,
        /// Its current folder.
        folder: Result<&'static str, i32>,
    }

    const ELSEWHERE: &str = "/usr/local/bin/node";

    impl Fake {
        fn program(path: &'static str) -> Fake {
            Fake {
                path: Ok(path),
                info: Ok((ME, "")),
                arguments: Ok(Vec::new()),
                run_as: ELSEWHERE,
                environment: "",
                folder: Err(libc::EIO),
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
            let fake = self.of(pid);
            let arguments = fake.arguments.clone();
            let arguments = arguments.map_err(io::Error::from_raw_os_error)?;
            *buffer = laid_out(fake.run_as, &arguments);
            buffer.extend(fake.environment.as_bytes());
            buffer.push(0);
            Ok(())
        }

        fn current_folder(&self, pid: i32) -> io::Result<PathBuf> {
            let folder = self.of(pid).folder.map(PathBuf::from);
            folder.map_err(io::Error::from_raw_os_error)
        }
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

    /// The installer writes the file that marks a browser as installed last, so what it has
    /// unpacked may not be removed under it.
    #[test]
    fn the_playwright_rule_sees_an_install_under_way() {
        let rules = desilt_core::rule::embedded();
        let rule = desilt_core::rule::find(&rules, "playwright-browsers").unwrap();
        let installer = [
            "/p/node_modules/.bin/playwright",
            "/p/node_modules/playwright-core/lib/server/registry/oopBrowserDownload.js",
            "/p/node_modules/playwright-core/lib/server/registry/oopDownloadBrowserMain.js",
        ];
        for script in installer {
            let fake = Fake {
                arguments: Ok(vec!["node", script]),
                ..Fake::program(ELSEWHERE)
            };
            let seen = any_running_in(&Table(vec![fake]), ME, &rule.safety.running);
            assert_eq!(seen, Ok(true), "{script}");
        }
    }

    /// `brew` is a `bash` script that ends up running a `ruby` one.
    #[test]
    fn sees_brew_behind_bash_and_ruby() {
        let ruby = "/opt/homebrew/Library/Homebrew/vendor/portable-ruby/current/bin/ruby";
        let script = "/opt/homebrew/Library/Homebrew/brew.sh";
        let brew = "/opt/homebrew/bin/brew";
        let library = "/opt/homebrew/Library/Homebrew/brew.rb";
        let options = ["-W1", "--disable=gems,rubyopt"];
        let runs = [
            ("/bin/bash", vec!["/bin/bash", "-p", brew, "install", "x"]),
            ("/bin/bash", vec!["/bin/bash", "-p", script, "install", "x"]),
            (
                ruby,
                vec!["ruby", options[0], options[1], library, "install", "x"],
            ),
        ];
        for (path, arguments) in runs {
            let fake = Fake {
                arguments: Ok(arguments.clone()),
                ..Fake::program(path)
            };
            assert_eq!(seen(&[fake], "brew"), Ok(true), "{arguments:?}");
        }
    }

    #[test]
    fn does_not_take_another_bash_script_for_brew() {
        let fake = Fake {
            arguments: Ok(vec!["/bin/bash", "/x/brewery.sh", "brewing"]),
            ..Fake::program("/bin/bash")
        };
        assert_eq!(seen(&[fake], "brew"), Ok(false));
    }

    /// The name a Gradle daemon runs under.
    #[test]
    fn sees_java_by_the_path_of_its_program() {
        let fake = [Fake::program("/Library/Java/x/Contents/Home/bin/java")];
        assert_eq!(seen(&fake, "java"), Ok(true));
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
    fn reads_no_arguments_of_a_program_that_is_no_interpreter() {
        let fake = Fake {
            arguments: Ok(vec!["cat", "/x/npm"]),
            ..Fake::program("/bin/cat")
        };
        assert_eq!(seen(&[fake], "npm"), Ok(false));
        let scripts = ["bun", "bun.exe", "deno"];
        let pythons = ["Python", "python3.13", "pypy", "PyPy3.10", "graalpy"];
        for interpreter in scripts.into_iter().chain(pythons) {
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
    fn matches_the_process_name_as_well_as_the_path() {
        let called = |path, process| Fake {
            info: Ok((ME, process)),
            ..Fake::program(path)
        };
        assert_eq!(seen(&[called("/x/pnpx", "pnpm")], "pnpm"), Ok(true));
        let clone = [called("/x/Edge.app.bundle/y", "Edge")];
        assert_eq!(seen(&clone, "edge.app"), Ok(true));
        assert_eq!(seen(&clone, "Edg.app"), Ok(false));
        let interpreter = Fake {
            arguments: Ok(vec!["x", "/x/npm"]),
            ..called("/x/other", "node")
        };
        assert_eq!(seen(&[interpreter], "npm"), Ok(true));
        // Another user's process still shows its path.
        let foreign = Fake {
            info: Err(libc::EPERM),
            ..Fake::program("/x/uv")
        };
        assert_eq!(seen(&[foreign], "uv"), Ok(true));
    }

    #[test]
    fn matches_a_deleted_name_that_goes_on_after_a_dash() {
        let gone = |process| Fake {
            path: Err(libc::ENOENT),
            info: Ok((ME, process)),
            arguments: Ok(Vec::new()),
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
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
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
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
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        let fakes = [
            unreadable(libc::ESRCH, Err(libc::ESRCH)),
            unreadable(libc::ENOENT, Err(libc::EPERM)),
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
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        let silent = Fake {
            arguments: Err(libc::EINVAL),
            ..Fake::program("/x/node")
        };
        let odd = Fake {
            path: Err(libc::EIO),
            info: Err(libc::EIO),
            arguments: Ok(Vec::new()),
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        // A sandbox that hides other processes answers so for those of this user too.
        let sandboxed = Fake {
            path: Err(libc::EPERM),
            info: Err(libc::EPERM),
            arguments: Ok(Vec::new()),
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        let unnamed = Fake {
            info: Err(libc::EIO),
            ..Fake::program("/x/cat")
        };
        for fake in [hidden, silent, odd, sandboxed, unnamed] {
            assert!(matches!(seen(&[fake], "uv"), Err(PortError::Other(_))));
        }
    }

    /// Set for the run of this test that looks from inside a sandbox.
    const SANDBOXED: &str = "DC_TEST_SANDBOXED";

    #[test]
    #[expect(clippy::disallowed_methods, reason = "runs this test again, sandboxed")]
    fn a_sandbox_that_hides_processes_is_an_error() {
        if std::env::var_os(SANDBOXED).is_some() {
            let looked = MacApps.any_running(&[unique("nosuch")]);
            let Err(PortError::Other(text)) = &looked else {
                panic!("{looked:?}");
            };
            assert!(text.contains("cannot see what process"), "{text}");
            return;
        }
        let name = "macos::apps::tests::a_sandbox_that_hides_processes_is_an_error";
        let profile = "(version 1)(allow default)(deny process-info* (target others))";
        let ran = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", profile])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env(SANDBOXED, "1")
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success(), "{printed}");
        assert!(printed.contains("1 passed"), "{printed}");
    }

    fn runs_from(folder: &Path) -> bool {
        MacApps.any_running_from(&[folder.to_owned()]).unwrap()
    }

    /// Says when it runs, and then waits.
    const SHELL_SLEEPER: &str = "echo ready; read line";

    /// `bash` waiting, with `argument` among its arguments.
    fn shell_given(argument: &str) -> Started {
        let arguments = ["-c", SHELL_SLEEPER, argument];
        Started::new(Path::new("/bin/bash"), &arguments, Path::new("/")).ready()
    }

    /// Set for the run of this test binary that only waits.
    const WAITING: &str = "DC_TEST_WAITING";

    /// Waits for input, and says so, when this run is to do only that.
    fn waited_as_asked() -> bool {
        if std::env::var_os(WAITING).is_none() {
            return false;
        }
        io::stdin().read_line(&mut String::new()).unwrap();
        true
    }

    /// `program`, a name of this test binary, to run `test` again and only wait. Its first
    /// argument is not its path.
    #[expect(clippy::disallowed_methods, reason = "runs this test again, to wait")]
    fn waiting(program: &Path, test: &str) -> Command {
        let mut command = Command::new(program);
        let name = format!("macos::apps::tests::{test}");
        command.arg0("waiting").args(["--exact", &name]);
        command.env(WAITING, "1");
        command
    }

    /// Started through a link, so that only the path of its file leads where this binary is.
    #[test]
    fn sees_a_program_inside_the_folder() {
        if waited_as_asked() {
            return;
        }
        let own = std::env::current_exe().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let link = folder.path().join("linked");
        symlink(&own, &link).unwrap();
        let mut command = waiting(&link, "sees_a_program_inside_the_folder");

        let child = Started::spawn(&mut command);

        // Asked of this one process, as others of the binary may be running.
        let table = Search {
            table: &System,
            user: effective_user(),
        };
        let folders = [own.parent().unwrap().to_owned()];
        let pid = child.0.id() as i32;
        assert!(table.runs_from(pid, &folders, &mut Vec::new()).unwrap());
    }

    /// As the python of a framework build, started from an environment in a cache: its file,
    /// the path it was run from and its arguments are all elsewhere.
    #[test]
    fn sees_a_launcher_named_in_the_environment() {
        if waited_as_asked() {
            return;
        }
        let own = std::env::current_exe().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let mut command = waiting(&own, "sees_a_launcher_named_in_the_environment");
        command.env("__PYVENV_LAUNCHER__", folder.path().join("bin/python"));

        let _child = Started::spawn(&mut command);

        assert!(runs_from(folder.path()));
    }

    /// As a tool that `uvx` installed does: its python is a link to one elsewhere.
    #[test]
    fn sees_an_interpreter_started_through_a_link_in_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let python = folder.path().join("bin/python");
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        symlink("/bin/bash", &python).unwrap();

        let shell = Started::new(&python, &["-c", SHELL_SLEEPER], folder.path()).ready();

        let file = process::executable_path(shell.0.id() as i32).unwrap();
        assert_eq!(file, Path::new("/bin/bash"));
        assert!(runs_from(folder.path()));
    }

    /// A process that has renamed itself may show the folder nowhere else.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "a test starts what it looks for")]
    fn sees_a_program_by_the_path_it_was_run_from() {
        let folder = tempfile::tempdir().unwrap();
        let python = folder.path().join("python");
        symlink("/bin/bash", &python).unwrap();
        let mut command = Command::new(&python);
        command.arg0("renamed").args(["-c", SHELL_SLEEPER]);

        let _shell = Started::spawn(&mut command).ready();

        assert!(runs_from(folder.path()));
    }

    /// `app/.venv/bin/python server.py` in the folder around a project. The python of uv shows
    /// the environment nowhere else.
    #[test]
    fn sees_a_program_run_by_a_relative_path_from_outside() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        fs::create_dir(root.join("app")).unwrap();
        symlink("/bin/bash", root.join("app/python")).unwrap();

        let arguments = ["-c", SHELL_SLEEPER];
        let _shell = Started::new(Path::new("app/python"), &arguments, &root).ready();

        assert!(runs_from(&root.join("app")));
        assert!(!runs_from(&root.join("other")));
    }

    #[test]
    fn sees_a_program_that_reads_a_file_given_by_a_relative_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        fs::write(root.join("target/run.log"), "ready\n").unwrap();

        let arguments = ["-f", "target/run.log"];
        let _tail = Started::new(Path::new("/usr/bin/tail"), &arguments, &root).ready();

        assert!(runs_from(&root.join("target")));
        assert!(!runs_from(&root.join("other")));
    }

    #[test]
    fn sees_a_folder_named_in_an_option() {
        let folder = tempfile::tempdir().unwrap();
        let _shell = shell_given(&format!("--dir={}", folder.path().display()));

        assert!(runs_from(folder.path()));
    }

    #[test]
    fn does_not_take_a_longer_name_for_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let longer = folder.path().join("uv-old");
        let _shell = shell_given(&format!("{}/tool", longer.display()));

        assert!(!runs_from(&folder.path().join("uv")));
        assert!(runs_from(&longer));
    }

    /// Set, to the folder to ask about, for the run of this test that names it.
    const ASKING: &str = "DC_TEST_ASKING";

    #[test]
    #[expect(clippy::disallowed_methods, reason = "runs this test again, to ask")]
    fn ignores_the_process_that_asks() {
        if let Some(folder) = std::env::var_os(ASKING) {
            assert!(std::env::args_os().any(|one| one == folder));
            assert!(!runs_from(Path::new(&folder)));
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let name = "macos::apps::tests::ignores_the_process_that_asks";
        let ran = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--skip"])
            .arg(folder.path())
            .env(ASKING, folder.path())
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success(), "{printed}");
        assert!(printed.contains("1 passed"), "{printed}");
    }

    /// An id that no fake process has.
    const NOBODY: i32 = -1;

    fn inside(fake: Fake, folder: &str) -> Result<bool, PortError> {
        any_running_from_in(&Table(vec![fake]), ME, NOBODY, &[folder.into()])
    }

    /// `cat`, given `arguments` in a folder where nothing of the tests is.
    fn given(arguments: &[&'static str]) -> Fake {
        Fake {
            arguments: Ok(arguments.to_vec()),
            folder: Ok("/nowhere"),
            ..Fake::program("/bin/cat")
        }
    }

    #[test]
    fn matches_the_file_of_any_users_process() {
        let foreign = |path| Fake {
            info: Err(libc::EPERM),
            arguments: Err(libc::EINVAL),
            ..Fake::program(path)
        };
        assert_eq!(inside(foreign("/x/uv/bin/python"), "/x/uv"), Ok(true));
        assert_eq!(inside(foreign("/X/Uv/bin/python"), "/x/uv"), Ok(true));
        assert_eq!(inside(foreign("/x/uv/python"), "/x/uv/"), Ok(true));
        assert_eq!(inside(foreign("/x/uv-old/python"), "/x/uv"), Ok(false));
        assert_eq!(inside(foreign("/y/x/uv/python"), "/x/uv"), Ok(false));
    }

    #[test]
    fn matches_every_argument_of_an_own_process() {
        for argument in ["/x/uv", "/x/uv/", "/X/UV/a", "--dir=/x/uv", "-I/x/uv/a"] {
            let found = inside(given(&["cat", "-n", argument]), "/x/uv");
            assert_eq!(found, Ok(true), "{argument}");
        }
        for argument in ["/x", "/x/uv-old", "/x/uvx/uv", "x/uv", ""] {
            let found = inside(given(&["cat", argument]), "/x/uv");
            assert_eq!(found, Ok(false), "{argument}");
        }
        let gone = Fake {
            path: Err(libc::ENOENT),
            ..given(&["/x/uv/bin/tool"])
        };
        assert_eq!(inside(gone, "/x/uv"), Ok(true));
        let either = ["/x/none".into(), "/x/uv".into()];
        let table = Table(vec![given(&["/x/uv/a"])]);
        assert_eq!(any_running_from_in(&table, ME, NOBODY, &either), Ok(true));
    }

    /// `python3 -m http.server -d target/doc` and the like: no rule names the program, and the
    /// folder it uses is given from its current one.
    #[test]
    fn follows_a_relative_argument_of_every_program() {
        let server = |argument, folder| Fake {
            folder: Ok(folder),
            ..given(&["python3", "-m", "http.server", argument])
        };
        for argument in [
            "target/doc",
            "--directory=target/doc",
            "./target",
            "../app/target/doc",
            "lib/a.jar:target/classes",
            "-Djava.class.path=lib/a.jar:target/classes:x",
        ] {
            let found = inside(server(argument, "/u/app"), "/u/app/target");
            assert_eq!(found, Ok(true), "{argument}");
            for elsewhere in ["/u/other", "/u", "/u/app/src"] {
                let found = inside(server(argument, elsewhere), "/u/app/target");
                let leads_there = argument.starts_with("../app") && elsewhere == "/u/other";
                assert_eq!(found, Ok(leads_there), "{argument} in {elsewhere}");
            }
        }
        for argument in ["-target/doc", "-dtarget/doc", "target-old", "a:", "", "."] {
            let found = inside(server(argument, "/u/app"), "/u/app/target");
            assert_eq!(found, Ok(false), "{argument}");
        }
    }

    /// Argument 0 is no more than the name of the program, but follows like any other. So a
    /// program that works in the folder itself holds it, unless it was called by its whole path
    /// or by a name that begins with `-`, as the shell of a terminal is.
    #[test]
    fn follows_the_name_a_program_was_called_by() {
        let shell = |name| Fake {
            folder: Ok("/x/uv/tools"),
            ..given(&[name])
        };
        assert_eq!(inside(shell("bash"), "/x/uv"), Ok(true));
        for name in ["-zsh", "/bin/zsh"] {
            assert_eq!(inside(shell(name), "/x/uv"), Ok(false), "{name}");
        }
    }

    #[test]
    fn asks_for_no_current_folder_when_nothing_is_relative() {
        let unreadable = |arguments: &[&'static str]| Fake {
            folder: Err(libc::EIO),
            ..given(arguments)
        };
        let absolute = ["/bin/cat", "-n", "", "/y/a:/z", "--dir=/y", "--all"];
        assert_eq!(inside(unreadable(&absolute), "/x/uv"), Ok(false));
        for relative in ["a", "/y/a:b", "--dir=y", "x=/y:z"] {
            let found = inside(unreadable(&["/bin/cat", relative]), "/x/uv");
            assert!(matches!(found, Err(PortError::Other(_))), "{relative}");
        }
    }

    #[test]
    fn does_not_match_the_arguments_of_another_user() {
        let other = Fake {
            info: Ok((ME + 1, "")),
            ..given(&["/x/uv/a"])
        };
        assert_eq!(inside(other, "/x/uv"), Ok(false));
    }

    /// A process whose file is elsewhere and that has written a title over its arguments.
    fn renamed(run_as: &'static str) -> Fake {
        Fake {
            run_as,
            ..given(&["serving requests", "", ""])
        }
    }

    #[test]
    fn matches_the_path_a_renamed_process_was_run_from() {
        for run_as in ["/x/uv/bin/python", "/X/Uv/bin/python", "/x/uv"] {
            assert_eq!(inside(renamed(run_as), "/x/uv"), Ok(true), "{run_as}");
        }
    }

    /// A process that was run from `run_as`, has `folder` as its current folder, and whose
    /// arguments lead nowhere.
    fn run_in(run_as: &'static str, folder: Result<&'static str, i32>) -> Fake {
        Fake {
            run_as,
            folder,
            ..given(&["/y/serve"])
        }
    }

    #[test]
    fn follows_a_relative_path_from_the_current_folder() {
        for (folder, run_as) in [
            ("/x", "uv/bin/python"),
            ("/x", "./uv/bin/python"),
            ("/X", "Uv/bin/python"),
            ("/x/other/deep", "../../uv/bin/python"),
            ("/", "../x/uv/python"),
            ("/x/uv/bin", "python"),
            ("/y", "z/.././../x/uv/python"),
        ] {
            let found = inside(run_in(run_as, Ok(folder)), "/x/uv");
            assert_eq!(found, Ok(true), "{run_as} in {folder}");
        }
        for (folder, run_as) in [
            ("/x", "uv-old/bin/python"),
            ("/x", "bin/python"),
            ("/y", "uv/bin/python"),
            ("/x/uv", "../python"),
            ("/x/uv/bin", "../../uv-old/python"),
        ] {
            let found = inside(run_in(run_as, Ok(folder)), "/x/uv");
            assert_eq!(found, Ok(false), "{run_as} in {folder}");
        }
    }

    #[test]
    fn asks_for_the_current_folder_of_a_relative_path_only() {
        for error in [libc::EIO, libc::EPERM] {
            let relative = inside(run_in("uv/bin/python", Err(error)), "/x/uv");
            assert!(matches!(relative, Err(PortError::Other(_))), "{relative:?}");
            let absolute = inside(run_in("/y/python", Err(error)), "/x/uv");
            assert_eq!(absolute, Ok(false));
        }
        let ended = Fake {
            info: Err(libc::ESRCH),
            ..run_in("uv/bin/python", Err(libc::ESRCH))
        };
        assert_eq!(inside(ended, "/x/uv"), Ok(false));
        let foreign = Fake {
            info: Ok((ME + 1, "")),
            ..run_in("uv/bin/python", Err(libc::EPERM))
        };
        assert_eq!(inside(foreign, "/x/uv"), Ok(false));
    }

    #[test]
    fn does_not_match_a_longer_path_it_was_run_from() {
        for run_as in ["/x/uv-old/python", "/y/x/uv/python"] {
            assert_eq!(inside(renamed(run_as), "/x/uv"), Ok(false), "{run_as}");
        }
        let other = Fake {
            info: Ok((ME + 1, "")),
            ..renamed("/x/uv/bin/python")
        };
        assert_eq!(inside(other, "/x/uv"), Ok(false));
    }

    #[test]
    fn does_not_match_a_name_by_the_path_it_was_run_from() {
        let fake = Fake {
            run_as: "/x/npm",
            ..given(&["cat"])
        };
        assert_eq!(seen(&[fake], "npm"), Ok(false));
    }

    /// A framework python, outside, that was run as `launcher` says.
    fn launched(arguments: &[&'static str], environment: &'static str) -> Fake {
        Fake {
            environment,
            ..given(arguments)
        }
    }

    const IN_UV: &str = "__PYVENV_LAUNCHER__=/x/uv/bin/python";

    #[test]
    fn matches_the_launcher_of_a_framework_python() {
        let running = launched(&["/y/Python", "-c", "serve()"], IN_UV);
        assert_eq!(inside(running, "/x/uv"), Ok(true));
        let renamed = launched(&["serving requests", "", ""], IN_UV);
        assert_eq!(inside(renamed, "/x/uv"), Ok(true));
    }

    #[test]
    fn follows_a_relative_launcher_from_the_current_folder() {
        let launched_in = |folder| Fake {
            folder,
            ..launched(&["/y/Python"], "__PYVENV_LAUNCHER__=uv/bin/python")
        };
        assert_eq!(inside(launched_in(Ok("/x")), "/x/uv"), Ok(true));
        assert_eq!(inside(launched_in(Ok("/z")), "/x/uv"), Ok(false));
        let unknown = inside(launched_in(Err(libc::EIO)), "/x/uv");
        assert!(matches!(unknown, Err(PortError::Other(_))), "{unknown:?}");
    }

    #[test]
    fn matches_the_launcher_variable_and_no_other() {
        for environment in [
            "__PYVENV_LAUNCHER__=/x/uv-old/bin/python",
            "VIRTUAL_ENV=/x/uv/bin/python",
            "OLD__PYVENV_LAUNCHER__=/x/uv/bin/python",
        ] {
            let found = inside(launched(&["/y/Python"], environment), "/x/uv");
            assert_eq!(found, Ok(false), "{environment}");
        }
        let other = Fake {
            info: Ok((ME + 1, "")),
            ..launched(&["/y/Python"], IN_UV)
        };
        assert_eq!(inside(other, "/x/uv"), Ok(false));
    }

    #[test]
    fn does_not_match_the_environment() {
        // What `laid_out` puts after the arguments.
        assert_eq!(inside(given(&["cat"]), "/env/only"), Ok(false));
    }

    #[test]
    fn fails_when_it_cannot_tell_where_an_own_process_works() {
        let unreadable = |error| Fake {
            arguments: Err(error),
            ..Fake::program("/bin/cat")
        };
        let hidden = Fake {
            path: Err(libc::EPERM),
            ..Fake::program("/bin/cat")
        };
        for fake in [unreadable(libc::EINVAL), unreadable(libc::EPERM), hidden] {
            assert!(matches!(inside(fake, "/x/uv"), Err(PortError::Other(_))));
        }
        let ended = Fake {
            info: Err(libc::ESRCH),
            ..unreadable(libc::EINVAL)
        };
        assert_eq!(inside(ended, "/x/uv"), Ok(false));
    }

    #[test]
    fn passes_over_the_process_that_asks_by_its_id() {
        let table = Table(vec![given(&["/x/uv/a"])]);
        let folders = ["/x/uv".into()];
        assert_eq!(any_running_from_in(&table, ME, 0, &folders), Ok(false));
        assert_eq!(any_running_from_in(&table, ME, 1, &folders), Ok(true));
    }

    #[test]
    fn looks_at_no_process_without_a_folder() {
        let odd = Fake {
            path: Err(libc::EIO),
            info: Err(libc::EIO),
            arguments: Ok(Vec::new()),
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        let table = Table(vec![odd]);
        assert_eq!(any_running_from_in(&table, ME, NOBODY, &[]), Ok(false));
    }

    #[test]
    fn asks_nothing_when_no_name_is_given() {
        let odd = Fake {
            path: Err(libc::EIO),
            info: Err(libc::EIO),
            arguments: Ok(Vec::new()),
            run_as: ELSEWHERE,
            environment: "",
            folder: Err(libc::EIO),
        };
        assert_eq!(any_running_in(&Table(vec![odd]), ME, &[]), Ok(false));
    }

    const PROJECT: &str = "/u/code/shop";
    /// The id of the process that asks, which no fake has unless a test says so.
    const ASKER: i32 = 1000;

    fn working(path: &'static str, folder: &'static str) -> Fake {
        Fake {
            folder: Ok(folder),
            ..Fake::program(path)
        }
    }

    fn works(fake: Fake, name: &str) -> Result<bool, PortError> {
        works_among(&Table(vec![fake]), ASKER, name)
    }

    fn works_among(table: &Table, asking: i32, name: &str) -> Result<bool, PortError> {
        let search = Search { table, user: ME };
        any_working_in_of(&search, asking, &[name.to_owned()], Path::new(PROJECT))
    }

    #[test]
    fn sees_a_named_program_that_works_in_the_project() {
        for folder in [PROJECT, "/u/code/shop/apps/web", "/u/Code/Shop"] {
            assert_eq!(
                works(working("/x/cargo", folder), "cargo"),
                Ok(true),
                "{folder}"
            );
        }
        for folder in ["/u/code", "/u/code/shop-old", "/u/code/other", "/"] {
            assert_eq!(
                works(working("/x/cargo", folder), "cargo"),
                Ok(false),
                "{folder}"
            );
        }
    }

    #[test]
    fn matches_a_name_that_a_version_follows() {
        for path in ["/x/python", "/x/python3", "/x/python3.13", "/x/Python"] {
            assert_eq!(works(working(path, PROJECT), "python"), Ok(true), "{path}");
        }
        for path in ["/x/python3.15t", "/x/python3.15d", "/x/python3.15td"] {
            assert_eq!(works(working(path, PROJECT), "python"), Ok(true), "{path}");
        }
        for path in ["/x/pythont", "/x/pythond", "/x/python3.15dt"] {
            assert_eq!(works(working(path, PROJECT), "python"), Ok(false), "{path}");
        }
        for path in ["/x/pythonista", "/x/python3x", "/x/ipython3"] {
            assert_eq!(works(working(path, PROJECT), "python"), Ok(false), "{path}");
        }
        // As the other two ways of looking match, too.
        assert_eq!(
            works(working("/x/rust-analyzer-2026", PROJECT), "rust-analyzer"),
            Ok(true)
        );
        // Those two take no version.
        assert_eq!(seen(&[Fake::program("/x/python3.13")], "python"), Ok(false));
    }

    #[test]
    fn counts_the_script_behind_an_interpreter() {
        let node = |script| Fake {
            arguments: Ok(vec!["node", script]),
            ..working("/x/node", PROJECT)
        };
        assert_eq!(works(node("/p/node_modules/.bin/vite"), "vite"), Ok(true));
        assert_eq!(works(node("/x/next15"), "next"), Ok(true));
        assert_eq!(works(node("/p/server.js"), "vite"), Ok(false));
    }

    /// `path`, run in the folder around the project with `arguments`.
    fn around(path: &'static str, arguments: &[&'static str]) -> Fake {
        Fake {
            arguments: Ok(arguments.to_vec()),
            ..working(path, "/u/code")
        }
    }

    // `node shop/server.js` takes its packages from the project, wherever it was started.
    #[test]
    fn an_argument_that_leads_into_the_project_counts_as_working_there() {
        for argument in [
            "/u/code/shop/server.js",
            "--require=/u/code/shop/a.js",
            "-r/u/code/shop/a.js",
            "/u/code/shop",
            "shop/server.js",
            "./shop/server.js",
            "Shop",
            "../code/shop/server.js",
            "/u/code/other/../shop/server.js",
            "--prefix=shop",
            "--prefix=/u/code/other/../shop",
            "ENTRY=shop/server.js",
            "lib/a.js:shop/server.js",
        ] {
            let found = works(around("/x/node", &["node", argument]), "node");
            assert_eq!(found, Ok(true), "{argument}");
        }
        let script = around("/x/node", &["node", "/x/vite", "shop"]);
        assert_eq!(works(script, "vite"), Ok(true));
    }

    #[test]
    fn an_argument_that_leads_elsewhere_does_not_count() {
        for argument in [
            "shop-old/server.js",
            "/u/code/shop-old/server.js",
            "server.js",
            "other/shop/server.js",
            "shop/../server.js",
            "--prefix=other",
            // An option, and what follows the second `=`.
            "-shop/server.js",
            "a=b=shop",
            ".",
            "",
        ] {
            let found = works(around("/x/node", &["node", argument]), "node");
            assert_eq!(found, Ok(false), "{argument}");
        }
    }

    #[test]
    fn an_argument_of_a_program_that_is_not_wanted_holds_nothing() {
        for argument in ["shop/server.js", "/u/code/shop/server.js"] {
            let less = around("/usr/bin/less", &["less", argument]);
            assert_eq!(works(less, "node"), Ok(false), "{argument}");
            let node = around("/x/node", &["node", argument]);
            assert_eq!(works(node, "cargo"), Ok(false), "{argument}");
        }
    }

    #[test]
    fn reads_no_folder_of_a_program_with_another_name() {
        let shell = Fake::program("/bin/zsh");
        assert_eq!(works(shell, "cargo"), Ok(false));
        assert_eq!(works(working("/bin/zsh", PROJECT), "cargo"), Ok(false));
    }

    #[test]
    fn fails_when_it_cannot_tell_where_a_named_program_works() {
        for error in [libc::EIO, libc::EPERM] {
            let fake = Fake {
                folder: Err(error),
                ..Fake::program("/x/cargo")
            };
            let answer = works(fake, "cargo");
            assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        }
        let silent = Fake {
            arguments: Err(libc::EINVAL),
            ..working("/x/cargo", "/u/code")
        };
        let answer = works(silent, "cargo");
        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    #[test]
    fn passes_over_programs_that_have_ended_and_those_of_others() {
        let gone = Fake {
            info: Err(libc::ESRCH),
            folder: Err(libc::ESRCH),
            ..Fake::program("/x/cargo")
        };
        let foreign = Fake {
            info: Ok((ME + 1, "cargo")),
            folder: Err(libc::EPERM),
            ..Fake::program("/x/cargo")
        };
        let hidden = Fake {
            info: Err(libc::EPERM),
            folder: Err(libc::EPERM),
            ..Fake::program("/x/cargo")
        };
        for fake in [gone, foreign, hidden] {
            assert_eq!(works(fake, "cargo"), Ok(false));
        }
    }

    #[test]
    fn leaves_out_the_program_that_asks() {
        let table = Table(vec![working("/x/cargo", PROJECT)]);
        // The only fake has the id 0.
        assert_eq!(works_among(&table, 0, "cargo"), Ok(false));
    }

    /// The folders are the test's own, so that no other `cat` can work in them.
    #[test]
    fn sees_a_real_program_working_in_a_project() {
        let temp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();
        let (project, other) = (root.join("project"), root.join("other"));
        fs::create_dir_all(project.join("inner")).unwrap();
        fs::create_dir(&other).unwrap();

        let _working = Started::new(Path::new("/bin/cat"), &[], &project.join("inner"));

        let works = |name: &str, project: &Path| {
            let names = [name.to_owned()];
            MacApps.any_working_in(&names, project).unwrap()
        };
        assert!(works("cat", &project));
        assert!(!works("cat", &other));
        assert!(!works("zsh", &project));

        // From the folder around both.
        fs::write(other.join("pipe.sh"), SHELL_SLEEPER).unwrap();
        let bash = Path::new("/bin/bash");
        let _given = Started::new(bash, &["other/pipe.sh"], &root).ready();
        assert!(works("bash", &other));
        assert!(!works("bash", &project));
    }
}
