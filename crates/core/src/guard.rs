//! The last check before anything is removed.
//!
//! Cleaning rules are data and may be wrong. Whatever they say, only a path in a known cache
//! folder passes, or for a build folder one in a folder that the user named, and one that
//! reaches documents, photos, keys, mail or anything outside the home folder is refused even
//! there. The decision is made from facts passed in, so this module never reads the disk.

use std::path::{Component, Path, PathBuf};

use crate::evidence::Proof;

/// Which file or folder a path led to when it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
}

/// What was read from the disk about one path.
///
/// The guard trusts these facts, and they describe the path itself only. It does not see what
/// is inside a folder: mounted volumes, files of other users and symlinks in there are for the
/// scanner and the remover to handle.
#[derive(Debug, Clone)]
pub struct PathFacts {
    /// Absolute and in its on-disk spelling. The protected check depends on both.
    pub path: PathBuf,
    pub identity: FileIdentity,
    /// Whether the path itself, or any of its parents below home, is a symlink.
    pub crosses_symlink: bool,
    pub owned_by_user: bool,
}

/// What the guard holds every path against.
#[derive(Debug, Clone)]
pub struct Policy {
    pub home: PathBuf,
    pub home_device: u64,
    /// Paths that may not be removed, nor anything inside or around them. Each is absolute and
    /// in its on-disk spelling. An entry that is not plain refuses every path.
    pub protected: Vec<PathBuf>,
    /// Folders whose content may be removed, never the folder itself. The survey reads them too.
    pub cache_roots: Vec<PathBuf>,
    /// Folders that may be removed, whole or in part.
    pub cache_folders: Vec<PathBuf>,
    /// Where the user wants build folders looked for. In this module only
    /// [`approve_build_folder`] reads them.
    pub project_roots: Vec<PathBuf>,
}

/// Why a path may not be removed. The guard checks in this order and reports the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotPlainPath,
    OutsideHome,
    Protected,
    NotACacheFolder,
    /// Not inside a folder that the user named for its projects.
    OutsideProjects,
    /// Not a build folder, although the user named a folder around it: it is or lies in a cache.
    InACache,
    Symlink,
    OtherVolume,
    NotOwned,
    /// Given after looking inside a folder, never by the guard.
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
/// One clearance is good for one removal. It can neither be used twice nor cloned:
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
/// ```compile_fail
/// use desilt_core::guard::ClearedPath;
/// fn remove(_: ClearedPath) {}
/// fn use_it(cleared: ClearedPath) {
///     remove(cleared.clone());
/// }
/// ```
///
/// Each differs by one line from this, which compiles:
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

/// A build folder that passed the guard again right before it is removed whole, with a
/// [`Proof`] that all evidence was there a moment ago.
///
/// Only [`clear_build_folder`] makes one. It cannot be written out by hand:
///
/// ```compile_fail
/// use std::path::PathBuf;
/// use desilt_core::guard::{ClearedFolder, FileIdentity, PathFacts};
/// let path = PathBuf::from("/Users/u/code/app/target");
/// let identity = FileIdentity { device: 1, inode: 2 };
/// let forged = ClearedFolder { path, identity };
/// ```
///
/// The same lines compile with a type whose fields are public:
///
/// ```
/// use std::path::PathBuf;
/// use desilt_core::guard::{ClearedFolder, FileIdentity, PathFacts};
/// let path = PathBuf::from("/Users/u/code/app/target");
/// let identity = FileIdentity { device: 1, inode: 2 };
/// let facts = PathFacts { path, identity, crosses_symlink: false, owned_by_user: true };
/// ```
///
/// One clearance is good for one removal. It can neither be used twice nor cloned:
///
/// ```compile_fail
/// use desilt_core::guard::ClearedFolder;
/// fn remove(_: ClearedFolder) {}
/// fn use_it(cleared: ClearedFolder) {
///     remove(cleared);
///     remove(cleared);
/// }
/// ```
///
/// ```compile_fail
/// use desilt_core::guard::ClearedFolder;
/// fn remove(_: ClearedFolder) {}
/// fn use_it(cleared: ClearedFolder) {
///     remove(cleared.clone());
/// }
/// ```
///
/// Each differs by one line from this, which compiles:
///
/// ```
/// use desilt_core::guard::ClearedFolder;
/// fn remove(_: ClearedFolder) {}
/// fn use_it(cleared: ClearedFolder) {
///     remove(cleared);
/// }
/// ```
#[derive(Debug)]
pub struct ClearedFolder {
    path: PathBuf,
    identity: FileIdentity,
}

impl ClearedFolder {
    /// The folder to remove.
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

/// Decides whether build folders may be looked for in the folder the facts describe.
pub fn check_project_root(facts: &PathFacts, policy: &Policy) -> Result<(), Refusal> {
    check_reach(&facts.path, policy)?;
    check_itself(facts, policy)
}

/// Decides whether the folder the facts describe may be removed as a build folder. That it is
/// one takes evidence, which this does not look for.
///
/// What [`approve`] takes for a cache is never one, whatever folder the user named. So no path
/// is approved as both, and [`clear`] refuses every one that is approved here.
pub fn approve_build_folder(facts: PathFacts, policy: &Policy) -> Result<ApprovedPath, Refusal> {
    check_reach(&facts.path, policy)?;
    if !is_in_project(&facts.path, policy) {
        return Err(Refusal::OutsideProjects);
    }
    if is_in_cache(&facts.path, policy) {
        return Err(Refusal::InACache);
    }
    check_itself(&facts, policy)?;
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

/// Checks an approved build folder again with facts read just before its removal. The proof is
/// used up, and has to be about this very folder.
pub fn clear_build_folder(
    approved: &ApprovedPath,
    fresh: PathFacts,
    proof: Proof,
    policy: &Policy,
) -> Result<ClearedFolder, Refusal> {
    let fresh = approve_build_folder(fresh, policy)?;
    let is_the_same = fresh.path == approved.path && fresh.identity == approved.identity;
    if !is_the_same || !proof.is_about(&fresh.path) {
        return Err(Refusal::ChangedSinceScan);
    }
    Ok(ClearedFolder {
        path: fresh.path,
        identity: fresh.identity,
    })
}

fn check(facts: &PathFacts, policy: &Policy) -> Result<(), Refusal> {
    check_reach(&facts.path, policy)?;
    if !is_in_cache(&facts.path, policy) {
        return Err(Refusal::NotACacheFolder);
    }
    check_itself(facts, policy)
}

/// Whether removing `path` would stay below home and away from everything protected.
fn check_reach(path: &Path, policy: &Policy) -> Result<(), Refusal> {
    if !is_plain(path) {
        return Err(Refusal::NotPlainPath);
    }
    if !is_below_home(path, &policy.home) {
        return Err(Refusal::OutsideHome);
    }
    // A protected entry that cannot be read as a place may stand for any place.
    let reaches = |folder: &PathBuf| !is_plain(folder) || overlaps(path, folder);
    if policy.protected.iter().any(reaches) {
        return Err(Refusal::Protected);
    }
    Ok(())
}

/// Whether the path leads, through no link, to something of the user on the volume of home.
fn check_itself(facts: &PathFacts, policy: &Policy) -> Result<(), Refusal> {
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

/// Whether the path is absolute, has no `..`, and is written exactly as its names joined: no
/// trailing `/`, no `.` and no `//`. A trailing `/` or `/.` makes the system follow a symlink.
fn is_plain(path: &Path) -> bool {
    // Compared as text, because `Path` equality ignores these differences.
    let joined: PathBuf = path.components().collect();
    path.is_absolute()
        && !path.components().any(|part| part == Component::ParentDir)
        && joined.as_os_str() == path.as_os_str()
}

/// A home of nothing or of `/` would take in the whole disk, so nothing is below it.
pub(crate) fn is_below_home(path: &Path, home: &Path) -> bool {
    home.components().count() > 1 && is_strictly_within(path, home)
}

/// Whether `path` lies inside a cache root, or is or lies inside a cache folder. An entry that
/// is not below home is ignored, so that a wrong one cannot open the whole home or disk.
///
/// Entries are matched exactly, unlike the home and protected folders: deny broadly, allow
/// narrowly. Paths arrive in their on-disk spelling, so any other spelling is refused.
fn is_in_cache(path: &Path, policy: &Policy) -> bool {
    let is_usable = |entry: &&PathBuf| is_below_home(entry, &policy.home);
    let mut roots = policy.cache_roots.iter().filter(is_usable);
    let mut folders = policy.cache_folders.iter().filter(is_usable);
    roots.any(|root| is_exactly_inside(path, root))
        || folders.any(|folder| path.starts_with(folder))
}

/// Whether `path` lies inside a project root. An entry is ignored and matched as in
/// [`is_in_cache`], and also ignored when it is not plain: it did not pass
/// [`check_project_root`].
fn is_in_project(path: &Path, policy: &Policy) -> bool {
    let is_usable = |entry: &&PathBuf| is_plain(entry) && is_below_home(entry, &policy.home);
    let mut roots = policy.project_roots.iter().filter(is_usable);
    roots.any(|root| is_exactly_inside(path, root))
}

/// Whether `path` lies inside `root` without being `root` itself, in this very spelling.
fn is_exactly_inside(path: &Path, root: &Path) -> bool {
    path.starts_with(root) && path != root
}

/// Whether `path` lies inside `base` without being `base` itself.
fn is_strictly_within(path: &Path, base: &Path) -> bool {
    is_within(path, base) && !is_within(base, path)
}

/// Whether removing `path` would reach into `folder`.
fn overlaps(path: &Path, folder: &Path) -> bool {
    is_within(path, folder) || is_within(folder, path)
}

/// Whether `path` is `base` or lies inside it. Names are compared one by one, ignoring ASCII
/// case only. This is narrower than APFS, which by default also folds the case of other letters
/// and ignores Unicode normalization. It is acceptable because paths and policy entries both
/// come in their on-disk spelling, so one folder reads the same in both.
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
        let below_home = |names: &[&str]| names.iter().map(|name| home.join(name)).collect();
        Policy {
            protected: below_home(&protected),
            cache_roots: below_home(&["Library/Caches", ".cache"]),
            cache_folders: below_home(&[".npm/_cacache", ".cargo/registry/src"]),
            project_roots: below_home(&["SourceCode"]),
            home_device: 1,
            home,
        }
    }

    // Kept out of `policy`, where it would turn `Library/Caches` itself into `Protected`.
    // The second entry lies deeper, so that a folder which may be removed can contain it.
    // `.cache` is left free, so that the property can still reach a cache root itself.
    fn policy_protecting_inside_a_cache_root() -> Policy {
        let mut policy = policy();
        for name in ["Library/Caches/a b", "Library/Caches/Caches/a b"] {
            policy.protected.push(policy.home.join(name));
        }
        policy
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
    fn refuses_everything_outside_known_cache_folders() {
        let paths = [
            "/Users/u/SourceCode/app",
            "/Users/u/Dropbox",
            "/Users/u/.aws",
            "/Users/u/.config/x",
            "/Users/u/Library/Safari",
            "/Users/u/.cargo/bin",
            "/Users/u/.cargo/registry",
            "/Users/u/.npm",
            "/Users/u/Library/Caches",
            "/Users/u/.cache",
        ];
        assert_refused(&paths, Refusal::NotACacheFolder);
    }

    #[test]
    fn approves_a_known_cache_folder_and_its_content() {
        for path in [
            "/Users/u/.npm/_cacache",
            "/Users/u/.cargo/registry/src/x",
            "/Users/u/.cache/x",
        ] {
            assert_eq!(refusal(facts(path)), None, "{path}");
        }
    }

    #[test]
    fn matches_cache_folders_only_in_their_exact_spelling() {
        let paths = [
            "/Users/u/library/caches/X",
            "/Users/u/.Cache/x",
            "/Users/u/.NPM/_cacache",
        ];
        assert_refused(&paths, Refusal::NotACacheFolder);
    }

    #[test]
    fn protected_wins_inside_a_cache_root() {
        let policy = policy_protecting_inside_a_cache_root();
        for path in [
            "/Users/u/Library/Caches/a b",
            "/Users/u/Library/Caches/A B/c",
        ] {
            let refused = approve(facts(path), &policy).err();
            assert_eq!(refused, Some(Refusal::Protected), "{path}");
        }
    }

    #[test]
    fn refuses_everything_when_no_cache_folder_is_known() {
        let policy = Policy {
            cache_roots: Vec::new(),
            cache_folders: Vec::new(),
            ..policy()
        };
        let refused = approve(facts(CACHE), &policy).err();
        assert_eq!(refused, Some(Refusal::NotACacheFolder));
    }

    // Such an entry would open the whole home folder, or the whole disk.
    #[test]
    fn ignores_a_cache_entry_that_is_not_below_home() {
        for entry in ["", "/", "/Users", HOME] {
            let entries = vec![PathBuf::from(entry)];
            let policy = Policy {
                cache_roots: entries.clone(),
                cache_folders: entries,
                ..policy()
            };
            let refused = approve(facts("/Users/u/SourceCode"), &policy).err();
            assert_eq!(refused, Some(Refusal::NotACacheFolder), "{entry:?}");
        }
    }

    #[test]
    fn compares_protected_names_without_case() {
        assert_refused(&["/Users/u/DOCUMENTS/a"], Refusal::Protected);
    }

    #[test]
    fn compares_the_home_folder_without_case() {
        // Still inside home, but the cache entries do not match this spelling.
        assert_refused(&["/users/U/Library/Caches/X"], Refusal::NotACacheFolder);
        assert_refused(&["/USERS/U"], Refusal::OutsideHome);
    }

    #[test]
    fn does_not_take_a_longer_name_for_a_protected_one() {
        assert_refused(&["/Users/u/Documents2"], Refusal::NotACacheFolder);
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
    fn refuses_a_path_that_reads_differently_from_its_names() {
        let paths = [
            "/Users/u/Library/Caches/X/",
            "/Users/u/Library/Caches/X/.",
            "/Users/u/Library/./Caches/X",
            "/Users/u/Library//Caches/X",
            "//Users/u/Library/Caches/X",
        ];
        assert_refused(&paths, Refusal::NotPlainPath);
    }

    fn assert_protects_everything(entry: &str) {
        let mut policy = policy();
        policy.protected = vec![PathBuf::from(entry)];
        let path = "/Users/u/Library/Caches/JetBrains/Idea/LocalHistory";
        let refused = approve(facts(path), &policy).err();
        assert_eq!(refused, Some(Refusal::Protected), "{entry:?}");
    }

    #[test]
    fn refuses_everything_when_a_protected_entry_is_relative() {
        for entry in [
            "Library/Caches/JetBrains",
            "~/Library/Caches/JetBrains",
            "./Users/u/Library/Caches/JetBrains",
        ] {
            assert_protects_everything(entry);
        }
    }

    #[test]
    fn refuses_everything_when_a_protected_entry_has_dot_dot() {
        assert_protects_everything("/Users/u/Library/Caches/x/../JetBrains");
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

    /// What `check` says of a path with every fault, at each of `places` and then as the other
    /// faults are mended one by one.
    fn refusals_as_mended(
        check: impl Fn(PathFacts) -> Option<Refusal>,
        places: &[&str],
    ) -> Vec<Option<Refusal>> {
        let mut bad = facts("");
        bad.crosses_symlink = true;
        bad.identity.device = 2;
        bad.owned_by_user = false;
        let mut said = Vec::new();
        for place in places {
            bad.path = PathBuf::from(place);
            said.push(check(bad.clone()));
        }
        bad.crosses_symlink = false;
        said.push(check(bad.clone()));
        bad.identity.device = 1;
        said.push(check(bad.clone()));
        bad.owned_by_user = true;
        said.push(check(bad));
        said
    }

    // Each step mends the first fault, so the next one in line must be reported.
    #[test]
    fn reports_the_first_refusal_in_the_order_of_the_enum() {
        let elsewhere = "/Users/u/elsewhere/target";
        let places = |inside| ["/etc/..", "/etc", "/Users/u/Documents", elsewhere, inside];
        let said = |unknown| {
            [
                Some(Refusal::NotPlainPath),
                Some(Refusal::OutsideHome),
                Some(Refusal::Protected),
                Some(unknown),
                Some(Refusal::Symlink),
                Some(Refusal::OtherVolume),
                Some(Refusal::NotOwned),
                None,
            ]
        };

        let of_a_cache = refusals_as_mended(refusal, &places(CACHE));
        let of_a_build_folder = refusals_as_mended(build_refusal, &places(BUILD));
        let of_its_clearance = refusals_as_mended(clearing_a_build_folder, &places(BUILD));

        assert_eq!(of_a_cache, said(Refusal::NotACacheFolder));
        assert_eq!(of_a_build_folder, said(Refusal::OutsideProjects));
        assert_eq!(of_its_clearance, said(Refusal::OutsideProjects));
    }

    const BUILD: &str = "/Users/u/SourceCode/app/target";

    fn build_refusal(facts: PathFacts) -> Option<Refusal> {
        approve_build_folder(facts, &policy()).err()
    }

    #[test]
    fn approves_a_build_folder_inside_a_project_root() -> Result<(), Refusal> {
        let approved = approve_build_folder(facts(BUILD), &policy())?;

        assert_eq!(approved.as_path(), Path::new(BUILD));
        assert_eq!(approved.identity, facts(BUILD).identity);
        Ok(())
    }

    #[test]
    fn refuses_a_build_folder_outside_every_project_root() {
        for path in [
            "/Users/u/SourceCode",
            "/Users/u/SourceCode2/app/target",
            "/Users/u/sourcecode/app/target",
            "/Users/u/work/target",
            CACHE,
            "/Users/u/.npm/_cacache",
        ] {
            let refused = build_refusal(facts(path));
            assert_eq!(refused, Some(Refusal::OutsideProjects), "{path}");
        }
    }

    fn with_project_roots(roots: &[&str]) -> Policy {
        Policy {
            project_roots: roots.iter().map(PathBuf::from).collect(),
            ..policy()
        }
    }

    // Named are folders around the caches, a cache itself and a folder in one.
    #[test]
    fn refuses_a_build_folder_in_a_cache_whatever_folder_is_named() {
        let caches = "/Users/u/Library/Caches";
        let roots = ["/Users/u/.npm", "/Users/u/.cargo", caches, CACHE];
        let policy = with_project_roots(&roots);
        let refused = |path: &str| approve_build_folder(facts(path), &policy).err();
        for path in [
            CACHE,
            "/Users/u/Library/Caches/X/app/target",
            "/Users/u/.npm/_cacache",
            "/Users/u/.npm/_cacache/app/node_modules",
            "/Users/u/.cargo/registry/src/x/target",
        ] {
            assert_eq!(refused(path), Some(Refusal::InACache), "{path}");
        }
        for path in ["/Users/u/.npm/app/node_modules", "/Users/u/.cargo/registry"] {
            assert_eq!(refused(path), None, "{path}");
        }
    }

    #[test]
    fn refuses_every_build_folder_when_no_project_root_is_named() {
        for path in [BUILD, CACHE] {
            let refused = approve_build_folder(facts(path), &with_project_roots(&[])).err();
            assert_eq!(refused, Some(Refusal::OutsideProjects), "{path}");
        }
    }

    // The first ones would open the whole home folder, or the whole disk.
    #[test]
    fn ignores_a_project_root_that_is_not_plain_or_not_below_home() {
        for root in [
            "",
            "/",
            "/Users",
            HOME,
            "SourceCode",
            "/Users/u/SourceCode/",
            "/Users/u/SourceCode/.",
            "/Users/u//SourceCode",
            "/Users/u/SourceCode/x/..",
        ] {
            let policy = with_project_roots(&[root]);
            let refused = approve_build_folder(facts(BUILD), &policy).err();
            assert_eq!(refused, Some(Refusal::OutsideProjects), "{root:?}");
        }
    }

    #[test]
    fn neither_approve_nor_clear_looks_at_the_project_roots() -> Result<(), Refusal> {
        let build = approve_build_folder(facts(BUILD), &policy())?;
        let refused = Some(Refusal::NotACacheFolder);
        assert_eq!(refusal(facts(BUILD)), refused);
        assert_eq!(clear(&build, facts(BUILD), &policy()).err(), refused);

        // Named around a cache: what lies beside it cannot be cleared, and what lies in it is
        // no build folder.
        let around = with_project_roots(&["/Users/u/.npm"]);
        let beside = facts("/Users/u/.npm/app/node_modules");
        let build = approve_build_folder(beside.clone(), &around)?;
        assert_eq!(clear(&build, beside, &around).err(), refused);
        let inside = facts("/Users/u/.npm/_cacache/node_modules");
        let refused = approve_build_folder(inside.clone(), &around).err();
        assert_eq!(refused, Some(Refusal::InACache));
        assert_eq!(approve(inside, &around).err(), None);

        // An odd one takes nothing away from a cache either.
        for roots in [&[][..], &["", "/", "SourceCode", CACHE]] {
            let policy = with_project_roots(roots);
            let cache = approve(facts(CACHE), &policy)?;
            assert_eq!(clear(&cache, facts(CACHE), &policy).err(), None);
        }
        Ok(())
    }

    fn approved_build_folder() -> ApprovedPath {
        approve_build_folder(facts(BUILD), &policy()).unwrap()
    }

    /// What clearing [`BUILD`] says to these facts, with a proof about it.
    fn clearing_a_build_folder(fresh: PathFacts) -> Option<Refusal> {
        let proof = Proof::about(BUILD);
        clear_build_folder(&approved_build_folder(), fresh, proof, &policy()).err()
    }

    #[test]
    fn clears_an_unchanged_build_folder_with_a_proof() -> Result<(), Refusal> {
        let (approved, proof) = (approved_build_folder(), Proof::about(BUILD));

        let cleared = clear_build_folder(&approved, facts(BUILD), proof, &policy())?;

        assert_eq!(cleared.as_path(), Path::new(BUILD));
        assert_eq!(cleared.identity(), facts(BUILD).identity);
        Ok(())
    }

    #[test]
    fn clears_no_build_folder_with_a_proof_about_another() {
        for other in [
            "/Users/u/SourceCode/other/target",
            "/Users/u/SourceCode/app",
            "/Users/u/SourceCode/app/target/debug",
            "/Users/u/SourceCode/app/Target",
            "",
        ] {
            let (approved, proof) = (approved_build_folder(), Proof::about(other));
            let refused = clear_build_folder(&approved, facts(BUILD), proof, &policy()).err();
            assert_eq!(refused, Some(Refusal::ChangedSinceScan), "{other:?}");
        }
    }

    #[test]
    fn clears_no_build_folder_that_was_replaced() {
        let mut inode = facts(BUILD);
        inode.identity.inode = 11;
        assert_eq!(
            clearing_a_build_folder(inode),
            Some(Refusal::ChangedSinceScan)
        );

        // The proof is about the path that is there now, so only the approval speaks against it.
        let other = "/Users/u/SourceCode/other/target";
        let (approved, proof) = (approved_build_folder(), Proof::about(other));
        let refused = clear_build_folder(&approved, facts(other), proof, &policy()).err();
        assert_eq!(refused, Some(Refusal::ChangedSinceScan));
    }

    #[test]
    fn clearing_a_build_folder_checks_the_policy_again() {
        let mut protecting = policy();
        protecting.protected.push(PathBuf::from(BUILD));
        let mut caching = policy();
        let around = PathBuf::from("/Users/u/SourceCode/app");
        caching.cache_folders.push(around);
        let cases = [
            (protecting, Refusal::Protected),
            (caching, Refusal::InACache),
            (with_project_roots(&[]), Refusal::OutsideProjects),
        ];
        for (policy, expected) in cases {
            let (approved, proof) = (approved_build_folder(), Proof::about(BUILD));
            let refused = clear_build_folder(&approved, facts(BUILD), proof, &policy).err();
            assert_eq!(refused, Some(expected));
        }
    }

    #[test]
    fn clears_no_cache_as_a_build_folder() -> Result<(), Refusal> {
        let cache = "/Users/u/.npm/_cacache";
        let policy = with_project_roots(&["/Users/u/.npm"]);
        let approved = approve(facts(cache), &policy)?;

        let cleared = clear_build_folder(&approved, facts(cache), Proof::about(cache), &policy);

        assert_eq!(cleared.err(), Some(Refusal::InACache));
        Ok(())
    }

    fn root_refusal(facts: PathFacts) -> Option<Refusal> {
        // A root is checked before the policy knows it.
        check_project_root(&facts, &with_project_roots(&[])).err()
    }

    #[test]
    fn takes_a_project_root_anywhere_below_home() {
        for path in ["/Users/u/SourceCode", "/Users/u/a/b", CACHE] {
            assert_eq!(root_refusal(facts(path)), None, "{path}");
        }
    }

    #[test]
    fn refuses_a_project_root_that_reaches_too_far() {
        let refused = [
            (HOME, Refusal::OutsideHome),
            ("/", Refusal::OutsideHome),
            ("/Users", Refusal::OutsideHome),
            ("/Users/u2/SourceCode", Refusal::OutsideHome),
            ("/Users/u/Documents", Refusal::Protected),
            ("/Users/u/documents/code", Refusal::Protected),
            ("/Users/u/Library", Refusal::Protected),
        ];
        for (path, expected) in refused {
            assert_eq!(root_refusal(facts(path)), Some(expected), "{path}");
        }
    }

    #[test]
    fn holds_a_project_root_against_every_check_but_that_of_the_place() {
        let places = ["code/..", "/etc", "/Users/u/Documents", "/Users/u/code"];
        let expected = [
            Some(Refusal::NotPlainPath),
            Some(Refusal::OutsideHome),
            Some(Refusal::Protected),
            Some(Refusal::Symlink),
            Some(Refusal::OtherVolume),
            Some(Refusal::NotOwned),
            None,
        ];
        assert_eq!(refusals_as_mended(root_refusal, &places), expected);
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

    /// `text` as a folder, in lower case, so that a mistake in the guard's own comparison of
    /// components cannot hide itself here.
    fn folder(text: &str) -> String {
        let lower = text.to_ascii_lowercase();
        let names = lower.split('/').filter(|name| !matches!(*name, "" | "."));
        names.map(|name| format!("/{name}")).collect::<String>() + "/"
    }

    fn entry(other: &Path) -> String {
        folder(&other.to_string_lossy())
    }

    fn is_inside_one_of(path: &str, roots: &[PathBuf]) -> bool {
        let is_inside = |root: &PathBuf| path != entry(root) && path.starts_with(&entry(root));
        roots.iter().any(is_inside)
    }

    /// Whether removing `path`, a [`folder`], stays below home and away from what is protected.
    fn harms_nothing(path: &str, policy: &Policy) -> bool {
        let home = folder(HOME);
        let touches = |other: &PathBuf| {
            let other = entry(other);
            path.starts_with(&other) || other.starts_with(path)
        };
        path.starts_with(&home)
            && path != home
            && !path.contains("/../")
            && !policy.protected.iter().any(touches)
    }

    fn is_safe_to_approve(path: &str, policy: &Policy) -> bool {
        let path = folder(path);
        let is_in = |allowed: &PathBuf| path.starts_with(&entry(allowed));
        let in_cache =
            is_inside_one_of(&path, &policy.cache_roots) || policy.cache_folders.iter().any(is_in);
        in_cache && harms_nothing(&path, policy)
    }

    fn is_safe_to_approve_as_a_build_folder(path: &str, policy: &Policy) -> bool {
        let path = folder(path);
        is_inside_one_of(&path, &policy.project_roots) && harms_nothing(&path, policy)
    }

    // Many paths start in a cache root, or the allow list would refuse nearly all of them
    // and hide a fault in the other checks. No further part gives the start itself.
    fn path_below_home() -> impl Strategy<Value = String> {
        let starts = vec!["", "Library/Caches", "Library/Caches/Caches", ".cache"];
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
        let parts = prop::collection::vec(prop::sample::select(names), 0..=6);
        (prop::sample::select(starts), parts).prop_map(|(start, mut parts)| {
            // Joined so that no empty name appears, which would be refused for its spelling.
            parts.splice(
                0..0,
                [HOME, start].into_iter().filter(|part| !part.is_empty()),
            );
            parts.join("/")
        })
    }

    proptest! {
        #[test]
        fn never_approves_anything_touching_a_protected_folder(path in path_below_home()) {
            let policy = policy_protecting_inside_a_cache_root();
            if approve(facts(&path), &policy).is_ok() {
                prop_assert!(is_safe_to_approve(&path, &policy), "{path}");
            }
        }

        // `Library` is around protected folders, and around the cache roots.
        #[test]
        fn never_approves_a_build_folder_touching_a_protected_one(path in path_below_home()) {
            let mut policy = policy_protecting_inside_a_cache_root();
            let without = approve(facts(&path), &policy).err();
            policy.project_roots = ["Library", "a b"].map(|name| policy.home.join(name)).into();
            let as_a_cache = approve(facts(&path), &policy).err();
            if approve_build_folder(facts(&path), &policy).is_ok() {
                prop_assert!(is_safe_to_approve_as_a_build_folder(&path, &policy), "{path}");
                prop_assert!(as_a_cache.is_some(), "{path} is both");
            }
            prop_assert_eq!(as_a_cache, without, "{}", path);
        }
    }
}
