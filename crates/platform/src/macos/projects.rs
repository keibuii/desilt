//! Looks for build folders below a folder, and lists what is in one. Reads names and kinds only,
//! never what is in a file.

use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use desilt_core::evidence::is_candidate;
use desilt_core::ports::{FoundFolders, Named, NamedKind, PortError, ProjectFinder};
use desilt_core::rule::FolderSigns;

use super::crawl::crawl;
use super::meter::{MacMeter, reads_as_resource_fork};
use super::port_error;

/// Searches with this many threads.
pub struct MacProjects {
    pub threads: usize,
}

impl Default for MacProjects {
    /// As many as measuring takes, for the same reason.
    fn default() -> Self {
        let threads = MacMeter::default().threads;
        MacProjects { threads }
    }
}

impl ProjectFinder for MacProjects {
    fn find(&self, root: &Path, signs: &[FolderSigns]) -> Result<FoundFolders, PortError> {
        let (root, metadata) = real_folder(root)?;
        let search = Search {
            root: &root,
            device: metadata.dev(),
            signs,
        };
        let visit = |folder: &Path, gathered: &mut Gathered, subfolders: &mut Vec<PathBuf>| {
            search.visit(folder, gathered, subfolders);
        };
        total(crawl(root.clone(), self.threads, visit)?)
    }

    fn entries(&self, dir: &Path) -> Result<Vec<Named>, PortError> {
        let (dir, _) = real_folder(dir)?;
        list(&dir).map_err(port_error)
    }
}

/// The folder at `path`, which may not be a link. The path is spelled anew first, as the system
/// follows a link that has a `/` after it.
fn real_folder(path: &Path) -> Result<(PathBuf, Metadata), PortError> {
    let path: PathBuf = path.components().collect();
    let metadata = fs::symlink_metadata(&path).map_err(port_error)?;
    if !metadata.is_dir() {
        let text = format!("`{}` is not a folder", path.display());
        return Err(PortError::Other(text));
    }
    Ok((path, metadata))
}

/// What is directly in `dir`. A listing with a gap is an error, as what is missing from it could
/// be the very thing that counts.
fn list(dir: &Path) -> io::Result<Vec<Named>> {
    let read = |entry: io::Result<DirEntry>| {
        let entry = entry?;
        let kind = entry.file_type()?;
        let kind = if kind.is_dir() {
            NamedKind::Folder
        } else if kind.is_file() {
            NamedKind::File
        } else {
            NamedKind::Other
        };
        Ok(Named {
            name: entry.file_name(),
            kind,
        })
    };
    fs::read_dir(dir)?.map(read).collect()
}

/// What one thread has found so far.
#[derive(Default)]
struct Gathered {
    found: FoundFolders,
    /// Why the root could not be listed.
    failed: Option<PortError>,
}

fn total(gathered: Vec<Gathered>) -> Result<FoundFolders, PortError> {
    let mut total = FoundFolders::default();
    for Gathered { found, failed } in gathered {
        if let Some(error) = failed {
            return Err(error);
        }
        total.folders.extend(found.folders);
        total.unreadable += found.unreadable;
    }
    total.folders.sort();
    Ok(total)
}

/// What every thread of one search goes by.
struct Search<'a> {
    root: &'a Path,
    /// The volume of the root, which the search does not leave.
    device: u64,
    signs: &'a [FolderSigns],
}

impl Search<'_> {
    fn visit(&self, folder: &Path, gathered: &mut Gathered, subfolders: &mut Vec<PathBuf>) {
        match list(folder) {
            Ok(entries) => {
                subfolders.extend(self.take_in(folder, &entries, &mut gathered.found));
            }
            Err(error) if folder == self.root => gathered.failed = Some(port_error(error)),
            Err(error) => count_failure(folder, &error, &mut gathered.found),
        }
    }

    /// Reports the subfolders that a rule is about, and returns the others, to be visited.
    fn take_in(&self, folder: &Path, entries: &[Named], found: &mut FoundFolders) -> Vec<PathBuf> {
        let mut others = Vec::new();
        for entry in entries.iter().filter(|entry| may_be_searched(entry)) {
            let path = folder.join(&entry.name);
            if !self.is_on_the_volume(&path, found) {
                continue;
            }
            let is_about = |signs: &FolderSigns| is_candidate(signs, &entry.name, folder, entries);
            if self.signs.iter().any(is_about) {
                found.folders.push(path);
            } else {
                others.push(path);
            }
        }
        others
    }

    /// Whether `path` is still a folder, on the volume of the root. Asked before it is read.
    fn is_on_the_volume(&self, path: &Path, found: &mut FoundFolders) -> bool {
        match fs::symlink_metadata(path) {
            Ok(metadata) => metadata.is_dir() && metadata.dev() == self.device,
            Err(error) => {
                count_failure(path, &error, found);
                false
            }
        }
    }
}

/// Nothing in the folder of Git is a project. Its name is compared without case, as the usual
/// volume of a Mac does.
fn may_be_searched(entry: &Named) -> bool {
    entry.kind == NamedKind::Folder && !entry.name.eq_ignore_ascii_case(".git")
}

/// One that vanished since its name was read holds nothing to find.
fn count_failure(path: &Path, error: &io::Error, found: &mut FoundFolders) {
    let vanished = error.kind() == io::ErrorKind::NotFound && !reads_as_resource_fork(path);
    if !vanished {
        found.unreadable += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use desilt_core::rule::{Sign, SignKind};
    use tempfile::TempDir;

    use super::*;

    /// A folder `code` to search, with room beside it, all the test's own.
    struct Fixture {
        temp: TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let temp = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp.path()).unwrap().join("code");
            fs::create_dir(&root).unwrap();
            Fixture { temp, root }
        }

        /// A path below the root, or beside it for one starting with `..`.
        fn folder(&self, name: &str) -> PathBuf {
            let folder = self.root.join(name);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        fn file(&self, name: &str) {
            let file = self.root.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").unwrap();
        }

        /// A project `name` with `package.json` and `node_modules`.
        fn package(&self, name: &str) -> PathBuf {
            self.file(&format!("{name}/package.json"));
            self.folder(&format!("{name}/node_modules"))
        }

        fn find(&self) -> FoundFolders {
            find(&self.root).unwrap()
        }
    }

    fn beside(name: &str, file: &str) -> FolderSigns {
        let sign = Sign {
            within: None,
            pattern: file.to_owned(),
            kind: SignKind::File,
        };
        FolderSigns {
            names: vec![name.to_owned()],
            beside: vec![vec![sign]],
            marks: Vec::new(),
            known: None,
        }
    }

    /// Looks for `target` beside `Cargo.toml` and `node_modules` beside `package.json`.
    fn find(root: &Path) -> Result<FoundFolders, PortError> {
        let signs = [
            beside("target", "Cargo.toml"),
            beside("node_modules", "package.json"),
        ];
        MacProjects { threads: 4 }.find(root, &signs)
    }

    fn only(folders: Vec<PathBuf>) -> FoundFolders {
        FoundFolders {
            folders,
            unreadable: 0,
        }
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn finds_folders_with_their_file_beside_them_in_order() {
        let fixture = Fixture::new();
        fixture.file("b/Cargo.toml");
        let target = fixture.folder("b/target");
        let modules = fixture.package("a/deep/er");
        fixture.file("Cargo.toml");
        let top = fixture.folder("target");

        assert_eq!(fixture.find(), only(vec![modules, target, top]));
    }

    #[test]
    fn goes_into_a_folder_that_only_has_the_name() {
        let fixture = Fixture::new();
        let modules = fixture.package("target/app");

        assert_eq!(fixture.find(), only(vec![modules]));
    }

    #[test]
    fn does_not_go_into_a_folder_it_has_found() {
        let fixture = Fixture::new();
        let modules = fixture.package("app");
        fixture.package("app/node_modules/x");

        assert_eq!(fixture.find(), only(vec![modules]));
    }

    #[test]
    fn does_not_go_into_a_git_folder() {
        let fixture = Fixture::new();
        fixture.package("a/.git/app");
        fixture.package("b/.GIT/app");

        assert_eq!(fixture.find(), only(Vec::new()));
    }

    #[test]
    fn never_takes_the_root_itself() {
        let fixture = Fixture::new();
        let modules = fixture.package("app");

        assert_eq!(find(&modules), Ok(only(Vec::new())));
    }

    #[test]
    fn follows_no_link() {
        let fixture = Fixture::new();
        let outside = fixture.package("../outside");
        let project = outside.parent().unwrap();
        fixture.file("app/package.json");
        symlink(&outside, fixture.root.join("app/node_modules")).unwrap();
        symlink(project, fixture.root.join("linked")).unwrap();
        fixture.folder("other/node_modules");
        symlink(
            project.join("package.json"),
            fixture.root.join("other/package.json"),
        )
        .unwrap();

        assert_eq!(fixture.find(), only(Vec::new()));
    }

    #[test]
    fn counts_folders_it_cannot_look_into_and_goes_on() {
        let fixture = Fixture::new();
        let modules = fixture.package("app");
        let closed = fixture.folder("closed");
        fixture.package("unsearchable/app");
        let unsearchable = fixture.root.join("unsearchable");
        set_mode(&closed, 0o000);
        // Its names can be listed, but nothing about them can be read.
        set_mode(&unsearchable, 0o600);

        let found = find(&fixture.root);

        set_mode(&closed, 0o700);
        set_mode(&unsearchable, 0o700);
        let expected = FoundFolders {
            folders: vec![modules],
            unreadable: 2,
        };
        assert_eq!(found, Ok(expected));
    }

    #[expect(clippy::disallowed_methods, reason = "moves what the test made")]
    fn rename(from: &Path, to: &Path) {
        fs::rename(from, to).unwrap();
    }

    #[test]
    fn counts_a_folder_that_the_system_takes_for_a_resource_fork() {
        let fixture = Fixture::new();
        fixture.package("a/other/rsrc");
        // It cannot be made under this name, only given it.
        rename(
            &fixture.root.join("a/other"),
            &fixture.root.join("a/..namedfork"),
        );

        assert_eq!(fixture.find().unreadable, 1);
    }

    #[test]
    fn finds_names_with_accents_spaces_and_newlines() {
        let fixture = Fixture::new();
        let modules = fixture.package("D\u{1ef1} \u{e1}n m\u{1edb}i\nhai");

        assert_eq!(fixture.find(), only(vec![modules]));
    }

    #[test]
    fn says_what_is_wrong_with_the_root() {
        let fixture = Fixture::new();
        fixture.file("file");
        let link = fixture.temp.path().join("link");
        symlink(&fixture.root, &link).unwrap();

        let missing = fixture.root.join("missing");
        assert_eq!(find(&missing), Err(PortError::NotFound));
        for not_a_folder in [fixture.root.join("file"), link.join(""), link] {
            let answer = find(&not_a_folder);
            assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        }
        set_mode(&fixture.root, 0o000);
        let closed = find(&fixture.root);
        set_mode(&fixture.root, 0o700);
        assert_eq!(closed, Err(PortError::Denied));
    }

    fn entries(dir: &Path) -> Result<Vec<Named>, PortError> {
        let mut found = MacProjects::default().entries(dir)?;
        found.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(found)
    }

    #[test]
    fn says_what_each_entry_is_without_following_it() {
        let fixture = Fixture::new();
        fixture.file("a-file");
        fixture.folder("b-folder/inside");
        symlink(fixture.root.join("b-folder"), fixture.root.join("c-link")).unwrap();
        symlink("/nowhere", fixture.root.join("d-dangling")).unwrap();

        let named = |name: &str, kind| Named {
            name: name.into(),
            kind,
        };
        let expected = vec![
            named("a-file", NamedKind::File),
            named("b-folder", NamedKind::Folder),
            named("c-link", NamedKind::Other),
            named("d-dangling", NamedKind::Other),
        ];
        assert_eq!(entries(&fixture.root), Ok(expected));
    }

    #[test]
    fn lists_no_link_and_nothing_but_a_folder() {
        let fixture = Fixture::new();
        fixture.file("file");
        let link = fixture.temp.path().join("link");
        symlink(&fixture.root, &link).unwrap();

        let missing = fixture.root.join("missing");
        assert_eq!(entries(&missing), Err(PortError::NotFound));
        for not_a_folder in [fixture.root.join("file"), link.join(""), link] {
            let answer = entries(&not_a_folder);
            assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        }
        set_mode(&fixture.root, 0o000);
        let closed = entries(&fixture.root);
        set_mode(&fixture.root, 0o700);
        assert_eq!(closed, Err(PortError::Denied));
    }
}
