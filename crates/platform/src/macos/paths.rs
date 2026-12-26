//! Reads the facts about a path, and builds the policy the guard holds them against.

use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use desilt_core::guard::{ClearedFolder, ClearedPath, FileIdentity, PathFacts, Policy};
use desilt_core::ports::{PathInspector, PortError};

use super::port_error;

// The lists are part of the program, so that a rule file cannot widen what may be removed.
// Each entry is relative to home.

/// User data. The last three lie inside cache folders: JetBrains keeps `LocalHistory` in its
/// cache, and `huggingface/token` and `huggingface/stored_tokens` hold logins.
const PROTECTED: &[&str] = &[
    "Documents",
    "Desktop",
    "Downloads",
    "Pictures",
    "Movies",
    "Music",
    ".ssh",
    ".gnupg",
    ".Trash",
    "Library/Application Support",
    "Library/CloudStorage",
    "Library/Mobile Documents",
    "Library/Keychains",
    "Library/Mail",
    "Library/Messages",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Preferences",
    "Library/Caches/JetBrains",
    ".cache/huggingface/token",
    ".cache/huggingface/stored_tokens",
];
// The writable side of `/`. Its folders are also reached from `/` by firmlinks, and `realpath`
// keeps whichever spelling it was given, so no text tells whether a path lies inside home.
// Test: protects_documents_linked_through_the_data_volume.
const DATA_VOLUME: &str = "/System/Volumes/Data";
const CACHE_ROOTS: &[&str] = &["Library/Caches", ".cache"];
const CACHE_FOLDERS: &[&str] = &[
    ".npm/_cacache",
    "Library/pnpm/store",
    ".cargo/registry/cache",
    ".cargo/registry/src",
    ".cargo/git/db",
    ".cargo/git/checkouts",
    ".gradle/caches",
    ".gradle/wrapper/dists",
    "Library/Developer/Xcode/DerivedData",
    "go/pkg/mod",
];

/// Reads paths as they relate to one home folder.
pub struct MacPaths {
    pub home: PathBuf,
}

impl PathInspector for MacPaths {
    fn facts(&self, path: &Path) -> Result<PathFacts, PortError> {
        // `canonicalize` would silently read it from the current folder.
        if !path.is_absolute() {
            let text = format!("`{}` is not an absolute path", path.display());
            return Err(PortError::Other(text));
        }
        let (path, crosses_symlink) = resolve(path, &self.home)?;
        let metadata = fs::symlink_metadata(&path).map_err(port_error)?;
        Ok(PathFacts {
            identity: identity(&metadata),
            owned_by_user: metadata.uid() == effective_user(),
            path,
            crosses_symlink,
        })
    }

    /// Symlinks are not listed, whatever they lead to. A `dir` that is one has no subfolders.
    fn children(&self, dir: &Path) -> Result<Vec<PathBuf>, PortError> {
        // With a trailing `/` or `/.` the system would follow a link.
        let dir: PathBuf = dir.components().collect();
        // It could lead anywhere, even to another volume.
        if fs::symlink_metadata(&dir).map_err(port_error)?.is_symlink() {
            return Ok(Vec::new());
        }
        let mut folders = Vec::new();
        for entry in fs::read_dir(dir).map_err(port_error)? {
            let entry = entry.map_err(port_error)?;
            if entry.file_type().map_err(port_error)?.is_dir() {
                folders.push(entry.path());
            }
        }
        Ok(folders)
    }
}

/// A clearance of the guard, of whichever kind. Its path and its identity are asked for
/// together, so that no caller can hold one against that of another folder.
pub(crate) trait Cleared {
    /// The path that was cleared, and what it led to then.
    fn place(&self) -> (&Path, FileIdentity);
}

impl Cleared for ClearedPath {
    fn place(&self) -> (&Path, FileIdentity) {
        (self.as_path(), self.identity())
    }
}

impl Cleared for ClearedFolder {
    fn place(&self) -> (&Path, FileIdentity) {
        (self.as_path(), self.identity())
    }
}

/// Whether the path of `target` still leads to the folder that was cleared, itself and no
/// link. Asked right before anything is done to it by its path.
pub(crate) fn leads_to_cleared(target: &impl Cleared) -> io::Result<bool> {
    let (path, cleared) = target.place();
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(identity(&metadata) == cleared),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The policy for a home folder.
///
/// A protected entry that is, or lies behind, a symlink also protects what it resolves to, and
/// all of home if that holds home. A link that lies deeper inside a protected folder is not
/// followed.
pub fn policy_for(home: &Path) -> Result<Policy, PortError> {
    let unusable = || PortError::Other(format!("`{}` cannot be a home folder", home.display()));
    if !home.is_absolute() {
        return Err(unusable());
    }
    let home = fs::canonicalize(home).map_err(port_error)?;
    let metadata = fs::metadata(&home).map_err(port_error)?;
    let data_volume = fs::metadata(DATA_VOLUME).map_err(port_error)?;
    // With the root of a system volume as home, the caches of the system would count as the
    // user's.
    let is_volume_root = home.parent().is_none() || identity(&metadata) == identity(&data_volume);
    if !metadata.is_dir() || is_volume_root {
        return Err(unusable());
    }
    let below_home =
        |names: &[&str]| -> Vec<PathBuf> { names.iter().map(|name| home.join(name)).collect() };
    let mut protected = below_home(PROTECTED);
    protected.extend(linked_targets(&protected, &home)?);
    Ok(Policy {
        protected,
        cache_roots: below_home(CACHE_ROOTS),
        cache_folders: below_home(CACHE_FOLDERS),
        project_roots: Vec::new(),
        home_device: metadata.dev(),
        home,
    })
}

/// What to protect for each of `entries` that is, or lies behind, a symlink.
fn linked_targets(entries: &[PathBuf], home: &Path) -> Result<Vec<PathBuf>, PortError> {
    let mut targets = Vec::new();
    for entry in entries {
        match fs::canonicalize(entry).map_err(port_error) {
            Ok(target) => targets.extend(place_to_protect(&target, home)?),
            // Nothing is there, so there is nothing to protect.
            Err(PortError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    targets.retain(|target| !entries.contains(target));
    Ok(targets)
}

/// The place below home, or home itself, that protects what `target` holds, spelled from
/// `home`. A target elsewhere needs none, because the guard refuses everything outside home.
fn place_to_protect(target: &Path, home: &Path) -> Result<Option<PathBuf>, PortError> {
    if contains_home(target, home)? {
        return Ok(Some(home.to_path_buf()));
    }
    let ancestor = home_ancestor(target, home)?;
    Ok(ancestor.map(|ancestor| home.join(names_below(target, ancestor))))
}

/// Whether `folder` is home or holds it.
fn contains_home(folder: &Path, home: &Path) -> Result<bool, PortError> {
    let read = |path: &Path| fs::metadata(path).map(|metadata| identity(&metadata));
    let folder = read(folder).map_err(port_error)?;
    // The data volume holds home too, but `/` does not lead through it by name.
    for holder in home.ancestors().chain([Path::new(DATA_VOLUME)]) {
        if read(holder).map_err(port_error)? == folder {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The names of `path` that come after those of `ancestor`.
fn names_below(path: &Path, ancestor: &Path) -> PathBuf {
    let taken = ancestor.components().count();
    path.components().skip(taken).collect()
}

/// The path to report for `path`, and whether a symlink was crossed to reach it: one below home,
/// or one somewhere else that leads into home.
fn resolve(path: &Path, home: &Path) -> Result<(PathBuf, bool), PortError> {
    let canonical = |path: &Path| fs::canonicalize(path).map_err(port_error);
    let Some(ancestor) = home_ancestor(path, home)? else {
        let real = canonical(path)?;
        let led_into_home = home_ancestor(&real, home)?.is_some();
        return Ok((real, led_into_home));
    };
    let below = names_below(path, ancestor);
    if !has_symlink(ancestor, &below)? {
        return Ok((canonical(path)?, false));
    }
    // Not the target of the link, which may lie outside home and hide that there is a link.
    Ok((canonical(home)?.join(below), true))
}

/// The first ancestor of `path`, counted from the root, that is the home folder. It is found by
/// identity, because home can be spelled in another case, Unicode form or through a symlink.
fn home_ancestor<'a>(path: &'a Path, home: &Path) -> Result<Option<&'a Path>, PortError> {
    let home = identity(&fs::metadata(home).map_err(port_error)?);
    let ancestors: Vec<&Path> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        if identity(&fs::metadata(ancestor).map_err(port_error)?) == home {
            return Ok(Some(ancestor));
        }
    }
    Ok(None)
}

/// Whether any name of `below`, followed from `start`, is a symlink.
fn has_symlink(start: &Path, below: &Path) -> Result<bool, PortError> {
    let mut reached = start.to_path_buf();
    for name in below.components() {
        reached.push(name);
        if fs::symlink_metadata(&reached)
            .map_err(port_error)?
            .is_symlink()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn identity(metadata: &Metadata) -> FileIdentity {
    FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    }
}

/// The user whose rights this process has.
pub(crate) fn effective_user() -> u32 {
    // SAFETY: `geteuid` takes nothing, touches no memory and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use desilt_core::guard::{Refusal, approve};
    use tempfile::TempDir;

    use super::*;

    const COMPOSED: &str = "H\u{1b0}\u{1a1}ng B\u{f9}i";
    const DECOMPOSED: &str = "Hu\u{31b}o\u{31b}ng Bu\u{300}i";
    const CACHE: &str = "Library/Caches/X";
    // Written out again, so that a misspelled entry in the program cannot pass.
    const EXPECTED_PROTECTED: [&str; 21] = [
        "Documents",
        "Desktop",
        "Downloads",
        "Pictures",
        "Movies",
        "Music",
        ".ssh",
        ".gnupg",
        ".Trash",
        "Library/Application Support",
        "Library/CloudStorage",
        "Library/Mobile Documents",
        "Library/Keychains",
        "Library/Mail",
        "Library/Messages",
        "Library/Containers",
        "Library/Group Containers",
        "Library/Preferences",
        "Library/Caches/JetBrains",
        ".cache/huggingface/token",
        ".cache/huggingface/stored_tokens",
    ];
    const EXPECTED_FOLDERS: [&str; 10] = [
        ".npm/_cacache",
        "Library/pnpm/store",
        ".cargo/registry/cache",
        ".cargo/registry/src",
        ".cargo/git/db",
        ".cargo/git/checkouts",
        ".gradle/caches",
        ".gradle/wrapper/dists",
        "Library/Developer/Xcode/DerivedData",
        "go/pkg/mod",
    ];

    /// The same folder, spelled through the data volume, as `realpath` then keeps it.
    fn through_data_volume(path: &Path) -> PathBuf {
        let real = fs::canonicalize(path).unwrap();
        let below_root = real.strip_prefix("/").unwrap();
        let spelled = Path::new("/System/Volumes/Data").join(below_root);
        let folder = |path: &Path| identity(&fs::metadata(path).unwrap());
        assert_eq!(folder(&spelled), folder(&real), "{spelled:?}");
        spelled
    }

    /// A fake home inside a temporary folder of its own.
    struct Fixture {
        temp: TempDir,
        home: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            Self::named("home")
        }

        fn named(name: &str) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path().join(name);
            fs::create_dir(&home).unwrap();
            Self { temp, home }
        }

        /// A folder below home. An absolute `path` must lie in the temporary folder.
        fn folder(&self, path: impl AsRef<Path>) -> PathBuf {
            let folder = self.home.join(path);
            assert!(folder.starts_with(self.temp.path()));
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        /// A link below home, which may only point inside the temporary folder.
        fn link(&self, target: &Path, path: impl AsRef<Path>) -> PathBuf {
            let link = self.home.join(path);
            let other_spelling = through_data_volume(self.temp.path());
            assert!(target.starts_with(self.temp.path()) || target.starts_with(other_spelling));
            assert!(link.starts_with(self.temp.path()));
            symlink(target, &link).unwrap();
            link
        }

        fn real_home(&self) -> PathBuf {
            fs::canonicalize(&self.home).unwrap()
        }

        fn facts(&self, path: impl AsRef<Path>) -> Result<PathFacts, PortError> {
            let paths = MacPaths {
                home: self.home.clone(),
            };
            paths.facts(&self.home.join(path))
        }

        fn refusal(&self, path: impl AsRef<Path>) -> Option<Refusal> {
            let facts = self.facts(path).unwrap();
            approve(facts, &policy_for(&self.home).unwrap()).err()
        }
    }

    #[test]
    fn accepts_a_home_with_accents_and_spaces() {
        let fake = Fixture::named(COMPOSED);
        fake.folder(CACHE);
        assert_eq!(fake.refusal(CACHE), None);
    }

    #[test]
    fn accepts_a_home_typed_in_another_unicode_form() {
        let fake = Fixture::named(COMPOSED);
        fake.folder(CACHE);
        let typed = fake.temp.path().join(DECOMPOSED);
        let paths = MacPaths {
            home: typed.clone(),
        };
        let policy = policy_for(&typed).unwrap();
        assert_eq!(policy.home, fake.real_home());
        for cache in [typed.join(CACHE), fake.home.join(CACHE)] {
            let facts = paths.facts(&cache).unwrap();
            assert_eq!(facts.path, fake.real_home().join(CACHE), "{cache:?}");
            assert!(approve(facts, &policy).is_ok(), "{cache:?}");
        }
    }

    #[test]
    fn accepts_a_home_reached_through_a_symlink() {
        let fake = Fixture::new();
        fake.folder(CACHE);
        let through = fake.link(&fake.home, fake.temp.path().join("alias"));
        let paths = MacPaths {
            home: through.clone(),
        };
        let policy = policy_for(&through).unwrap();
        assert_eq!(policy.home, fake.real_home());
        for cache in [through.join(CACHE), fake.home.join(CACHE)] {
            let facts = paths.facts(&cache).unwrap();
            assert_eq!(facts.path, fake.real_home().join(CACHE), "{cache:?}");
            assert!(!facts.crosses_symlink, "{cache:?}");
            assert!(approve(facts, &policy).is_ok(), "{cache:?}");
        }
    }

    #[test]
    fn reports_the_on_disk_spelling() {
        let fake = Fixture::new();
        fake.folder("Library/Caches/x");
        let facts = fake.facts("library/caches/X").unwrap();
        assert_eq!(facts.path, fake.real_home().join("Library/Caches/x"));
    }

    #[test]
    fn flags_a_cache_moved_away_with_a_symlink() {
        let fake = Fixture::new();
        fake.folder("Library/Caches");
        let moved = fake.folder("elsewhere");
        fake.link(&moved, CACHE);
        let facts = fake.facts(CACHE).unwrap();
        assert!(facts.crosses_symlink);
        assert_eq!(facts.path, fake.real_home().join(CACHE));
        assert_eq!(fake.refusal(CACHE), Some(Refusal::Symlink));
    }

    // With a trailing `/` the system would follow the link.
    #[test]
    fn flags_a_symlink_written_with_a_trailing_slash() {
        let fake = Fixture::new();
        fake.folder("Library/Caches");
        fake.link(&fake.folder("elsewhere"), CACHE);
        for spelling in ["Library/Caches/X/", "Library/Caches/X/."] {
            assert_eq!(fake.refusal(spelling), Some(Refusal::Symlink), "{spelling}");
        }
    }

    #[test]
    fn flags_a_symlinked_parent() {
        let fake = Fixture::new();
        fake.folder("Library");
        fake.folder("elsewhere/X");
        fake.link(&fake.home.join("elsewhere"), "Library/Caches");
        assert!(fake.facts(CACHE).unwrap().crosses_symlink);
        assert_eq!(fake.refusal(CACHE), Some(Refusal::Symlink));
    }

    #[test]
    fn flags_a_dangling_symlink_as_a_symlink() {
        let fake = Fixture::new();
        fake.folder("Library/Caches");
        fake.link(&fake.home.join("gone"), CACHE);
        assert_eq!(fake.refusal(CACHE), Some(Refusal::Symlink));
    }

    #[test]
    fn calls_a_link_that_leads_outside_home_a_symlink() {
        let fake = Fixture::new();
        fake.folder("Library/Caches");
        let outside = fake.folder(fake.temp.path().join("outside"));
        fake.link(&outside, CACHE);
        assert_eq!(fake.refusal(CACHE), Some(Refusal::Symlink));
    }

    #[test]
    fn flags_a_link_below_home_that_leads_back_to_home() {
        let fake = Fixture::new();
        fake.folder(CACHE);
        fake.link(&fake.home, "Library/Caches/back");
        let around = "Library/Caches/back/Library/Caches/X";
        assert!(fake.facts(around).unwrap().crosses_symlink);
        assert_eq!(fake.refusal(around), Some(Refusal::Symlink));
    }

    #[test]
    fn flags_a_link_from_outside_into_home() {
        let fake = Fixture::new();
        let cache = fake.folder(CACHE);
        let to_cache = fake.link(&cache, fake.temp.path().join("to-cache"));
        let caches = fake.home.join("Library/Caches");
        let to_caches = fake.link(&caches, fake.temp.path().join("to-caches"));
        for path in [to_cache, to_caches.join("X")] {
            let facts = fake.facts(&path).unwrap();
            assert!(facts.crosses_symlink, "{path:?}");
            assert_eq!(facts.path, fake.real_home().join(CACHE), "{path:?}");
            assert_eq!(fake.refusal(&path), Some(Refusal::Symlink), "{path:?}");
        }
    }

    #[test]
    fn reports_a_path_outside_home_as_it_is() {
        let fake = Fixture::new();
        let outside = fake.folder(fake.temp.path().join("outside"));
        let facts = fake.facts(&outside).unwrap();
        assert_eq!(facts.path, fs::canonicalize(&outside).unwrap());
        assert!(!facts.crosses_symlink);
        assert_eq!(fake.refusal(&outside), Some(Refusal::OutsideHome));
    }

    #[test]
    fn ignores_symlinks_above_home() {
        let fake = Fixture::new();
        fake.folder(CACHE);
        let parent = fake.temp.path().to_path_buf();
        let above = fake.link(&parent, parent.join("above"));
        let home = above.join("home");
        let paths = MacPaths { home: home.clone() };
        let facts = paths.facts(&home.join(CACHE)).unwrap();
        assert!(!facts.crosses_symlink);
        assert_eq!(facts.path, fake.real_home().join(CACHE));
    }

    #[test]
    fn reads_the_identity_of_a_link_and_not_of_its_target() {
        let fake = Fixture::new();
        let target = fake.folder("elsewhere");
        fake.link(&target, "link");
        let link = fake.facts("link").unwrap();
        assert_ne!(link.identity, fake.facts("elsewhere").unwrap().identity);
    }

    #[test]
    fn tells_whether_the_user_owns_the_path() {
        let fake = Fixture::new();
        assert!(fake.facts(&fake.home).unwrap().owned_by_user);
        // Part of the system, so it belongs to root.
        assert!(!fake.facts("/usr").unwrap().owned_by_user);
    }

    #[test]
    fn protects_user_data_kept_inside_caches() {
        let fake = Fixture::new();
        fake.folder("Library/Caches/JetBrains/IdeaIC/LocalHistory");
        fake.folder(".cache/huggingface/hub");
        fs::write(fake.home.join(".cache/huggingface/token"), "secret").unwrap();
        fs::write(fake.home.join(".cache/huggingface/stored_tokens"), "secret").unwrap();
        for path in [
            "Library/Caches/JetBrains/IdeaIC/LocalHistory",
            "Library/Caches/JetBrains",
            ".cache/huggingface",
            ".cache/huggingface/stored_tokens",
        ] {
            assert_eq!(fake.refusal(path), Some(Refusal::Protected), "{path}");
        }
        assert_ne!(
            fake.refusal(".cache/huggingface/hub"),
            Some(Refusal::Protected)
        );
    }

    #[test]
    fn policy_paths_are_absolute() {
        let fake = Fixture::new();
        let policy = policy_for(&fake.home).unwrap();
        let home = fake.real_home();
        assert_eq!(policy.home, home);
        let lists = [
            &policy.protected,
            &policy.cache_roots,
            &policy.cache_folders,
        ];
        for entry in lists.into_iter().flatten() {
            assert!(entry.is_absolute() && entry.starts_with(&home), "{entry:?}");
        }
        let below_home =
            |names: &[&str]| -> Vec<PathBuf> { names.iter().map(|name| home.join(name)).collect() };
        assert_eq!(policy.protected, below_home(&EXPECTED_PROTECTED));
        assert_eq!(
            policy.cache_roots,
            below_home(&["Library/Caches", ".cache"])
        );
        assert_eq!(policy.cache_folders, below_home(&EXPECTED_FOLDERS));
    }

    #[test]
    fn rejects_a_home_that_is_not_a_folder_below_the_root() {
        let fake = Fixture::new();
        let file = fake.home.join("file");
        fs::write(&file, "").unwrap();
        for home in ["", ".", "home", "/", "/.."].map(Path::new) {
            let error = policy_for(home).err();
            assert!(matches!(error, Some(PortError::Other(_))), "{home:?}");
        }
        assert!(matches!(policy_for(&file), Err(PortError::Other(_))));
        let missing = fake.home.join("missing");
        assert_eq!(policy_for(&missing).err(), Some(PortError::NotFound));
    }

    #[test]
    fn protects_the_folder_behind_a_linked_entry() {
        let fake = Fixture::new();
        let jetbrains = fake.folder(".cache/jb");
        let documents = fake.folder("Library/Caches/papers");
        fake.folder(".cache/jb/IdeaIC");
        fake.folder("Library/Caches/papers/thesis");
        fake.link(&jetbrains, "Library/Caches/JetBrains");
        fake.link(&documents, "Documents");
        for path in [
            ".cache/jb",
            ".cache/jb/IdeaIC",
            ".cache",
            "Library/Caches/papers",
            "Library/Caches/papers/thesis",
            "Library/Caches",
        ] {
            assert_eq!(fake.refusal(path), Some(Refusal::Protected), "{path}");
        }
    }

    #[test]
    fn protects_an_entry_whose_parent_is_a_link() {
        let fake = Fixture::new();
        fake.folder("Library");
        let moved = fake.folder(".cache/moved");
        fake.folder(".cache/moved/JetBrains/IdeaIC");
        fake.folder(".cache/moved/X");
        fake.link(&moved, "Library/Caches");
        for path in [".cache/moved/JetBrains", ".cache/moved/JetBrains/IdeaIC"] {
            assert_eq!(fake.refusal(path), Some(Refusal::Protected), "{path}");
        }
        assert_eq!(fake.refusal(".cache/moved/X"), None);
    }

    #[test]
    fn adds_nothing_for_a_dangling_entry() {
        let fake = Fixture::new();
        fake.folder(CACHE);
        fake.link(&fake.home.join("gone"), "Documents");
        let policy = policy_for(&fake.home).unwrap();
        assert_eq!(policy.protected.len(), PROTECTED.len());
        assert_eq!(fake.refusal(CACHE), None);
    }

    #[test]
    fn adds_nothing_for_an_entry_that_leads_outside_home() {
        let fake = Fixture::new();
        fake.folder(CACHE);
        let outside = fake.folder(fake.temp.path().join("outside"));
        fake.link(&outside, "Documents");
        let policy = policy_for(&fake.home).unwrap();
        assert_eq!(policy.protected.len(), PROTECTED.len());
        assert_eq!(fake.refusal(CACHE), None);
        assert_eq!(fake.refusal(&outside), Some(Refusal::OutsideHome));
    }

    #[test]
    fn fails_when_a_protected_entry_cannot_be_resolved() {
        let fake = Fixture::new();
        let library = fake.folder("Library");
        fs::set_permissions(&library, Permissions::from_mode(0o000)).unwrap();
        let error = policy_for(&fake.home).err();
        // Given back first, so that the temporary folder can be removed.
        fs::set_permissions(&library, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(error, Some(PortError::Denied));
    }

    #[test]
    fn lists_no_children_of_a_symlink() {
        let fake = Fixture::new();
        let elsewhere = fake.folder("elsewhere");
        fake.folder("elsewhere/folder");
        let link = fake.link(&elsewhere, "link");
        let paths = MacPaths {
            home: fake.home.clone(),
        };
        assert_eq!(paths.children(&link), Ok(Vec::new()));
    }

    #[test]
    fn protects_documents_linked_through_the_data_volume() {
        let fake = Fixture::new();
        let papers = fake.folder("Library/Caches/papers");
        fake.link(&through_data_volume(&papers), "Documents");
        let refused = fake.refusal("Library/Caches/papers");
        assert_eq!(refused, Some(Refusal::Protected));
    }

    #[test]
    fn protects_an_entry_in_a_cache_linked_through_the_data_volume() {
        let fake = Fixture::new();
        fake.folder("Library/Caches");
        let moved = fake.folder(".cache/jb");
        fake.folder(".cache/jb/IdeaIC/LocalHistory");
        fake.link(&through_data_volume(&moved), "Library/Caches/JetBrains");
        assert_eq!(fake.refusal(".cache/jb"), Some(Refusal::Protected));
    }

    #[test]
    fn protects_a_plain_link_when_home_is_spelled_through_the_data_volume() {
        let fake = Fixture::new();
        let papers = fake.folder("Library/Caches/papers");
        fake.link(&papers, "Documents");
        let home = through_data_volume(&fake.home);
        let paths = MacPaths { home: home.clone() };
        let facts = paths.facts(&home.join("Library/Caches/papers")).unwrap();
        let refused = approve(facts, &policy_for(&home).unwrap()).err();
        assert_eq!(refused, Some(Refusal::Protected));
    }

    #[test]
    fn flags_a_link_from_outside_into_home_through_the_data_volume() {
        let fake = Fixture::new();
        let cache = through_data_volume(&fake.folder(CACHE));
        let alias = fake.link(&cache, fake.temp.path().join("alias"));
        assert!(fake.facts(&alias).unwrap().crosses_symlink);
        assert!(fake.refusal(&alias).is_some());
    }

    #[test]
    fn refuses_everything_when_an_entry_leads_to_a_folder_holding_home() {
        let parent = |fake: &Fixture| fake.temp.path().to_path_buf();
        let spelled = |fake: &Fixture| through_data_volume(fake.temp.path());
        let home = |fake: &Fixture| fake.home.clone();
        for target in [parent, spelled, home] {
            let fake = Fixture::new();
            fake.folder(CACHE);
            fake.link(&target(&fake), "Documents");
            let policy = policy_for(&fake.home).unwrap();
            assert!(policy.protected.contains(&fake.real_home()));
            assert_eq!(fake.refusal(CACHE), Some(Refusal::Protected));
        }
    }

    // Reads only: a test may not make a link that points there.
    #[test]
    fn takes_the_data_volume_for_a_folder_holding_home() {
        let fake = Fixture::new();
        let beside = fake.folder(fake.temp.path().join("beside"));
        let home = fake.real_home();
        assert_eq!(contains_home(Path::new(DATA_VOLUME), &home), Ok(true));
        assert_eq!(contains_home(&beside, &home), Ok(false));
    }

    #[test]
    fn rejects_the_data_volume_as_home() {
        let error = policy_for(Path::new("/System/Volumes/Data")).err();
        assert!(matches!(error, Some(PortError::Other(_))), "{error:?}");
    }

    #[test]
    fn lists_no_children_of_a_symlink_written_with_a_trailing_slash() {
        let fake = Fixture::new();
        fake.folder("elsewhere/folder");
        let link = fake.link(&fake.home.join("elsewhere"), "link");
        let paths = MacPaths {
            home: fake.home.clone(),
        };
        for end in ["/", "/."] {
            let mut spelled = link.clone().into_os_string();
            spelled.push(end);
            let children = paths.children(Path::new(&spelled));
            assert_eq!(children, Ok(Vec::new()), "{end}");
        }
    }

    #[test]
    fn missing_path_is_not_found() {
        let fake = Fixture::new();
        for path in [CACHE, "missing"] {
            assert_eq!(fake.facts(path).err(), Some(PortError::NotFound), "{path}");
        }
    }

    #[test]
    fn refuses_a_relative_path() {
        let fake = Fixture::new();
        let paths = MacPaths {
            home: fake.home.clone(),
        };
        // `src` exists in the folder the tests run in.
        for path in ["src", "", "."] {
            let error = paths.facts(Path::new(path)).err();
            assert!(matches!(error, Some(PortError::Other(_))), "{path:?}");
        }
    }

    #[test]
    fn reports_a_permission_error_as_denied() {
        let fake = Fixture::new();
        fake.folder("locked/inside");
        let locked = fake.home.join("locked");
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let paths = MacPaths {
            home: fake.home.clone(),
        };
        let facts = fake.facts("locked/inside").err();
        let children = paths.children(&locked).err();
        // Given back first, so that the temporary folder can be removed.
        fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(facts, Some(PortError::Denied));
        assert_eq!(children, Some(PortError::Denied));
    }

    #[test]
    fn lists_only_the_direct_subfolders_as_children() {
        let fake = Fixture::new();
        let root = fake.folder("Library/Caches");
        let folder = fake.folder("Library/Caches/folder/deeper");
        fs::write(root.join("file"), "").unwrap();
        fake.link(&folder, "Library/Caches/link");
        fake.link(&root.join("file"), "Library/Caches/file-link");
        fake.link(&root.join("gone"), "Library/Caches/dangling");
        let paths = MacPaths {
            home: fake.home.clone(),
        };
        assert_eq!(paths.children(&root), Ok(vec![root.join("folder")]));
        let missing = paths.children(&root.join("missing"));
        assert_eq!(missing, Err(PortError::NotFound));
    }
}
