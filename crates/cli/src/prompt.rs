//! The two questions that are asked in a terminal. Only [`Terminal`] touches it.

use std::io;

use desilt_platform::macos::terminal::{InterruptIgnored, discard_typed_input};
use dialoguer::console::Term;
use dialoguer::{Confirm, MultiSelect};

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
/// much could be typed while the caches are looked for. Ctrl-C is a cancel.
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

    fn confirm(&mut self, question: &str) -> io::Result<Option<bool>> {
        ask(|term| {
            Confirm::new()
                .with_prompt(question)
                .default(false)
                // A single key, as one that was meant for something else, removes nothing.
                .wait_for_newline(true)
                .interact_on_opt(term)
        })
    }
}

/// Asks one question, after throwing away what was typed before it.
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
