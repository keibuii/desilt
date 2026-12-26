//! The terminal that the person is asked things in.

use std::io;
use std::mem;
use std::os::fd::RawFd;
use std::ptr;

/// Throws away what was typed and not read yet, so that a key pressed before a question was
/// on the screen does not answer it.
pub fn discard_typed_input() -> io::Result<()> {
    discard_input(libc::STDIN_FILENO)
}

/// Keeps Ctrl-C from ending the program for as long as it lives, and then puts back what was
/// there before. A program started meanwhile would inherit the ignoring.
pub struct InterruptIgnored {
    before: libc::sigaction,
}

impl InterruptIgnored {
    pub fn new() -> io::Result<InterruptIgnored> {
        // SAFETY: all zeroes is a `sigaction` with no flags and no signal held back.
        let mut ignore: libc::sigaction = unsafe { mem::zeroed() };
        ignore.sa_sigaction = libc::SIG_IGN;
        // SAFETY: as above, and the call below writes over it.
        let mut before: libc::sigaction = unsafe { mem::zeroed() };
        // SAFETY: both pointers lead to a `sigaction` of this function, which lives through
        // the call.
        match unsafe { libc::sigaction(libc::SIGINT, &ignore, &mut before) } {
            0 => Ok(InterruptIgnored { before }),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for InterruptIgnored {
    fn drop(&mut self) {
        // SAFETY: `before` is what `sigaction` itself gave. It cannot fail for a signal that it
        // has accepted once.
        unsafe { libc::sigaction(libc::SIGINT, &self.before, ptr::null_mut()) };
    }
}

fn discard_input(terminal: RawFd) -> io::Result<()> {
    // SAFETY: `tcflush` takes no pointer, and fails on a descriptor that is not a terminal.
    match unsafe { libc::tcflush(terminal, libc::TCIFLUSH) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{ErrorKind, Read, Write};
    use std::mem::MaybeUninit;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::ptr;

    use super::{InterruptIgnored, discard_input};

    /// Both ends of a new pseudo-terminal: what is written to the first is typed into the
    /// second, which is read without waiting.
    fn terminal() -> (File, File) {
        let (mut person, mut program) = (-1, -1);
        // SAFETY: `openpty` writes one descriptor to each of the two integers, and the null
        // pointers ask for no name and no settings.
        let opened = unsafe {
            libc::openpty(
                &mut person,
                &mut program,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert_eq!(opened, 0);
        // SAFETY: both were just opened, and are owned by nothing else.
        let ends = unsafe { (File::from_raw_fd(person), File::from_raw_fd(program)) };
        // SAFETY: the descriptor is open, and the flag takes no pointer.
        let set = unsafe { libc::fcntl(program, libc::F_SETFL, libc::O_NONBLOCK) };
        assert_eq!(set, 0);
        ends
    }

    #[test]
    fn what_was_typed_before_a_question_is_thrown_away() {
        for discards in [false, true] {
            let (mut person, mut program) = terminal();
            person.write_all(b"y\r").unwrap();

            if discards {
                discard_input(program.as_raw_fd()).unwrap();
            }

            let mut typed = [0; 16];
            let read = program.read(&mut typed).map_err(|error| error.kind());
            let expected = if discards {
                Err(ErrorKind::WouldBlock)
            } else {
                Ok(2)
            };
            assert_eq!(read, expected, "{discards}");
        }
    }

    /// What an interrupt does to this process now.
    fn on_interrupt() -> libc::sighandler_t {
        let mut now = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: with no new action, `sigaction` only writes the old one into `now`, which is
        // large enough for it.
        let read = unsafe { libc::sigaction(libc::SIGINT, ptr::null(), now.as_mut_ptr()) };
        assert_eq!(read, 0);
        // SAFETY: zeroed, and then filled by the call that succeeded.
        unsafe { now.assume_init() }.sa_sigaction
    }

    #[test]
    fn ignores_an_interrupt_only_while_it_lives() {
        let before = on_interrupt();

        {
            let _ignored = InterruptIgnored::new().unwrap();
            assert_eq!(on_interrupt(), libc::SIG_IGN);
            // SAFETY: `raise` takes no pointer, and the signal is ignored.
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        }

        assert_eq!(on_interrupt(), before);
    }

    #[test]
    fn says_when_there_is_no_terminal_to_discard_from() {
        let file = tempfile::tempfile().unwrap();

        assert!(discard_input(file.as_raw_fd()).is_err());
    }
}
