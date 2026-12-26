//! Asks any program a question, in the sandbox where [`Tools::capture`] asks the tools that own a
//! cache.
//!
//! Here what the program writes to stderr counts. Git passes over what it cannot read, says so
//! only there and still ends with success, so its answer may lack the very thing it was asked for.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use desilt_core::ports::PortError;

use super::errors::{ErrorEnd, error_line};
use super::{
    GIT_FORWARDER, SANDBOX, Tools, XCODE_SELECT, developer_tools, failure, finish_with,
    is_executable, leads_to_any, listen, read_in_background, start_asked, wait_until_exited,
};

/// What a program is asked. Its arguments may be paths, which need not be UTF-8.
pub(crate) struct Question<'a> {
    pub program: &'a str,
    pub args: &'a [OsString],
    /// Variables of this process that the program does not get.
    pub without: &'a [OsString],
    /// Variables that it gets on top.
    pub with: &'a [(&'a str, &'a OsStr)],
}

impl Tools {
    /// Whether the program prints anything within `limit`, asked where [`Tools::capture`] asks.
    /// It is stopped at the first byte, so however much it would print, however it would end and
    /// whatever it writes to stderr, the answer is yes. Printing nothing is a no only when it
    /// then exits with success and wrote nothing to stderr either.
    pub(crate) fn prints_anything(
        &self,
        question: &Question<'_>,
        limit: Duration,
    ) -> Result<bool, PortError> {
        let program = question.program;
        let (printed, end) = self.ask(question, |child| first_byte(child, program, limit))?;
        if !printed {
            end.fail_unless_silent(program)?;
        }
        Ok(printed)
    }

    /// Everything the program prints, up to `most` bytes, asked where [`Tools::capture`] asks.
    /// An error unless it then exits with success within `limit`, with nothing on stderr.
    pub(crate) fn read_all(
        &self,
        question: &Question<'_>,
        limit: Duration,
        most: usize,
    ) -> Result<Vec<u8>, PortError> {
        let program = question.program;
        let (printed, end) = self.ask(question, |child| listen(child, program, limit, most))?;
        end.fail_unless_silent(program)?;
        Ok(printed)
    }

    /// Lets `listen` hear the program of `question` as [`finish_with`] does, while its stderr is
    /// read too, and returns what was heard and how it ended.
    fn ask<T>(
        &self,
        question: &Question<'_>,
        listen: impl FnOnce(&mut Child) -> Result<T, PortError>,
    ) -> Result<(T, End), PortError> {
        let program = question.program;
        let child = self.start_question(question)?;
        let (status, (heard, errors)) = finish_with(child, program, |child| {
            let errors = ErrorEnd::follow(child.stderr.take());
            let errors = errors.map_err(|error| failure(program, error))?;
            Ok((listen(child)?, errors))
        })?;
        Ok((heard, End { status, errors }))
    }

    /// As [`Tools::resolve`], but Apple's Git itself where that finds the file that only forwards
    /// to it. That one keeps a cache of where it forwards to, and when it has to add to it, it
    /// complains on stderr that the sandbox refuses.
    pub(super) fn find_to_ask(
        &self,
        program: &str,
        xcode_select: &Path,
    ) -> Result<PathBuf, PortError> {
        let found = self.find(program, xcode_select)?;
        if !leads_to_any(&found, &[GIT_FORWARDER]) {
            return Ok(found);
        }
        apples_git(xcode_select).ok_or_else(|| PortError::ToolMissing(program.to_owned()))
    }

    /// Starts the program of `question` in its sandbox.
    fn start_question(&self, question: &Question<'_>) -> Result<Child, PortError> {
        let program = question.program;
        let file = self.find_to_ask(program, Path::new(XCODE_SELECT))?;
        let mut run = self.sandboxed(program, &file, Path::new(SANDBOX))?;
        run.args(question.args);
        for name in question.without {
            run.env_remove(name);
        }
        run.envs(question.with.iter().copied());
        start_asked(run, program, Stdio::piped())
    }
}

/// The Git among the developer tools, which are where `xcode_select` says.
fn apples_git(xcode_select: &Path) -> Option<PathBuf> {
    let printed = developer_tools(xcode_select)?;
    let folder = Path::new(OsStr::from_bytes(printed.strip_suffix(b"\n")?));
    let git = folder.join("usr/bin/git");
    let found = git.is_absolute() && is_executable(&git) && !leads_to_any(&git, &[GIT_FORWARDER]);
    found.then_some(git)
}

/// How a program that was asked ended.
struct End {
    status: ExitStatus,
    errors: ErrorEnd,
}

impl End {
    /// An error, with what `program` said, unless it exited with success and wrote nothing to
    /// stderr. When something it left behind keeps that open, it may not have said all.
    fn fail_unless_silent(self, program: &str) -> Result<(), PortError> {
        let Some(errors) = self.errors.take_to_the_end() else {
            return Err(PortError::TimedOut(program.to_owned()));
        };
        let succeeded = self.status.success();
        if succeeded && errors.is_empty() {
            return Ok(());
        }
        let reason = error_line(&errors).unwrap_or_else(|| {
            if succeeded {
                "it wrote to stderr, but nothing that can be shown".to_owned()
            } else {
                self.status.to_string()
            }
        });
        Err(failure(program, reason))
    }
}

/// Whether `child` prints a first byte. When it ends its output without one, it is waited for,
/// so that how it exits is its own doing. Both within `limit`. It does not reap.
fn first_byte(child: &mut Child, program: &str, limit: Duration) -> Result<bool, PortError> {
    let start = Instant::now();
    let reading = read_in_background(child.stdout.take(), 1);
    let output = reading
        .map_err(|error| failure(program, error))?
        .recv_timeout(limit)
        .map_err(|_| PortError::TimedOut(program.to_owned()))?
        .map_err(|error| failure(program, error))?;
    if !output.is_empty() {
        return Ok(true);
    }
    wait_until_exited(child, program, start, limit)?;
    Ok(false)
}
