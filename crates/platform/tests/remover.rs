//! Removing, on homes in temporary folders. Nothing here moves anything to a Trash, except on
//! a disk image of the test's own.

#![cfg(target_os = "macos")]

#[cfg(test)]
#[expect(dead_code, reason = "this file needs only the image of the helpers")]
mod support;

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs::{self, Permissions};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use desilt_core::guard::{ClearedPath, approve, clear};
    use desilt_core::ports::{PathInspector, PortError, Remover};
    use desilt_platform::macos::paths::{MacPaths, policy_for};
    use desilt_platform::remover::FsRemover;
    use tempfile::TempDir;

    use super::support::ApfsImage;

    const CACHE: &str = "Library/Caches/selected";
    const NEIGHBOUR: &str = "Library/Caches/neighbour/keep";

    /// A home with a cache folder to empty and a neighbour of it that must stay.
    pub(crate) struct Home {
        pub home: PathBuf,
        pub cache: PathBuf,
    }

    impl Home {
        /// `root` is a temporary folder or a volume of the test's own.
        pub fn new(root: &Path) -> Home {
            let home = fs::canonicalize(root).unwrap().join("home");
            let cache = home.join(CACHE);
            fs::create_dir_all(&cache).unwrap();
            let made = Home { home, cache };
            made.file(NEIGHBOUR, "stays");
            made
        }

        /// Writes a file below home, with the folders it needs.
        pub fn file(&self, path: impl AsRef<Path>, content: &str) -> PathBuf {
            let file = self.home.join(path);
            assert!(file.starts_with(&self.home));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, content).unwrap();
            file
        }

        /// A file in the cache.
        pub fn cached(&self, name: &str) -> PathBuf {
            self.file(Path::new(CACHE).join(name), "cached")
        }

        /// A link in the cache, which may only point inside this home.
        pub fn link(&self, target: &Path, name: &str) {
            let link = self.cache.join(name);
            assert!(target.starts_with(&self.home));
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(target, link).unwrap();
        }

        /// The clearance of the cache, got the way the program gets it.
        pub fn cleared(&self) -> ClearedPath {
            let paths = MacPaths {
                home: self.home.clone(),
            };
            let policy = policy_for(&self.home).unwrap();
            let approved = approve(paths.facts(&self.cache).unwrap(), &policy).unwrap();
            clear(&approved, paths.facts(&self.cache).unwrap(), &policy).unwrap()
        }

        pub fn delete(&self) -> Result<(), PortError> {
            FsRemover.delete_contents(self.cleared())
        }

        pub fn assert_neighbour_stays(&self) {
            let kept = fs::read_to_string(self.home.join(NEIGHBOUR)).unwrap();
            assert_eq!(kept, "stays");
        }
    }

    fn home() -> (TempDir, Home) {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::new(temp.path());
        (temp, home)
    }

    pub(crate) fn names_in(folder: &Path) -> Vec<OsString> {
        let entries = fs::read_dir(folder).unwrap();
        let mut names: Vec<OsString> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    }

    fn assert_emptied(home: &Home) {
        assert_eq!(names_in(&home.cache), Vec::<OsString>::new());
        home.assert_neighbour_stays();
    }

    fn assert_is_file(path: &Path, content: &str) {
        assert_eq!(fs::read_to_string(path).unwrap(), content, "{path:?}");
    }

    #[test]
    fn delete_keeps_the_cache_folder_itself() {
        let (_temp, home) = home();
        home.cached("file");
        home.cached("folder/deeper/file");
        let before = fs::metadata(&home.cache).unwrap().ino();

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
        assert_eq!(fs::metadata(&home.cache).unwrap().ino(), before);
    }

    #[test]
    fn delete_removes_a_symlink_but_not_what_it_points_to() {
        let (_temp, home) = home();
        let outside = home.file("outside/data", "outside");
        let folder = outside.parent().unwrap();
        home.link(folder, "to-folder");
        home.link(folder, "sub/deeper/to-folder");
        home.link(&outside, "to-file");
        home.link(&outside, "sub/to-file");
        home.link(&home.home.join("gone"), "dangling");

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
        assert_is_file(&outside, "outside");
    }

    #[test]
    fn delete_does_not_follow_a_link_to_the_parent_of_the_cache() {
        let (_temp, home) = home();
        let parent = home.cache.parent().unwrap();
        home.link(parent, "up");
        home.link(parent, "sub/up");

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
    }

    #[test]
    fn delete_removes_hidden_files_and_folders() {
        let (_temp, home) = home();
        for name in [".hidden", ".folder/.file", "..twice", "sub/.hidden"] {
            home.cached(name);
        }

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
    }

    #[test]
    fn delete_removes_oddly_named_entries() {
        let (_temp, home) = home();
        for name in [
            "a b",
            " ",
            "two\nlines",
            "-rf",
            "--",
            "*",
            "~",
            "H\u{1b0}\u{1a1}ng",
        ] {
            home.cached(name);
        }
        fs::create_dir(home.cache.join(OsString::from_vec(b"-r\n folder".to_vec()))).unwrap();

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
    }

    #[test]
    fn delete_accepts_an_empty_cache() {
        let (_temp, home) = home();

        assert_eq!(home.delete(), Ok(()));

        assert_emptied(&home);
    }

    fn permit(folder: &Path, mode: u32) {
        fs::set_permissions(folder, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn delete_reports_a_file_it_cannot_remove() {
        let (_temp, home) = home();
        let locked = ["locked-1", "locked-2"];
        for name in locked {
            home.cached(&format!("{name}/file"));
            permit(&home.cache.join(name), 0o500);
        }
        // Enough on both sides of the locked ones in whatever order they are listed.
        for name in ["a", "b", "m/file", "y", "z/file"] {
            home.cached(name);
        }
        let cleared = home.cleared();

        let result = FsRemover.delete_contents(cleared);

        let left = names_in(&home.cache);
        // Given back first, so that the temporary folder can be removed.
        for name in locked {
            permit(&home.cache.join(name), 0o700);
        }
        assert_eq!(left, locked);
        let Err(PortError::Other(message)) = result else {
            panic!("{result:?}");
        };
        assert!(message.starts_with("2 entries are left"), "{message}");
        assert!(message.contains("locked-"), "{message}");
        assert!(message.contains("Permission denied"), "{message}");
        assert!(message.contains("may already be removed"), "{message}");
        assert!(!message.contains('\n'), "{message}");
        home.assert_neighbour_stays();
    }

    /// Moves the cleared cache away, and returns where it went.
    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn move_away(home: &Home) -> PathBuf {
        let aside = home.home.join("aside");
        fs::rename(&home.cache, &aside).unwrap();
        aside
    }

    fn assert_refused_as_replaced(result: Result<(), PortError>) {
        let Err(PortError::Other(message)) = result else {
            panic!("{result:?}");
        };
        assert!(message.contains("nothing was removed"), "{message}");
    }

    #[test]
    fn delete_refuses_another_folder_renamed_into_its_place() {
        let (_temp, home) = home();
        home.cached("old");
        let cleared = home.cleared();
        let aside = move_away(&home);
        let new = home.cached("new");

        assert_refused_as_replaced(FsRemover.delete_contents(cleared));

        assert_is_file(&new, "cached");
        assert_is_file(&aside.join("old"), "cached");
        home.assert_neighbour_stays();
    }

    #[test]
    fn delete_refuses_a_symlink_put_in_its_place() {
        let (_temp, home) = home();
        home.cached("old");
        let cleared = home.cleared();
        let aside = move_away(&home);
        let neighbour = home.home.join(NEIGHBOUR);
        symlink(neighbour.parent().unwrap(), &home.cache).unwrap();

        assert_refused_as_replaced(FsRemover.delete_contents(cleared));

        assert_is_file(&aside.join("old"), "cached");
        home.assert_neighbour_stays();
    }

    #[test]
    #[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
    fn delete_leaves_an_entry_that_holds_a_mounted_volume() {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::new(temp.path());
        home.cached("plain");
        // Spelled from `temp.path()`, which the image checks it against.
        let mount = temp.path().join("home").join(CACHE).join("sub/mounted");
        fs::create_dir_all(&mount).unwrap();
        let cleared = home.cleared();
        let image = ApfsImage::mounted_in("dc-remover-mount", temp, &mount);
        fs::write(image.path().join("on-volume"), "stays").unwrap();

        let result = FsRemover.delete_contents(cleared);

        assert!(matches!(result, Err(PortError::Other(_))), "{result:?}");
        assert_is_file(&image.path().join("on-volume"), "stays");
        assert_eq!(names_in(&home.cache), ["sub"]);
        home.assert_neighbour_stays();
    }
}

// Outside `tests`, so that `--exact` picks it by its name alone.
#[test]
#[ignore = "makes an APFS disk image, which has left a hung formatter on a Mac; CI runs it"]
fn trash_moves_content_to_the_volume_trash() {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    use desilt_core::ports::Remover;
    use desilt_platform::remover::FsRemover;

    let image = support::ApfsImage::new("dc-remover-trash");
    let home = tests::Home::new(image.path());
    home.cached("file");
    home.cached("folder/inside");
    home.cached(".hidden");
    let outside = home.file("outside/data", "outside");
    home.link(outside.parent().unwrap(), "to-folder");
    home.link(&outside, "to-file");
    // Whatever the program's own lock does, this test never trashes on the volume of a home.
    let device = |path: &std::path::Path| fs::metadata(path).unwrap().dev();
    assert_eq!(device(&home.cache), device(image.path()));
    assert_ne!(device(&home.cache), device(&std::env::temp_dir()));

    assert_eq!(FsRemover.trash_contents(home.cleared()), Ok(()));

    assert!(tests::names_in(&home.cache).is_empty());
    let user = fs::metadata(&home.home).unwrap().uid();
    let trash = image.path().join(".Trashes").join(user.to_string());
    for (name, content) in [
        ("file", "cached"),
        ("folder/inside", "cached"),
        (".hidden", "cached"),
    ] {
        assert_eq!(
            fs::read_to_string(trash.join(name)).unwrap(),
            content,
            "{name}"
        );
    }
    for name in ["to-folder", "to-file"] {
        let moved = fs::symlink_metadata(trash.join(name)).unwrap();
        assert!(moved.is_symlink(), "{name}");
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    home.assert_neighbour_stays();
}
