//! Reads what a program writes to stderr, and picks the line that says why it failed.

use std::io::{self, Read};
use std::process::ChildStderr;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// How much of the end of what a program writes to stderr is kept.
const ERRORS_KEPT: usize = 4096;
/// How long to wait for the end of stderr once the program has exited.
const ERRORS_WAIT: Duration = Duration::from_millis(500);
/// The most characters of an error line that are shown.
const LINE_LIMIT: usize = 200;
/// How `npm` starts the lines it ends every failure with. They are about its own log, which
/// [`QUIET`](super::QUIET) sends nowhere, and say nothing of the failure. From `exitErrorMessage` in its
/// `lib/npm.js`.
const NPM_CLOSING: [&str; 3] = [
    "Log files were not written",
    "You can rerun the command",
    "A complete log of this run",
];
/// The end of what a program writes to stderr. It is read in the background, so that the program
/// can never block on a full pipe.
pub(super) struct ErrorEnd {
    kept: Arc<Mutex<Vec<u8>>>,
    /// Gets how the reading ended, once it has.
    ended: Receiver<io::Result<()>>,
}

impl ErrorEnd {
    pub(super) fn follow(stderr: Option<ChildStderr>) -> io::Result<ErrorEnd> {
        let stderr = stderr.ok_or_else(|| io::Error::other("its errors cannot be read"))?;
        let kept = Arc::new(Mutex::new(Vec::new()));
        let (end, ended) = mpsc::channel();
        let reading = Arc::clone(&kept);
        // `thread::spawn` would panic, and leave the child running.
        thread::Builder::new().spawn(move || {
            // Nobody listens any more after the wait.
            let _ = end.send(keep_the_end(stderr, &reading));
        })?;
        Ok(ErrorEnd { kept, ended })
    }

    /// What has been kept. A child that the tool left behind may hold the pipe open, so the
    /// end of it is waited for only briefly.
    pub(super) fn take(self) -> Vec<u8> {
        // However the reading ended, or if it did not: what there is of the errors is shown.
        let _ = self.ended.recv_timeout(ERRORS_WAIT);
        self.kept()
    }

    /// As [`ErrorEnd::take`], but `None` when more may have been written than was read: the end
    /// did not come in time, or the reading failed.
    pub(super) fn take_to_the_end(self) -> Option<Vec<u8>> {
        let ended = self.ended.recv_timeout(ERRORS_WAIT);
        matches!(ended, Ok(Ok(()))).then(|| self.kept())
    }

    fn kept(&self) -> Vec<u8> {
        std::mem::take(&mut self.kept.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn keep_the_end(mut stderr: ChildStderr, kept: &Mutex<Vec<u8>>) -> io::Result<()> {
    let mut chunk = [0; ERRORS_KEPT];
    loop {
        let read = match stderr.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(&chunk[..read]);
        let over = kept.len().saturating_sub(ERRORS_KEPT);
        kept.drain(..over);
    }
}

/// The line of `errors` that says why the tool failed, fit to be shown in a sentence. It is
/// the last one that says something, except for `npm`: that ends with advice, such as to run it
/// as root, so its first error line is taken.
pub(super) fn error_line(errors: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(errors);
    let lines: Vec<String> = text
        .split(['\n', '\r'])
        // A full buffer may begin in the middle of a line.
        .skip(usize::from(errors.len() >= ERRORS_KEPT))
        .map(plain)
        .collect();
    let line = if lines.iter().any(|line| said_by_npm(line).is_some()) {
        lines
            .iter()
            // Nothing but the path of a log comes after the first of them.
            .take_while(|line| !closes_a_failure_of_npm(line))
            .find(|line| said_by_npm(line).is_some_and(|said| !said.is_empty()))?
    } else {
        let warns = |line: &str| line.starts_with("npm warn") || line.starts_with("npm WARN");
        lines
            .iter()
            .rfind(|line| !line.is_empty() && !warns(line))?
    };
    let mut shown: String = line.chars().take(LINE_LIMIT).collect();
    if shown.len() < line.len() {
        shown.push_str("...");
    }
    Some(shown)
}

/// What follows the mark that `npm` puts before each line of an error.
fn said_by_npm(line: &str) -> Option<&str> {
    let said = line
        .strip_prefix("npm error")
        .or_else(|| line.strip_prefix("npm ERR!"));
    said.map(str::trim)
}

fn closes_a_failure_of_npm(line: &str) -> bool {
    said_by_npm(line).is_some_and(|said| NPM_CLOSING.iter().any(|start| said.starts_with(start)))
}

/// `line` without escape sequences and control characters, and trimmed.
fn plain(line: &str) -> String {
    let mut rest = line.chars();
    let mut text = String::new();
    while let Some(next) = rest.next() {
        match next {
            '\x1b' => skip_sequence(&mut rest),
            '\t' => text.push(' '),
            next if next.is_control() => {}
            next => text.push(next),
        }
    }
    text.trim().to_owned()
}

/// Moves past the rest of an escape sequence, after its `ESC`, as ECMA-48 lays them out.
fn skip_sequence(rest: &mut std::str::Chars<'_>) {
    match rest.next() {
        // Colours and cursor movements: up to the first letter or sign of `@` to `~`.
        Some('[') => {
            rest.find(|next| ('@'..='~').contains(next));
        }
        // A string, such as a window title: up to BEL or `ESC \`.
        Some(']' | 'P' | 'X' | '^' | '_') => {
            if rest.find(|&next| next == '\x07' || next == '\x1b') == Some('\x1b') {
                rest.next();
            }
        }
        // Such as the choice of a character set: up to the final character.
        Some(' '..='/') => {
            rest.find(|next| ('0'..='~').contains(next));
        }
        _ => {}
    }
}
