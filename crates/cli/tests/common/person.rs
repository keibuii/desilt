//! A person who answers as a test says, for the tests that run `clean`.

use std::cell::RefCell;
use std::io::{self, Write};
use std::process::ExitCode;
use std::rc::Rc;

use clap::Parser;
use desilt::args::Args;
use desilt::prompt::{Entry, Prompt, Unanswered};
use desilt::{App, AppError, Console};

pub type Answer<T> = io::Result<Option<T>>;
pub type Choose<'a> = Box<dyn FnMut(&[Entry]) -> Answer<Vec<usize>> + 'a>;
pub type Confirm<'a> = Box<dyn FnMut() -> Answer<bool> + 'a>;

/// Answers as the test says, and fails the test when asked what it did not expect.
#[derive(Default)]
pub struct Script<'a> {
    pub choose: Option<Choose<'a>>,
    pub confirm: Option<Confirm<'a>>,
    /// How often it was asked to confirm.
    pub confirmed: usize,
    /// The last question.
    pub question: String,
    /// Where the output of the run goes.
    pub screen: Screen,
}

impl<'a> Script<'a> {
    pub fn saying(answer: Option<bool>) -> Script<'a> {
        Script {
            confirm: Some(Box::new(move || Ok(answer))),
            ..Script::default()
        }
    }

    pub fn choosing(mut self, choose: impl FnMut(&[Entry]) -> Answer<Vec<usize>> + 'a) -> Self {
        self.choose = Some(Box::new(choose));
        self
    }

    /// Runs `clean` through the whole of `desilt::run`. Nothing may get into the user's Trash.
    pub fn clean(&mut self, app: &App, arguments: &[&str]) -> Ran {
        let mut screen = self.screen.clone();
        let harmless = ["--permanent", "--dry-run"];
        let is_harmless = arguments.iter().any(|a| harmless.contains(a));
        assert!(is_harmless, "a test may not move files to the Trash");
        let args = Args::parse_from([&["desilt", "clean"], arguments].concat());
        let mut console = Console {
            out: &mut screen,
            interactive: true,
            prompt: self,
        };
        let result = desilt::run(args, app, &mut console);
        Ran {
            result,
            printed: screen.text(),
        }
    }
}

impl Prompt for Script<'_> {
    fn choose(&mut self, entries: &[Entry]) -> Result<Option<Vec<usize>>, Unanswered> {
        let choose = self.choose.as_mut().expect("not to be asked to choose");
        Ok(choose(entries)?)
    }

    fn confirm(&mut self, question: &str) -> Answer<bool> {
        self.confirmed += 1;
        self.question = question.to_owned();
        let confirm = self.confirm.as_mut().expect("not to be asked to confirm");
        confirm()
    }
}

pub struct Ran {
    pub result: Result<ExitCode, AppError>,
    pub printed: String,
}

impl Ran {
    fn code(&self) -> String {
        match &self.result {
            Ok(code) => format!("{code:?}"),
            Err(error) => panic!("{error:?}\n{}", self.printed),
        }
    }

    #[track_caller]
    pub fn exits_with(&self, code: u8) {
        let expected = format!("{:?}", ExitCode::from(code));
        assert_eq!(self.code(), expected, "{}", self.printed);
    }

    #[track_caller]
    pub fn says(&self, part: &str) {
        assert!(self.printed.contains(part), "{part:?}:\n{}", self.printed);
    }

    #[track_caller]
    pub fn never_says(&self, part: &str) {
        assert!(!self.printed.contains(part), "{part:?}:\n{}", self.printed);
    }
}

/// Where the output goes. Once `closed_after` has been written, whatever follows fails, as
/// on a pipe whose reader has gone.
#[derive(Clone, Default)]
pub struct Screen {
    printed: Rc<RefCell<Vec<u8>>>,
    closed_after: Option<&'static str>,
}

impl Screen {
    pub fn closed_after(text: &'static str) -> Screen {
        Screen {
            closed_after: Some(text),
            ..Screen::default()
        }
    }

    pub fn text(&self) -> String {
        String::from_utf8(self.printed.borrow().clone()).unwrap()
    }

    fn check_open(&self) -> io::Result<()> {
        match self.closed_after {
            Some(last) if self.text().contains(last) => Err(io::ErrorKind::BrokenPipe.into()),
            _ => Ok(()),
        }
    }
}

impl Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check_open()?;
        self.printed.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
