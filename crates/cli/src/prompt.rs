//! The two questions that are asked in a terminal. Only [`Terminal`] touches it.

use std::io::{self, BufRead, Write};

use desilt_platform::macos::terminal::{InterruptIgnored, discard_typed_input};
use dialoguer::MultiSelect;
use dialoguer::console::Term;

use crate::render::CHOOSE;

/// One line of the list to choose from.
pub struct Entry {
    pub label: String,
    /// Whether it is chosen before the person changes anything.
    pub checked: bool,
}

/// Who answers. `None` is a cancel.
pub trait Prompt {
    /// The positions of the entries that were chosen.
    fn choose(&mut self, entries: &[Entry]) -> io::Result<Option<Vec<usize>>>;
    /// Whether to go on. Only `Some(true)` is a yes.
    fn confirm(&mut self, question: &str) -> io::Result<Option<bool>>;
}

/// The person at the terminal. Only what is typed once a question is asked answers it, as
/// much could be typed while the caches are looked for. Ctrl-C at the list is a cancel; at
/// the question it ends the program.
pub struct Terminal;

impl Prompt for Terminal {
    fn choose(&mut self, entries: &[Entry]) -> io::Result<Option<Vec<usize>>> {
        let items = entries.iter().map(|entry| (&entry.label, entry.checked));
        ask(|term| {
            MultiSelect::new()
                .with_prompt(CHOOSE)
                .items_checked(items)
                .report(false)
                .interact_on_opt(term)
        })
    }

    // A line in the terminal's normal mode, so that it can be corrected before Enter, and
    // so that Ctrl-C ends the program as anywhere else: no cursor is hidden here.
    fn confirm(&mut self, question: &str) -> io::Result<Option<bool>> {
        discard_typed_input()?;
        let mut out = io::stdout();
        write!(out, "{question} [y/N] ")?;
        out.flush()?;
        let mut line = Vec::new();
        io::stdin().lock().read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            // The end of the input left the cursor behind the question.
            writeln!(out)?;
        }
        Ok(Some(is_yes(&line)))
    }
}

/// Whether `line`, as it was read, says yes: `y` or `yes`, ended by Enter.
fn is_yes(line: &[u8]) -> bool {
    let Some(typed) = line.strip_suffix(b"\n") else {
        return false;
    };
    let answer = typed.trim_ascii();
    answer.eq_ignore_ascii_case(b"y") || answer.eq_ignore_ascii_case(b"yes")
}

/// Asks the list, after throwing away what was typed before it.
///
/// Ctrl-C reaches the question as a byte, for which `console` raises the signal itself: with
/// the signal ignored, the question ends with [`io::ErrorKind::Interrupted`]. It is ignored
/// only until the question is over, as a tool that is started later would inherit it.
fn ask<T>(question: impl FnOnce(&Term) -> dialoguer::Result<Option<T>>) -> io::Result<Option<T>> {
    let term = Term::stdout();
    discard_typed_input()?;
    let answer = {
        let _ignored = InterruptIgnored::new()?;
        question(&term)
    };
    answer.or_else(|error| {
        // A question that failed leaves the cursor hidden. There is nothing more to do when
        // this fails too.
        let _ = term.show_cursor();
        let error = io::Error::from(error);
        match error.kind() {
            io::ErrorKind::Interrupted => {
                // The question ends without a line break.
                let _ = term.write_line("");
                Ok(None)
            }
            _ => Err(error),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::is_yes;

    #[test]
    fn takes_y_and_yes_with_enter_for_a_yes() {
        for line in [
            "y\n", "Y\n", "yes\n", "YES\n", "Yes\n", "  y  \n", "\tyes \n",
        ] {
            assert!(is_yes(line.as_bytes()), "{line:?}");
        }
    }

    #[test]
    fn takes_every_other_line_for_a_no() {
        let lines: [&[u8]; 19] = [
            b"",
            b"\n",
            b"y",
            b"yes",
            b"n\n",
            b"no\n",
            b"no way\n",
            b"not today\n",
            b"yy\n",
            b"ye\n",
            b"yes please\n",
            b"say\n",
            b"okay\n",
            b"y e s\n",
            // Backspace and Esc, where the terminal does not edit the line.
            b"y\x7f\n",
            b"y\x1b\n",
            b"\x1by\n",
            b"y\xff\n",
            b"\xff\n",
        ];
        for line in lines {
            assert!(!is_yes(line), "{line:?}");
        }
    }
}
