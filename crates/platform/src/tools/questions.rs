//! Asks any program a question, in the sandbox where [`Tools::capture`] asks the tools that own a
//! cache.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use desilt_core::ports::PortError;

use super::{
    SANDBOX, Tools, failure, finish, finish_with, read_in_background, start_asked,
    wait_until_exited,
};

/// A question whose answer is only whether the program printed anything. Its arguments may be
/// paths, which need not be UTF-8.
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
    /// It is stopped at the first byte, so however much it would print and however it would end,
    /// the answer is yes. Printing nothing is a no only when it then exits with success.
    pub(crate) fn prints_anything(
        &self,
        question: &Question<'_>,
        limit: Duration,
    ) -> Result<bool, PortError> {
        let program = question.program;
        let child = self.ask(question)?;
        let (status, printed) =
            finish_with(child, program, |child| first_byte(child, program, limit))?;
        if !printed && !status.success() {
            return Err(failure(program, status));
        }
        Ok(printed)
    }

    /// Everything the program prints, up to `most` bytes, asked where [`Tools::capture`] asks.
    /// An error unless it then exits with success within `limit`.
    pub(crate) fn read_all(
        &self,
        question: &Question<'_>,
        limit: Duration,
        most: usize,
    ) -> Result<Vec<u8>, PortError> {
        let program = question.program;
        let child = self.ask(question)?;
        let (status, printed) = finish(child, program, limit, most)?;
        if !status.success() {
            return Err(failure(program, status));
        }
        Ok(printed)
    }

    /// Starts the program of `question` in its sandbox.
    fn ask(&self, question: &Question<'_>) -> Result<Child, PortError> {
        let program = question.program;
        let mut run = self.sandboxed(program, Path::new(SANDBOX))?;
        run.args(question.args);
        for name in question.without {
            run.env_remove(name);
        }
        run.envs(question.with.iter().copied());
        start_asked(run, program)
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
