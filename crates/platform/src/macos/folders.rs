//! Whether a path or an argument leads into one of some folders.
//!
//! The folders are compared as they are spelled, without ASCII case: the disk as macOS sets it
//! up takes both cases for one.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// Whether `path` is one of `folders` or lies in one.
pub(crate) fn lies_in(path: &Path, folders: &[PathBuf]) -> bool {
    let path = path.as_os_str().as_bytes();
    folders.iter().any(|folder| leads_into(path, folder))
}

/// Whether `argument` holds the path of one of `folders`, followed by `/` or by its end, as
/// `--dir=<folder>` does.
pub(crate) fn names_one_of(argument: &[u8], folders: &[PathBuf]) -> bool {
    (0..argument.len()).any(|start| {
        let text = &argument[start..];
        folders.iter().any(|folder| leads_into(text, folder))
    })
}

/// Where `path` leads for a program whose current folder is `current`. Each `.` and `..` is taken
/// out as it is spelled, so a link before a `..` is not followed.
pub(crate) fn seen_from(current: &Path, path: &[u8]) -> PathBuf {
    let mut whole = PathBuf::new();
    for part in current.join(OsStr::from_bytes(path)).components() {
        match part {
            Component::CurDir => {}
            // At the top it stays there, as the system does.
            Component::ParentDir => drop(whole.pop()),
            part => whole.push(part),
        }
    }
    whole
}

/// Whether `text` begins with the path of `folder`, and no longer name.
fn leads_into(text: &[u8], folder: &Path) -> bool {
    let folder = folder.as_os_str().as_bytes();
    let folder = folder.strip_suffix(b"/").unwrap_or(folder);
    let Some((start, rest)) = text.split_at_checked(folder.len()) else {
        return false;
    };
    start.eq_ignore_ascii_case(folder) && matches!(rest.first(), None | Some(b'/'))
}
