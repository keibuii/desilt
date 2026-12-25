//! The ports, as macOS answers them.

pub mod bulk;
pub mod locator;
pub mod meter;
pub mod paths;
pub(crate) mod process;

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
