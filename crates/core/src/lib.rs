//! Decides what may be removed. Never touches the disk itself.

#![forbid(unsafe_code)]
#![deny(clippy::print_stdout, clippy::print_stderr)]

mod checks;
pub mod clean;
pub mod evidence;
pub mod guard;
pub mod plan;
pub mod ports;
pub mod projects;
pub mod rule;
pub mod survey;
pub mod usage;

/// The name of the application, for every place that needs to show or use it.
pub const APP_NAME: &str = "desilt";
