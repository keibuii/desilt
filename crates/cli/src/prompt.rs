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
    // Ctrl-C reaches the list as a byte, for which `console` raises the signal itself: with
    // the signal ignored, the list ends with `Interrupted`. It is ignored only until the
    // list is over, as a tool that is started later would inherit it.
    fn choose(&mut self, entries: &[Entry]) -> io::Result<Option<Vec<usize>>> {
        let items = entries.iter().map(|entry| (&entry.label, entry.checked));
        let list = MultiSelect::new()
            .with_prompt(CHOOSE)
            .items_checked(items)
            .report(false);
        let term = Term::stdout();
        discard_typed_input()?;
        let answer = {
            let _ignored = InterruptIgnored::new()?;
            list.interact_on_opt(&term)
        };
        answer.or_else(|error| cancel_or_fail(&term, error.into()))
    }

    // A line in the terminal's normal mode, so that it can be corrected before Enter, and
    // so that Ctrl-C ends the program as anywhere else: no cursor is hidden here.
    fn confirm(&mut self, question: &str) -> io::Result<Option<bool>> {
        discard_typed_input()?;
        let mut out = io::stdout();
        write!(out, "{question} [y/N] ")?;
        out.flush()?;
        let line = read_once(&mut io::stdin().lock())?;
        if !line.ends_with(b"\n") {
            // The end of the input left the cursor behind the question.
            writeln!(out)?;
        }
        Ok(Some(is_yes(&line)))
    }
}

/// What one read gives. It is judged whole and nothing is read after it: the terminal can
/// hand over a part of a line, which what is typed next no longer corrects.
fn read_once(input: &mut impl BufRead) -> io::Result<Vec<u8>> {
    loop {
        match input.fill_buf() {
            Ok(read) => return Ok(read.to_vec()),
            // Nothing was read then.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Whether `line`, as it was read, says yes: `y` or `yes` with spaces around it, then the one
/// line break of Enter.
fn is_yes(line: &[u8]) -> bool {
    let typed = str::from_utf8(line).ok();
    let Some(typed) = typed.and_then(|line| line.strip_suffix('\n')) else {
        return false;
    };
    // Not every white space: a line break inside what was read is a no.
    let answer = typed.trim_matches([' ', '\t']);
    answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes")
}

/// What the list ends with when it could not be answered: Ctrl-C is a cancel.
fn cancel_or_fail<T>(term: &Term, error: io::Error) -> io::Result<Option<T>> {
    // A list that failed leaves the cursor hidden. There is nothing more to do when this
    // fails too.
    let _ = term.show_cursor();
    match error.kind() {
        io::ErrorKind::Interrupted => {
            // The list ends without a line break.
            let _ = term.write_line("");
            Ok(None)
        }
        _ => Err(error),
    }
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
        let lines: [&[u8]; 26] = [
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
            // A line break inside, before or after the word.
            b"\ny\n",
            b" \n yes\n",
            b"y\n\n",
            b"yes \n \n",
            b"y\nno way\n",
            b"no\ny\n",
            b"y\r\n",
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
