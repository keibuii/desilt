//! The only place that deletes, and the way into the Trash.
//!
//! A cache folder is emptied and stays itself. A build folder goes whole. No link is followed,
//! and nothing is forced: an entry of a cache that cannot be removed stays, and the others are
//! still removed.

use std::cell::Cell;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use desilt_core::guard::{ClearedFolder, ClearedPath};
use desilt_core::ports::{PortError, Remover};

use crate::macos::paths::leads_to_cleared;
use crate::macos::{port_error, trash};

/// Empties cache folders and removes build folders on this Mac.
pub struct FsRemover;

impl Remover for FsRemover {
    fn trash_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        // First of all, so that nothing is moved when it refuses.
        #[cfg(debug_assertions)]
        refuse_the_accounts_volume(target.as_path())?;
        empty(&target, |entry, _| {
            trash::move_to_trash(entry)?;
            Ok(())
        })
    }

    fn delete_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        empty(&target, delete)
    }

    fn trash_folder(&self, target: ClearedFolder) -> Result<Option<PathBuf>, PortError> {
        // First of all, as above.
        #[cfg(debug_assertions)]
        refuse_the_accounts_volume(target.as_path())?;
        remove_whole(&target, |folder, _| Ok(trash::move_to_trash(folder)?))
    }

    fn delete_folder(&self, target: ClearedFolder) -> Result<(), PortError> {
        remove_whole(&target, delete)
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

/// Why an entry is still there.
struct Stuck {
    reason: io::Error,
    /// Whether part of what it held may be gone all the same.
    partly: bool,
}

impl Stuck {
    /// The reason in one line, to be put into a sentence.
    fn said(&self) -> String {
        let reason = self.reason.to_string().replace('\n', " ");
        reason.trim_end_matches('.').to_owned()
    }
}

impl From<io::Error> for Stuck {
    fn from(reason: io::Error) -> Stuck {
        Stuck {
            reason,
            partly: false,
        }
    }
}

/// Removes each entry of the cleared folder with `remove`, which gets the entry and what it is.
fn empty(
    target: &ClearedPath,
    remove: impl Fn(&Path, &Metadata) -> Result<(), Stuck>,
) -> Result<(), PortError> {
    let folder = target.as_path();
    let listed: io::Result<Vec<PathBuf>> =
        fs::read_dir(folder).and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect());
    let entries = listed.map_err(port_error)?;
    let volume = target.identity().device;
    // Noted as it happens: an entry of a folder that was moved away reads as gone, and so
    // drops out of `left`.
    let partly = Cell::new(false);
    let remove = |entry: &Path, metadata: &Metadata| {
        remove(entry, metadata).inspect_err(|stuck| partly.set(partly.get() || stuck.partly))
    };
    let tried = |count| Tried {
        count,
        partly: partly.get(),
    };
    let count = entries.len();
    let mut left = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        // Before every entry: each is reached by its path, which a replaced folder would lead
        // somewhere else.
        check_unchanged(target, tried(index))?;
        if let Err(stuck) = remove_entry(&entry, volume, remove) {
            left.push((entry, stuck));
        }
    }
    // Once more, for the last entry.
    check_unchanged(target, tried(count))?;
    report(&left)
}

/// The entries that removal was tried on so far.
struct Tried {
    count: usize,
    /// Whether one of them failed after part of what it held may have gone.
    partly: bool,
}

/// Fails unless the path still leads to the folder that was cleared, itself and no link.
fn check_unchanged(target: &ClearedPath, tried: Tried) -> Result<(), PortError> {
    match leads_to_cleared(target) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => return Err(cannot_check(error, tried)),
    }
    if tried.count == 0 {
        let text = "the folder was replaced after it was checked, so nothing was removed";
        return Err(PortError::Other(text.to_owned()));
    }
    let text = "the folder was replaced while it was being emptied, so the rest was left alone";
    Err(PortError::Other(format!("{text}{}", tried.note())))
}

fn cannot_check(error: io::Error, tried: Tried) -> PortError {
    if tried.count == 0 {
        return port_error(error);
    }
    let text = "the folder could not be checked while it was being emptied, so the rest was left";
    PortError::Other(format!("{text} alone{}: {error}", tried.note()))
}

impl Tried {
    /// What a removal that stopped midway has to add about the entries it was tried on.
    fn note(&self) -> &'static str {
        if self.partly {
            ", though part of an entry tried before may already be removed"
        } else {
            ""
        }
    }
}

/// Removes the cleared folder itself with `remove`, as one entry of the folder it is in. One
/// that is not there any more is a failure: it may have been moved, and nothing was removed.
/// Returns what `remove` does.
fn remove_whole<T>(
    target: &ClearedFolder,
    remove: impl Fn(&Path, &Metadata) -> Result<T, Stuck>,
) -> Result<T, PortError> {
    // Asked last of all, as the walk for other volumes takes a while in a big folder.
    let remove = |folder: &Path, metadata: &Metadata| {
        if !leads_to_cleared(target)? {
            let text = "the folder was moved or replaced after it was checked";
            return Err(io::Error::other(text).into());
        }
        remove(folder, metadata)
    };
    remove_on(target.identity().device, target.as_path(), remove).map_err(|stuck| {
        let left = if stuck.partly {
            // All of it, when another program was removing it too.
            "removing the folder stopped midway, and part or all of it may already be gone"
        } else {
            "nothing was removed"
        };
        PortError::Other(format!("{left}: {}", stuck.said()))
    })
}

/// Removes one entry of a folder on `volume`. One that is gone already is done.
fn remove_entry(
    entry: &Path,
    volume: u64,
    remove: impl Fn(&Path, &Metadata) -> Result<(), Stuck>,
) -> Result<(), Stuck> {
    let removed = remove_on(volume, entry, remove);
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

/// Removes what is at `path`, unless a part of it is on another volume than `volume`.
fn remove_on<T>(
    volume: u64,
    path: &Path,
    remove: impl Fn(&Path, &Metadata) -> Result<T, Stuck>,
) -> Result<T, Stuck> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        check_one_volume(path, volume, device_of)?;
    }
    remove(path, &metadata)
}

/// Deletes one entry for good. A link is removed itself, at the top or deeper.
#[expect(
    clippy::disallowed_methods,
    reason = "this is the one place that deletes"
)]
fn delete(entry: &Path, metadata: &Metadata) -> Result<(), Stuck> {
    if !metadata.is_dir() {
        return Ok(fs::remove_file(entry)?);
    }
    // It stops where it fails, and what it removed until then is gone.
    fs::remove_dir_all(entry).map_err(|reason| Stuck {
        reason,
        partly: true,
    })
}

/// Fails when `folder`, or a folder inside it, is not on `volume`: something is mounted there,
/// and `remove_dir_all` would go in and delete what it holds. `device_of` says which volume a
/// folder is on. Test: delete_leaves_an_entry_that_holds_a_mounted_volume.
fn check_one_volume(
    folder: &Path,
    volume: u64,
    device_of: impl Fn(&Path) -> io::Result<u64>,
) -> io::Result<()> {
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        match folders_on(&folder, volume, &device_of) {
            // Gone since its name was read, so there is nothing in it.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            inside => waiting.extend(inside?),
        }
    }
    Ok(())
}

/// The folders directly inside `folder`, which has to be on `volume`.
fn folders_on(
    folder: &Path,
    volume: u64,
    device_of: impl Fn(&Path) -> io::Result<u64>,
) -> io::Result<Vec<PathBuf>> {
    if device_of(folder)? != volume {
        return Err(io::Error::other("another volume is mounted in it"));
    }
    subfolders(folder, |entry| Ok(entry.file_type()?.is_dir()))
}

fn device_of(folder: &Path) -> io::Result<u64> {
    fs::symlink_metadata(folder).map(|metadata| metadata.dev())
}

/// The folders directly inside `folder`, links left out. `is_dir` says what an entry is.
fn subfolders(
    folder: &Path,
    is_dir: impl Fn(&fs::DirEntry) -> io::Result<bool>,
) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        // Deleting cannot get into a folder that cannot be read either. The Trash moves an
        // entry whole and deletes nothing, whatever such a folder holds.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(Vec::new()),
        entries => entries?,
    };
    let folder_of = |entry: io::Result<fs::DirEntry>| {
        let entry = entry?;
        match is_dir(&entry) {
            // Only this entry is gone. The others may still hold a mounted volume.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            is_dir => Ok(is_dir?.then(|| entry.path())),
        }
    };
    entries
        .filter_map(|entry| folder_of(entry).transpose())
        .collect()
}

/// One sentence for the user about the entries that are still there.
fn report(left: &[(PathBuf, Stuck)]) -> Result<(), PortError> {
    let Some((entry, stuck)) = left.first() else {
        return Ok(());
    };
    let entries = if left.len() == 1 {
        "entry is"
    } else {
        "entries are"
    };
    // Quoted with its escapes, as a name may hold a line break.
    let name = entry.file_name().unwrap_or(entry.as_os_str());
    let partly = if left.iter().any(|(_, stuck)| stuck.partly) {
        ", and part of what is left may already be removed"
    } else {
        ""
    };
    Err(PortError::Other(format!(
        "{} {entries} left in the folder, the first being {name:?}: {}{partly}",
        left.len(),
        stuck.said()
    )))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use desilt_core::guard::{approve, clear};
    use desilt_core::ports::PathInspector;
    use tempfile::TempDir;

    use super::*;
    use crate::macos::paths::{MacPaths, policy_for};

    /// A home in a temporary folder: a cache with `names` as files, and a neighbour of it
    /// with files of the same names.
    struct Home {
        _temp: TempDir,
        cache: PathBuf,
        neighbour: PathBuf,
        aside: PathBuf,
    }

    impl Home {
        fn new(names: &[&str]) -> Home {
            let temp = tempfile::tempdir().unwrap();
            let home = fs::canonicalize(temp.path()).unwrap().join("home");
            let cache = home.join("Library/Caches/selected");
            let neighbour = home.join("Library/Caches/neighbour");
            for folder in [&cache, &neighbour] {
                fs::create_dir_all(folder).unwrap();
                names
                    .iter()
                    .for_each(|name| fs::write(folder.join(name), "stays").unwrap());
            }
            Home {
                aside: home.join("aside"),
                _temp: temp,
                cache,
                neighbour,
            }
        }

        fn cleared(&self) -> ClearedPath {
            let home = self.aside.parent().unwrap().to_path_buf();
            let policy = policy_for(&home).unwrap();
            let paths = MacPaths { home };
            let approved = approve(paths.facts(&self.cache).unwrap(), &policy).unwrap();
            clear(&approved, paths.facts(&self.cache).unwrap(), &policy).unwrap()
        }

        #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
        fn move_cache_away(&self) {
            fs::rename(&self.cache, &self.aside).unwrap();
        }

        fn link_to_neighbour_in_its_place(&self) {
            self.move_cache_away();
            symlink(&self.neighbour, &self.cache).unwrap();
        }
    }

    fn count(folder: &Path) -> usize {
        fs::read_dir(folder).unwrap().count()
    }

    fn assert_stopped_midway(result: Result<(), PortError>) {
        let Err(PortError::Other(message)) = result else {
            panic!("{result:?}");
        };
        assert!(message.contains("the rest was left alone"), "{message}");
        assert!(!message.contains("nothing was removed"), "{message}");
    }

    /// Empties the cache of a home with three files, and calls `swap` once the first is gone.
    fn swap_after_the_first(swap: fn(&Home)) -> Home {
        let home = Home::new(&["a", "b", "c"]);
        let removed = Cell::new(0);
        let result = empty(&home.cleared(), |entry, metadata| {
            delete(entry, metadata)?;
            removed.set(removed.get() + 1);
            if removed.get() == 1 {
                swap(&home);
            }
            Ok(())
        });
        assert_stopped_midway(result);
        assert_eq!(removed.get(), 1);
        assert_eq!(count(&home.aside), 2);
        assert_eq!(count(&home.neighbour), 3);
        home
    }

    #[test]
    fn stops_when_a_link_takes_the_place_of_the_folder() {
        swap_after_the_first(Home::link_to_neighbour_in_its_place);
    }

    #[test]
    fn stops_when_the_folder_is_moved_away() {
        swap_after_the_first(Home::move_cache_away);
    }

    // The entry is then "not found", which must not count as removed.
    #[test]
    fn fails_when_the_folder_is_moved_away_before_the_last_removal() {
        let home = Home::new(&["a"]);

        let result = empty(&home.cleared(), |entry, metadata| {
            home.move_cache_away();
            delete(entry, metadata)
        });

        assert_stopped_midway(result);
        assert_eq!(count(&home.aside), 1);
    }

    // The answer for one entry must not stand for the whole folder.
    #[test]
    fn skips_only_the_entry_that_vanished_in_a_folder() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["gone", "kept", "other"] {
            fs::create_dir(temp.path().join(name)).unwrap();
        }

        let mut found = subfolders(temp.path(), |entry| {
            if entry.file_name() == "gone" {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(true)
        })
        .unwrap();

        found.sort();
        assert_eq!(found, [temp.path().join("kept"), temp.path().join("other")]);
    }

    /// Fails to remove the first entry, saying whether part of it is gone, and calls `then`
    /// during the try numbered `when`.
    fn stop_after_a_stuck_entry(partly: bool, when: usize, then: fn(&Home)) -> String {
        let home = Home::new(&["a", "b", "c"]);
        let tries = Cell::new(0);
        let result = empty(&home.cleared(), |entry, metadata| {
            tries.set(tries.get() + 1);
            if tries.get() == when {
                then(&home);
            }
            if tries.get() > 1 {
                return delete(entry, metadata);
            }
            let reason = io::Error::other("no");
            Err(Stuck { reason, partly })
        });
        result.unwrap_err().to_string()
    }

    /// Takes away the right to look into the folder that holds the cache.
    fn close_the_parent(home: &Home) {
        set_mode(home.cache.parent().unwrap(), 0o000);
    }

    fn set_mode(folder: &Path, mode: u32) {
        fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
    }

    // Replaced while the stuck entry is tried, and while the one after it is.
    #[test]
    fn says_that_something_may_be_gone_when_the_folder_is_replaced_midway() {
        for when in [1, 2] {
            let replaced = |partly| stop_after_a_stuck_entry(partly, when, Home::move_cache_away);

            assert_eq!(
                replaced(true),
                "the folder was replaced while it was being emptied, so the rest was left \
                 alone, though part of an entry tried before may already be removed"
            );
            assert!(replaced(false).ends_with("the rest was left alone"));
        }
    }

    #[test]
    fn says_that_something_may_be_gone_when_the_folder_cannot_be_checked_midway() {
        let home = Home::new(&["a", "b"]);

        let result = empty(&home.cleared(), |_, _| {
            close_the_parent(&home);
            let reason = io::Error::other("no");
            Err(Stuck {
                reason,
                partly: true,
            })
        });

        set_mode(home.cache.parent().unwrap(), 0o755);
        let message = result.unwrap_err().to_string();
        assert!(message.contains("could not be checked"), "{message}");
        assert!(message.contains("may already be removed"), "{message}");
        assert!(!message.contains('\n'), "{message}");
    }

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

    /// A folder holding `a/b`, and the volume it is on.
    fn nested() -> (TempDir, u64) {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("a/b")).unwrap();
        let volume = device_of(temp.path()).unwrap();
        (temp, volume)
    }

    #[test]
    fn finds_another_volume_deep_inside_a_folder() {
        let (temp, volume) = nested();
        let mounted = temp.path().join("a/b");
        let lookup = |folder: &Path| Ok(volume + u64::from(folder == mounted));

        assert!(check_one_volume(temp.path(), volume, device_of).is_ok());
        assert!(check_one_volume(temp.path(), volume, lookup).is_err());
    }

    #[test]
    fn takes_a_folder_that_vanished_for_an_empty_one() {
        let (temp, volume) = nested();
        let gone = temp.path().join("a");
        let lookup = |folder: &Path| {
            if folder == gone {
                return Err(io::ErrorKind::NotFound.into());
            }
            device_of(folder)
        };

        assert!(check_one_volume(temp.path(), volume, lookup).is_ok());
        assert!(check_one_volume(&temp.path().join("missing"), volume, device_of).is_ok());
    }

    // A volume number that the entry is not on stands for a mounted one.
    #[test]
    fn does_not_remove_an_entry_on_another_volume() {
        let (temp, volume) = nested();
        let asked = Cell::new(false);

        let removed = remove_entry(&temp.path().join("a"), volume + 1, |_, _| {
            asked.set(true);
            Ok(())
        });

        assert!(removed.is_err() && !asked.get());
    }

    #[test]
    fn says_that_something_may_be_gone_only_where_it_may() {
        let message = |partly| {
            let reason = io::Error::other("no.");
            let left = [(PathBuf::from("/c/x"), Stuck { reason, partly })];
            report(&left).unwrap_err().to_string()
        };
        assert_eq!(
            message(false),
            "1 entry is left in the folder, the first being \"x\": no"
        );
        assert!(message(true).ends_with("may already be removed"));
    }
}
