//! Moves to the Trash through `NSFileManager`. It asks no other program, so macOS does not ask
//! the user to let this one control the Finder.

use std::io;
use std::path::Path;

use objc2_foundation::{NSFileManager, NSURL};

/// Moves what is at `path`, a link itself and not what it leads to, to the Trash of the volume
/// that holds it. Test: trash_moves_content_to_the_volume_trash.
///
/// Only the remover may call this: it holds the lock that keeps debug builds, and so the
/// tests, out of the user's own Trash.
pub(crate) fn move_to_trash(path: &Path) -> io::Result<()> {
    // `from_file_path` for folders and links too: it writes the path with no `/` at the end.
    let url = NSURL::from_file_path(path)
        .ok_or_else(|| io::Error::other("its name cannot be given to the Trash"))?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}
