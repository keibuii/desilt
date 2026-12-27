//! The ports, as macOS answers them.

pub mod account;
pub mod apps;
pub mod bulk;
mod command_line;
mod crawl;
pub(crate) mod folders;
pub mod git;
pub mod locator;
pub mod meter;
pub mod paths;
pub mod prechecks;
pub(crate) mod process;
pub mod projects;
mod snapshots;
pub mod space;
pub mod terminal;
pub(crate) mod trash;

use std::io;

use desilt_core::ports::PortError;

/// What a failed read means to the ports.
pub(crate) fn port_error(error: io::Error) -> PortError {
    match error.kind() {
        io::ErrorKind::NotFound => PortError::NotFound,
        io::ErrorKind::PermissionDenied => PortError::Denied,
        _ => PortError::Other(error.to_string()),
    }
}
