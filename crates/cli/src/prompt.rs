//! The two questions that are asked in a terminal. Only [`Terminal`] touches it.

use std::io;

use desilt_platform::macos::terminal::discard_typed_input;
use dialoguer::console::Term;
use dialoguer::{Confirm, MultiSelect};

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
/// much could be typed while the caches are looked for. Ctrl-C ends the program inside a
/// question, and leaves the cursor hidden.
pub struct Terminal;

impl Prompt for Terminal {
    fn choose(&mut self, entries: &[Entry]) -> io::Result<Option<Vec<usize>>> {
        let term = Term::stdout();
        let items = entries.iter().map(|entry| (&entry.label, entry.checked));
        discard_typed_input()?;
        MultiSelect::new()
            .with_prompt("What to clean (space selects, enter accepts, esc cancels)")
            .items_checked(items)
            .report(false)
            .interact_on_opt(&term)
            .map_err(|error| given_up(&term, error))
    }

    fn confirm(&mut self, question: &str) -> io::Result<Option<bool>> {
        let term = Term::stdout();
        discard_typed_input()?;
        Confirm::new()
            .with_prompt(question)
            .default(false)
            .interact_on_opt(&term)
            .map_err(|error| given_up(&term, error))
    }
}

/// A question that failed leaves the cursor hidden.
fn given_up(term: &Term, error: dialoguer::Error) -> io::Error {
    // There is nothing more to do when this fails too.
    let _ = term.show_cursor();
    error.into()
}
