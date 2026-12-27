//! Moves to the Trash through `NSFileManager`. It asks no other program, so macOS does not ask
//! the user to let this one control the Finder.

use std::io;
use std::path::{Path, PathBuf};

use objc2_foundation::{NSFileManager, NSURL};

/// Moves what is at `path`, a link itself and not what it leads to, to the Trash of the volume
/// that holds it. Returns where it lies now, which has another name when that one was taken
/// there. `None` when the system does not say. Test: trash_moves_content_to_the_volume_trash.
///
/// Only the remover may call this: it holds the lock that keeps debug builds, and so the
/// tests, out of the user's own Trash.
pub(crate) fn move_to_trash(path: &Path) -> io::Result<Option<PathBuf>> {
    // `from_file_path` for folders and links too: it writes the path with no `/` at the end.
    let url = NSURL::from_file_path(path)
        .ok_or_else(|| io::Error::other("its name cannot be given to the Trash"))?;
    let mut moved_to = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut moved_to))
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))?;
    Ok(moved_to.and_then(|url| path_of(&url)))
}

/// Without the `/` that the address of a folder ends with.
fn path_of(url: &NSURL) -> Option<PathBuf> {
    let path = url.to_file_path()?;
    Some(path.components().collect())
}

// Nothing here is moved. The tests that do so have a disk image of their own.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_path_of_a_folder_as_that_of_a_file() {
        let there = "/Users/u/.Trash/target 18.22.31";
        for url in [
            NSURL::from_directory_path(there),
            NSURL::from_file_path(there),
        ] {
            let path = path_of(&url.unwrap()).unwrap();
            assert_eq!(path.as_os_str(), there);
        }
    }
}
