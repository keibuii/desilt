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
        let term = Term::stdout();
        let (rows, columns) = term.size();
        let sheet = Sheet::new(entries, rows.into(), columns.into());
        let checked = entries.iter().map(|entry| entry.checked);
        let list = MultiSelect::new()
            .with_prompt(sheet.prompt)
            .items_checked(sheet.labels.iter().zip(checked))
            // It takes off two rows, which are counted already.
            .max_length(sheet.per_page + 2)
            .report(false);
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

/// The texts of the list, broken into lines that fit the terminal.
///
/// The list takes away its old lines before it draws itself again. It counts the line breaks
/// in them, but hardly ever those that the terminal makes in a line that is too long. An old
/// line would then stay on the screen, with a mark that is no longer true.
struct Sheet {
    prompt: String,
    labels: Vec<String>,
    /// How many labels fit on the terminal at once.
    per_page: usize,
}

impl Sheet {
    /// What stands before a label, and two columns that the list adds when it counts.
    const BESIDE_A_LABEL: usize = "> [x] ".len() + 2;
    /// What stands behind the prompt.
    const COLON: usize = 1;
    const COLON_AND_PAGE: usize = ": [Page 100/100] ".len();

    fn new(entries: &[Entry], rows: usize, columns: usize) -> Sheet {
        let room = columns.saturating_sub(Sheet::BESIDE_A_LABEL);
        let labels = entries.iter();
        let labels: Vec<_> = labels
            .map(|entry| in_lines(&entry.label, room, "\n      "))
            .collect();
        let tallest = labels.iter().map(|label| label.lines().count()).max();
        // The cursor waits in the row below the list.
        let fitting = |prompt: &str| {
            let left = rows.saturating_sub(prompt.lines().count() + 1);
            left / tallest.unwrap_or(1)
        };
        let prompt = |behind| in_lines(CHOOSE, columns.saturating_sub(behind), "\n");
        let mut prompt_that_fits = prompt(Sheet::COLON);
        if labels.len() > fitting(&prompt_that_fits) {
            prompt_that_fits = prompt(Sheet::COLON_AND_PAGE);
        }
        Sheet {
            per_page: fitting(&prompt_that_fits).max(1),
            prompt: prompt_that_fits,
            labels,
        }
    }
}

/// `text` with `line_break` wherever a line would get longer than `room`: behind a comma, in a
/// part that is itself too long behind a slash, and else anywhere. Counts bytes, as the list
/// does. No character takes more columns than it has bytes.
fn in_lines(text: &str, room: usize, line_break: &str) -> String {
    let parts = text.split_inclusive(", ");
    let parts = parts.flat_map(|part| {
        let is_long = part.len() > room;
        part.split_inclusive(move |c| is_long && c == '/')
    });
    let pieces = parts.flat_map(|part| part.split_inclusive(move |_: char| part.len() > room));
    let mut lines = String::new();
    let mut used = 0;
    for piece in pieces {
        if used > 0 && used + piece.len() > room {
            lines.push_str(line_break);
            used = 0;
        }
        lines.push_str(piece);
        used += piece.len();
    }
    lines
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
    use super::{Entry, Sheet, in_lines, is_yes};
    use crate::render::CHOOSE;

    #[test]
    fn breaks_a_long_text_behind_a_comma_or_where_it_must() {
        let cases = [
            ("app/target, at least 6 MB", 30, "app/target, at least 6 MB"),
            (
                "app/target, at least 6 MB",
                20,
                "app/target, |at least 6 MB",
            ),
            ("a/very/long/path, 6 MB", 10, "a/very/|long/|path, 6 MB"),
            ("a/longer/b", 4, "a/lo|nger|/b"),
            // Three bytes each: never cut in the middle of one.
            ("ếếếế", 7, "ếế|ếế"),
            ("ab", 0, "a|b"),
            ("", 10, ""),
        ];
        for (text, room, expected) in cases {
            assert_eq!(in_lines(text, room, "|"), expected, "{text}, {room}");
        }
    }

    #[test]
    fn a_list_that_fits_is_shown_as_it_is() {
        let entries = |count, label: &str| -> Vec<Entry> {
            let entry = |_| Entry {
                label: label.to_owned(),
                checked: false,
            };
            (0..count).map(entry).collect()
        };

        let fits = Sheet::new(&entries(22, "npm downloads, at least 6 MB"), 24, 80);
        let pages = Sheet::new(&entries(23, "npm downloads, at least 6 MB"), 24, 80);
        let tall = Sheet::new(&entries(12, &"a-long-name/".repeat(8)), 24, 80);

        assert_eq!((fits.prompt.as_str(), fits.per_page), (CHOOSE, 22));
        assert_eq!(fits.labels[0], "npm downloads, at least 6 MB");
        assert_eq!((pages.prompt.lines().count(), pages.per_page), (2, 21));
        assert_eq!((tall.labels[0].lines().count(), tall.per_page), (2, 10));
    }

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
