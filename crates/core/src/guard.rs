//! The last check before anything is removed.
//!
//! Cleaning rules are data and may be wrong. Whatever they say, a path that reaches documents,
//! photos, keys, mail or anything outside the home folder is refused here. The decision is made
//! from facts passed in, so this module never reads the disk.

use std::path::{Component, Path, PathBuf};

/// Which file or folder a path led to when it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
}

/// What was read from the disk about one path.
///
/// `path` is absolute and in its on-disk spelling.
#[derive(Debug, Clone)]
pub struct PathFacts {
    pub path: PathBuf,
    pub identity: FileIdentity,
    pub crosses_symlink: bool,
    pub owned_by_user: bool,
}

/// What the guard holds every path against.
#[derive(Debug, Clone)]
pub struct Policy {
    pub home: PathBuf,
    pub home_device: u64,
    /// Absolute paths that may not be removed, nor anything inside or around them.
    pub protected: Vec<PathBuf>,
    /// Not used by the guard; the survey reads it.
    pub cache_roots: Vec<PathBuf>,
}

/// Why a path may not be removed. The guard checks in this order and reports the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotPlainPath,
    OutsideHome,
    Protected,
    Symlink,
    OtherVolume,
    NotOwned,
    /// Given by the survey after looking inside a folder, never by the guard.
    ContainsRepository,
    ChangedSinceScan,
}

/// A path that passed the guard: it may be measured and shown, but not yet removed.
#[derive(Debug, Clone)]
pub struct ApprovedPath {
    path: PathBuf,
    identity: FileIdentity,
}

impl ApprovedPath {
    /// The approved path.
    pub fn as_path(&self) -> &Path {
        &self.path
    }
}

/// A path that passed the guard again right before its removal.
///
/// Only [`clear`] makes one. It cannot be written out by hand:
///
/// ```compile_fail
/// use std::path::PathBuf;
/// use desilt_core::guard::{ClearedPath, FileIdentity, PathFacts};
/// let path = PathBuf::from("/Users/u/Library/Caches/X");
/// let identity = FileIdentity { device: 1, inode: 2 };
/// let forged = ClearedPath { path, identity };
/// ```
///
/// The same lines compile with a type whose fields are public:
///
/// ```
/// use std::path::PathBuf;
/// use desilt_core::guard::{ClearedPath, FileIdentity, PathFacts};
/// let path = PathBuf::from("/Users/u/Library/Caches/X");
/// let identity = FileIdentity { device: 1, inode: 2 };
/// let facts = PathFacts { path, identity, crosses_symlink: false, owned_by_user: true };
/// ```
///
/// One clearance is good for one removal:
///
/// ```compile_fail
/// use desilt_core::guard::ClearedPath;
/// fn remove(_: ClearedPath) {}
/// fn use_it(cleared: ClearedPath) {
///     remove(cleared);
///     remove(cleared);
/// }
/// ```
///
/// ```
/// use desilt_core::guard::ClearedPath;
/// fn remove(_: ClearedPath) {}
/// fn use_it(cleared: ClearedPath) {
///     remove(cleared);
/// }
/// ```
#[derive(Debug)]
pub struct ClearedPath {
    path: PathBuf,
    identity: FileIdentity,
}

impl ClearedPath {
    /// The path to remove.
    pub fn as_path(&self) -> &Path {
        &self.path
    }

    /// What the path led to when it was cleared.
    pub fn identity(&self) -> FileIdentity {
        self.identity
    }
}

/// Decides whether the path the facts describe may be removed at all.
pub fn approve(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal> {
    check(&facts, policy)?;
    Ok(ApprovedPath {
        path: facts.path,
        identity: facts.identity,
    })
}

/// Checks an approved path again with facts read just before its removal.
pub fn clear(
    approved: &ApprovedPath,
    fresh: PathFacts,
    policy: &Policy,
) -> Result<ClearedPath, Refusal> {
    check(&fresh, policy)?;
    if fresh.path != approved.path || fresh.identity != approved.identity {
        return Err(Refusal::ChangedSinceScan);
    }
    Ok(ClearedPath {
        path: fresh.path,
        identity: fresh.identity,
    })
}

fn check(facts: &PathFacts, policy: &Policy) -> Result<(), Refusal> {
    let path = facts.path.as_path();
    if !is_plain(path) {
        return Err(Refusal::NotPlainPath);
    }
    if !is_below_home(path, &policy.home) {
        return Err(Refusal::OutsideHome);
    }
    if policy.protected.iter().any(|folder| overlaps(path, folder)) {
        return Err(Refusal::Protected);
    }
    if facts.crosses_symlink {
        return Err(Refusal::Symlink);
    }
    if facts.identity.device != policy.home_device {
        return Err(Refusal::OtherVolume);
    }
    if !facts.owned_by_user {
        return Err(Refusal::NotOwned);
    }
    Ok(())
}

/// Whether the path is absolute and cannot lead anywhere but where it reads.
fn is_plain(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

/// A home of nothing or of `/` would take in the whole disk, so nothing is below it.
fn is_below_home(path: &Path, home: &Path) -> bool {
    home.components().count() > 1 && is_within(path, home) && !is_within(home, path)
}

/// Whether removing `path` would reach into `folder`.
fn overlaps(path: &Path, folder: &Path) -> bool {
    is_within(path, folder) || is_within(folder, path)
}

/// Whether `path` is `base` or lies inside it. Names are compared one by one, ignoring ASCII
/// case as APFS does by default.
fn is_within(path: &Path, base: &Path) -> bool {
    let mut parts = path.components();
    base.components().all(|expected| {
        let expected = expected.as_os_str();
        parts
            .next()
            .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(expected))
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const HOME: &str = "/Users/u";

    fn policy() -> Policy {
        let home = PathBuf::from(HOME);
        let protected = [
            "Documents",
            ".ssh",
            "Library/Application Support",
            "Library/CloudStorage",
        ];
        Policy {
            protected: protected.iter().map(|name| home.join(name)).collect(),
            cache_roots: vec![home.join("Library/Caches")],
            home_device: 1,
            home,
        }
    }

    fn facts(path: &str) -> PathFacts {
        PathFacts {
            path: PathBuf::from(path),
            identity: FileIdentity {
                device: 1,
                inode: 10,
            },
            crosses_symlink: false,
            owned_by_user: true,
        }
    }

    fn refusal(facts: PathFacts) -> Option<Refusal> {
        approve(facts, &policy()).err()
    }

    fn assert_refused(paths: &[&str], expected: Refusal) {
        for path in paths {
            assert_eq!(refusal(facts(path)), Some(expected), "{path:?}");
        }
    }

    const CACHE: &str = "/Users/u/Library/Caches/X";

    fn approved_cache() -> Result<ApprovedPath, Refusal> {
        approve(facts(CACHE), &policy())
    }

    fn clearing(fresh: PathFacts) -> Result<Option<Refusal>, Refusal> {
        Ok(clear(&approved_cache()?, fresh, &policy()).err())
    }

    #[test]
    fn approves_a_cache_folder() -> Result<(), Refusal> {
        assert_eq!(approved_cache()?.as_path(), Path::new(CACHE));
        Ok(())
    }

    #[test]
    fn clears_an_unchanged_folder() -> Result<(), Refusal> {
        let cleared = clear(&approved_cache()?, facts(CACHE), &policy())?;
        assert_eq!(cleared.as_path(), Path::new(CACHE));
        assert_eq!(cleared.identity(), facts(CACHE).identity);
        Ok(())
    }

    #[test]
    fn refuses_home_its_parents_and_other_places() {
        let paths = [
            "/",
            "/Users",
            "/Users/u",
            "/etc",
            "/Users/u2/Library/Caches",
        ];
        assert_refused(&paths, Refusal::OutsideHome);
    }

    #[test]
    fn refuses_everything_when_home_is_not_a_folder_below_the_root() {
        for home in ["", "/"] {
            let policy = Policy {
                home: PathBuf::from(home),
                ..policy()
            };
            let refused = approve(facts(CACHE), &policy).err();
            assert_eq!(refused, Some(Refusal::OutsideHome), "{home:?}");
        }
    }

    #[test]
    fn refuses_a_protected_folder_its_content_and_its_parent() {
        let paths = [
            "/Users/u/Documents",
            "/Users/u/Documents/a",
            "/Users/u/Library",
        ];
        assert_refused(&paths, Refusal::Protected);
    }

    #[test]
    fn compares_protected_names_without_case() {
        assert_refused(&["/Users/u/DOCUMENTS/a"], Refusal::Protected);
    }

    #[test]
    fn compares_the_home_folder_without_case() {
        assert_eq!(refusal(facts("/users/U/Library/Caches/X")), None);
        assert_refused(&["/USERS/U"], Refusal::OutsideHome);
    }

    #[test]
    fn does_not_take_a_longer_name_for_a_protected_one() {
        assert_eq!(refusal(facts("/Users/u/Documents2")), None);
    }

    #[test]
    fn refuses_dot_dot_and_relative_paths() {
        let paths = [
            "/Users/u/Library/Caches/../../Documents",
            "/Users/u/Library/Caches/..",
            "Library/Caches",
            "./Users/u/Library/Caches",
            "",
        ];
        assert_refused(&paths, Refusal::NotPlainPath);
    }

    #[test]
    fn refuses_symlink_other_volume_and_other_owner() {
        let link = PathFacts {
            crosses_symlink: true,
            ..facts(CACHE)
        };
        assert_eq!(refusal(link), Some(Refusal::Symlink));
        let mut elsewhere = facts(CACHE);
        elsewhere.identity.device = 2;
        assert_eq!(refusal(elsewhere), Some(Refusal::OtherVolume));
        let foreign = PathFacts {
            owned_by_user: false,
            ..facts(CACHE)
        };
        assert_eq!(refusal(foreign), Some(Refusal::NotOwned));
    }

    // Each step mends the first fault, so the next one in line must be reported.
    #[test]
    fn reports_the_first_refusal_in_the_order_of_the_enum() {
        let mut bad = facts("/etc/..");
        bad.crosses_symlink = true;
        bad.identity.device = 2;
        bad.owned_by_user = false;
        assert_eq!(refusal(bad.clone()), Some(Refusal::NotPlainPath));
        bad.path = PathBuf::from("/etc");
        assert_eq!(refusal(bad.clone()), Some(Refusal::OutsideHome));
        bad.path = PathBuf::from("/Users/u/Documents");
        assert_eq!(refusal(bad.clone()), Some(Refusal::Protected));
        bad.path = PathBuf::from(CACHE);
        assert_eq!(refusal(bad.clone()), Some(Refusal::Symlink));
        bad.crosses_symlink = false;
        assert_eq!(refusal(bad.clone()), Some(Refusal::OtherVolume));
        bad.identity.device = 1;
        assert_eq!(refusal(bad), Some(Refusal::NotOwned));
    }

    #[test]
    fn clearing_fails_when_the_folder_was_replaced() -> Result<(), Refusal> {
        let mut fresh = facts(CACHE);
        fresh.identity.inode = 11;
        assert_eq!(clearing(fresh)?, Some(Refusal::ChangedSinceScan));
        Ok(())
    }

    #[test]
    fn clearing_fails_for_a_different_path() -> Result<(), Refusal> {
        let fresh = facts("/Users/u/Library/Caches/Y");
        assert_eq!(clearing(fresh)?, Some(Refusal::ChangedSinceScan));
        Ok(())
    }

    #[test]
    fn clearing_fails_when_it_became_a_symlink() -> Result<(), Refusal> {
        let mut fresh = facts(CACHE);
        fresh.identity.inode = 11;
        fresh.crosses_symlink = true;
        assert_eq!(clearing(fresh)?, Some(Refusal::Symlink));
        Ok(())
    }

    #[test]
    fn clearing_checks_the_policy_again() -> Result<(), Refusal> {
        let mut stricter = policy();
        stricter.protected.push(PathBuf::from(CACHE));
        let refused = clear(&approved_cache()?, facts(CACHE), &stricter).err();
        assert_eq!(refused, Some(Refusal::Protected));
        Ok(())
    }

    // Works on lower-cased text, so that a mistake in the guard's own comparison of
    // components cannot hide itself here.
    fn is_safe_to_approve(path: &str, protected: &[PathBuf]) -> bool {
        let folder = |text: &str| {
            let lower = text.to_ascii_lowercase();
            let names = lower.split('/').filter(|name| !matches!(*name, "" | "."));
            names.map(|name| format!("/{name}")).collect::<String>() + "/"
        };
        let (path, home) = (folder(path), folder(HOME));
        let touches = |other: &PathBuf| {
            let other = folder(&other.to_string_lossy());
            path.starts_with(&other) || other.starts_with(&path)
        };
        path.starts_with(&home)
            && path != home
            && !path.contains("/../")
            && !protected.iter().any(touches)
    }

    fn path_below_home() -> impl Strategy<Value = String> {
        let names = vec![
            "Library",
            "Caches",
            "Documents",
            "documents",
            ".ssh",
            "..",
            ".",
            "a b",
            "ạ",
        ];
        let parts = prop::collection::vec(prop::sample::select(names), 1..=6);
        parts.prop_map(|parts| format!("{HOME}/{}", parts.join("/")))
    }

    proptest! {
        #[test]
        fn never_approves_anything_touching_a_protected_folder(path in path_below_home()) {
            if approve(facts(&path), &policy()).is_ok() {
                prop_assert!(is_safe_to_approve(&path, &policy().protected), "{path}");
            }
        }
    }
}
