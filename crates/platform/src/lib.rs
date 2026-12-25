//! Talks to the operating system. Never decides what may be removed.

#![deny(clippy::print_stdout, clippy::print_stderr)]

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod tools;
