//! The account this process runs as, asked from the system rather than the environment.

use std::ffi::{CStr, OsStr};
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use desilt_core::ports::PortError;

use super::paths::effective_user;
use super::port_error;

/// An entry of the user database that needs more room than this is not believed.
const MOST_ROOM: usize = 1 << 20;

/// The home folder that the user database names for this account, whatever `HOME` says.
pub fn account_home() -> Result<PathBuf, PortError> {
    let user = effective_user();
    let mut room = 1024;
    while room <= MOST_ROOM {
        match home_of(user, room) {
            Err(error) if error.raw_os_error() == Some(libc::ERANGE) => room *= 2,
            found => return found.map_err(port_error),
        }
    }
    let text = "the entry of this account is too long to read";
    Err(PortError::Other(text.to_owned()))
}

/// Reads the home of `user` with `room` bytes for the texts of its entry.
fn home_of(user: libc::uid_t, room: usize) -> io::Result<PathBuf> {
    let mut buffer: Vec<libc::c_char> = vec![0; room];
    let mut entry = MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: `entry` and `found` are our own, and `buffer` is as long as the length given.
    let status = unsafe {
        libc::getpwuid_r(
            user,
            entry.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    if found.is_null() {
        return Err(io::Error::other("this account is not in the user database"));
    }
    // SAFETY: `found` is not null, so the call succeeded and filled in `entry`.
    let home = unsafe { entry.assume_init() }.pw_dir;
    if home.is_null() {
        return Err(io::Error::other("this account has no home folder"));
    }
    // SAFETY: `home` ends in a zero and points into `buffer`, which is still alive.
    let home = unsafe { CStr::from_ptr(home) };
    Ok(PathBuf::from(OsStr::from_bytes(home.to_bytes())))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    use super::*;

    // Reads only the folder itself, nothing in it.
    #[test]
    fn finds_a_folder_that_this_account_owns() {
        let home = account_home().unwrap();
        let metadata = fs::metadata(&home).unwrap();
        assert!(home.is_absolute() && metadata.is_dir());
        assert_eq!(metadata.uid(), effective_user());
    }

    #[test]
    fn says_that_the_room_is_too_small() {
        let error = home_of(effective_user(), 1).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ERANGE));
    }
}
