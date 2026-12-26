//! The only place that deletes, and the way into the Trash.
//!
//! Both empty a cache folder and leave the folder itself. No link is followed, and nothing is
//! forced: an entry that cannot be removed stays, and the others are still removed.

use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use desilt_core::guard::{ClearedPath, FileIdentity};
use desilt_core::ports::{PortError, Remover};

use crate::macos::{port_error, trash};

/// Empties cache folders on this Mac.
pub struct FsRemover;

impl Remover for FsRemover {
    fn trash_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        // First of all, so that nothing is moved when it refuses.
        #[cfg(debug_assertions)]
        refuse_the_accounts_volume(target.as_path())?;
        empty(&target, |entry, _| trash::move_to_trash(entry))
    }

    fn delete_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        empty(&target, delete)
    }
}

/// Keeps debug builds, and so every test, away from the user's own Trash. The Trash belongs to
/// a volume: what is moved from a temporary folder lands in the same one as the user's files.
#[cfg(debug_assertions)]
fn refuse_the_accounts_volume(folder: &Path) -> Result<(), PortError> {
    let volume = |path: &Path| fs::metadata(path).ok().map(|metadata| metadata.dev());
    let home = crate::macos::account::account_home().ok();
    if may_trash(volume(folder), home.as_deref().and_then(volume)) {
        return Ok(());
    }
    let text = "a debug build moves nothing to the Trash of the volume that holds your home";
    Err(PortError::Other(text.to_owned()))
}

/// Whether a debug build may use the Trash of the volume `folder`, `home` being the volume of
/// the account's home. `None` is a volume that could not be told.
#[cfg(any(debug_assertions, test))]
fn may_trash(folder: Option<u64>, home: Option<u64>) -> bool {
    matches!((folder, home), (Some(folder), Some(home)) if folder != home)
}

/// Removes each entry of the cleared folder with `remove`, which gets the entry and what it is.
fn empty(
    target: &ClearedPath,
    remove: impl Fn(&Path, &Metadata) -> io::Result<()>,
) -> Result<(), PortError> {
    let folder = target.as_path();
    let listed: io::Result<Vec<PathBuf>> =
        fs::read_dir(folder).and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect());
    let entries = listed.map_err(port_error)?;
    // Right before the first entry is touched.
    check_unchanged(target)?;
    let volume = target.identity().device;
    let left: Vec<(PathBuf, io::Error)> = entries
        .into_iter()
        .filter_map(|entry| {
            let error = remove_entry(&entry, volume, &remove).err()?;
            Some((entry, error))
        })
        .collect();
    report(&left)
}

/// Fails unless the path still leads to the folder that was cleared, itself and no link.
fn check_unchanged(target: &ClearedPath) -> Result<(), PortError> {
    let metadata = fs::symlink_metadata(target.as_path()).map_err(port_error)?;
    let found = FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    };
    if found == target.identity() {
        return Ok(());
    }
    let text = "the folder was replaced after it was checked, so nothing was removed";
    Err(PortError::Other(text.to_owned()))
}

/// Removes one entry of a folder on `volume`. One that is gone already is done.
fn remove_entry(
    entry: &Path,
    volume: u64,
    remove: impl Fn(&Path, &Metadata) -> io::Result<()>,
) -> io::Result<()> {
    let removed = fs::symlink_metadata(entry).and_then(|metadata| {
        if metadata.is_dir() {
            check_one_volume(entry, volume)?;
        }
        remove(entry, &metadata)
    });
    // Asked of the entry itself: a "not found" from deeper inside leaves it in place.
    let is_gone = || {
        let found = fs::symlink_metadata(entry);
        found.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    };
    match removed {
        Err(_) if is_gone() => Ok(()),
        removed => removed,
    }
}

/// Deletes one entry for good. A link is removed itself, at the top or deeper.
#[expect(
    clippy::disallowed_methods,
    reason = "this is the one place that deletes"
)]
fn delete(entry: &Path, metadata: &Metadata) -> io::Result<()> {
    if metadata.is_dir() {
        fs::remove_dir_all(entry)
    } else {
        fs::remove_file(entry)
    }
}

/// Fails when `folder`, or a folder inside it, is not on `volume`: something is mounted there,
/// and `remove_dir_all` would go in and delete what it holds.
/// Test: delete_leaves_an_entry_that_holds_a_mounted_volume.
fn check_one_volume(folder: &Path, volume: u64) -> io::Result<()> {
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        if fs::symlink_metadata(&folder)?.dev() != volume {
            return Err(io::Error::other("another volume is mounted in it"));
        }
        waiting.extend(subfolders(&folder)?);
    }
    Ok(())
}

/// The folders directly inside `folder`, links left out.
fn subfolders(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        // Nothing can be deleted from a folder that cannot be read either.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(Vec::new()),
        entries => entries?,
    };
    let folder_of = |entry: io::Result<fs::DirEntry>| {
        let entry = entry?;
        Ok(entry.file_type()?.is_dir().then(|| entry.path()))
    };
    entries
        .filter_map(|entry| folder_of(entry).transpose())
        .collect()
}

/// One sentence for the user about the entries that are still there.
fn report(left: &[(PathBuf, io::Error)]) -> Result<(), PortError> {
    let Some((entry, error)) = left.first() else {
        return Ok(());
    };
    let entries = if left.len() == 1 {
        "entry is"
    } else {
        "entries are"
    };
    // Quoted with its escapes, as a name may hold a line break.
    let name = entry.file_name().unwrap_or(entry.as_os_str());
    let reason = error.to_string().replace('\n', " ");
    Err(PortError::Other(format!(
        "{} {entries} left in the folder, the first being {name:?}: {}",
        left.len(),
        reason.trim_end_matches('.')
    )))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    use super::*;

    #[test]
    fn allows_the_trash_of_another_volume_only() {
        assert!(may_trash(Some(2), Some(1)));
        assert!(!may_trash(Some(1), Some(1)));
    }

    #[test]
    fn refuses_the_trash_when_a_volume_cannot_be_told() {
        for (folder, home) in [(None, Some(1)), (Some(1), None), (None, None)] {
            assert!(!may_trash(folder, home), "{folder:?} {home:?}");
        }
    }

    // A volume number that no folder here has stands for a mounted one.
    #[test]
    fn refuses_a_folder_that_holds_another_volume() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("a/b")).unwrap();
        let volume = fs::metadata(temp.path()).unwrap().dev();
        assert!(check_one_volume(temp.path(), volume).is_ok());
        assert!(check_one_volume(temp.path(), volume + 1).is_err());
    }
}
