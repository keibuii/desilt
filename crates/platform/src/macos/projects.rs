//! Looks for build folders below a folder, and lists what is in one. Reads names and kinds only,
//! never what is in a file.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use desilt_core::evidence::{holds_a_mark, is_candidate};
use desilt_core::ports::{FoundFolders, Named, NamedKind, PortError, ProjectFinder};
use desilt_core::rule::FolderSigns;

use super::bulk::{Ask, Entry, EntryKind, read_folder};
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
        let root = spelled_anew(root);
        let (_, device) = open_folder(&root).map_err(port_error)?;
        let search = Search {
            root: &root,
            device,
            signs,
        };
        let visit = |folder: &Path, gathered: &mut Gathered, subfolders: &mut Vec<PathBuf>| {
            search.visit(folder, gathered, subfolders);
        };
        total(crawl(root.clone(), self.threads, visit)?)
    }

    fn entries(&self, dir: &Path) -> Result<Vec<Named>, PortError> {
        let (folder, _) = open_folder(&spelled_anew(dir)).map_err(port_error)?;
        Reader::default().list(&folder)
    }
}

/// The path without a `/` at its end, after which the system would follow a link.
fn spelled_anew(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Opens a folder, through no link in any part of its path, and says which volume it is on.
fn open_folder(path: &Path) -> io::Result<(File, u64)> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC;
    let folder = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    let device = folder.metadata()?.dev();
    Ok((folder, device))
}

/// What one thread reads folders with, kept from one folder to the next.
#[derive(Default)]
struct Reader {
    buffer: Vec<u8>,
    entries: Vec<Entry>,
}

impl Reader {
    /// What is directly in `folder`, which must not have been read from yet. A listing with a
    /// gap is an error, as what is missing from it could be the very thing that counts.
    fn list(&mut self, folder: &File) -> Result<Vec<Named>, PortError> {
        // Sizes do not matter here, so this asks for what is told sooner.
        read_folder(
            folder,
            Ask::WhetherShared,
            &mut self.buffer,
            &mut self.entries,
        )?;
        self.entries.drain(..).map(named).collect()
    }
}

fn named(entry: Entry) -> Result<Named, PortError> {
    let kind = match entry.kind {
        EntryKind::Folder => NamedKind::Folder,
        EntryKind::File => NamedKind::File,
        EntryKind::Other => NamedKind::Other,
        EntryKind::Unreadable => {
            let text = "an entry of a folder could not be read";
            return Err(PortError::Other(text.to_owned()));
        }
    };
    Ok(Named {
        name: entry.name,
        kind,
    })
}

/// What one thread has found so far.
#[derive(Default)]
struct Gathered {
    found: FoundFolders,
    reader: Reader,
    /// Why the root could not be listed.
    failed: Option<PortError>,
}

fn total(gathered: Vec<Gathered>) -> Result<FoundFolders, PortError> {
    let mut total = FoundFolders::default();
    for Gathered { found, failed, .. } in gathered {
        if let Some(error) = failed {
            return Err(error);
        }
        total.folders.extend(found.folders);
        total.unreadable += found.unreadable;
    }
    total.folders.sort();
    Ok(total)
}

/// What a search does with a folder it came upon.
enum Finding {
    Report,
    /// No rule is about it, but one may be about something inside.
    GoInto,
    LeaveOut,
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
        match self.look_into(folder, &mut gathered.reader) {
            Ok(Some(entries)) => subfolders.extend(self.take_in(folder, &entries, gathered)),
            Ok(None) if folder == self.root => {
                let text = "the folder to search is on another volume now";
                gathered.failed = Some(PortError::Other(text.to_owned()));
            }
            // Another volume is left alone.
            Ok(None) => {}
            Err(error) if folder == self.root => gathered.failed = Some(error),
            Err(error) => count_failure(folder, &error, &mut gathered.found),
        }
    }

    /// What is in `folder`, or `None` when it is on another volume. The volume is that of the
    /// folder that was opened and is read, whatever its path leads to by now.
    fn look_into(
        &self,
        folder: &Path,
        reader: &mut Reader,
    ) -> Result<Option<Vec<Named>>, PortError> {
        let (opened, device) = open_folder(folder).map_err(port_error)?;
        if device != self.device {
            return Ok(None);
        }
        reader.list(&opened).map(Some)
    }

    /// Reports the subfolders that a rule is about, and returns the others, to be visited.
    fn take_in(&self, folder: &Path, entries: &[Named], gathered: &mut Gathered) -> Vec<PathBuf> {
        let mut others = Vec::new();
        for entry in entries.iter().filter(|entry| may_be_searched(entry)) {
            let path = folder.join(&entry.name);
            let is_about = |signs: &&FolderSigns| is_candidate(signs, &entry.name, folder, entries);
            let about: Vec<_> = self.signs.iter().filter(is_about).collect();
            match self.weigh(&path, &about, gathered) {
                Finding::Report => gathered.found.folders.push(path),
                Finding::GoInto => others.push(path),
                Finding::LeaveOut => {}
            }
        }
        others
    }

    /// `about` are the signs that fit the name of the folder and what is beside it. Where a rule
    /// asks for nothing beside, that is the name alone, which anybody may use, so such a folder
    /// needs a mark inside as well.
    fn weigh(&self, path: &Path, about: &[&FolderSigns], gathered: &mut Gathered) -> Finding {
        if about.is_empty() {
            return Finding::GoInto;
        }
        if about.iter().any(|signs| !signs.beside.is_empty()) {
            return match self.is_on_the_volume(path, &mut gathered.found) {
                true => Finding::Report,
                false => Finding::LeaveOut,
            };
        }
        match self.look_into(path, &mut gathered.reader) {
            Ok(Some(inside)) if about.iter().any(|signs| holds_a_mark(signs, &inside)) => {
                Finding::Report
            }
            Ok(Some(_)) => Finding::GoInto,
            // Another volume is left alone.
            Ok(None) => Finding::LeaveOut,
            Err(error) => {
                count_failure(path, &error, &mut gathered.found);
                Finding::LeaveOut
            }
        }
    }

    /// Whether `path` is still a folder, on the volume of the root. Asked of a folder that is
    /// reported without being opened.
    fn is_on_the_volume(&self, path: &Path, found: &mut FoundFolders) -> bool {
        match fs::symlink_metadata(path) {
            Ok(metadata) => metadata.is_dir() && metadata.dev() == self.device,
            Err(error) => {
                count_failure(path, &port_error(error), found);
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
fn count_failure(path: &Path, error: &PortError, found: &mut FoundFolders) {
    let vanished = *error == PortError::NotFound && !reads_as_resource_fork(path);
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
        _temp: TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let temp = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp.path()).unwrap().join("code");
            fs::create_dir(&root).unwrap();
            Fixture { _temp: temp, root }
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

    fn mark(name: &str) -> Vec<Sign> {
        vec![Sign {
            within: None,
            pattern: name.to_owned(),
            kind: SignKind::File,
        }]
    }

    /// `venv` with `pyvenv.cfg` in it, and nothing beside it.
    fn venv() -> FolderSigns {
        FolderSigns {
            names: vec!["venv".to_owned()],
            beside: Vec::new(),
            marks: mark("pyvenv.cfg"),
            known: None,
        }
    }

    /// Looks for [`venv`], for `target` with `CACHEDIR.TAG` in it beside `Cargo.toml`, and for
    /// `node_modules` beside `package.json`.
    fn find_marked(root: &Path) -> FoundFolders {
        let target = FolderSigns {
            marks: mark("CACHEDIR.TAG"),
            ..beside("target", "Cargo.toml")
        };
        let signs = [venv(), target, beside("node_modules", "package.json")];
        MacProjects { threads: 4 }.find(root, &signs).unwrap()
    }

    #[test]
    fn takes_a_folder_with_nothing_beside_it_for_its_mark() {
        let fixture = Fixture::new();
        fixture.file("app/venv/pyvenv.cfg");
        fixture.package("app/venv/lib/x");

        let venv = fixture.root.join("app/venv");
        assert_eq!(find_marked(&fixture.root), only(vec![venv]));
    }

    #[test]
    fn goes_into_a_folder_with_nothing_beside_it_and_no_mark() {
        let fixture = Fixture::new();
        fixture.folder("venv/pyvenv.cfg");
        let modules = fixture.package("venv/app");

        assert_eq!(find_marked(&fixture.root), only(vec![modules]));
    }

    #[test]
    fn counts_a_folder_once_when_its_marks_cannot_be_read() {
        let fixture = Fixture::new();
        fixture.file("app/venv/pyvenv.cfg");
        let venv = fixture.root.join("app/venv");
        set_mode(&venv, 0o000);

        let found = find_marked(&fixture.root);

        set_mode(&venv, 0o700);
        let expected = FoundFolders {
            folders: Vec::new(),
            unreadable: 1,
        };
        assert_eq!(found, expected);
    }

    // Whoever judges it says that it has no mark, or that it cannot be read.
    #[test]
    fn does_not_look_into_a_folder_with_its_file_beside_it() {
        let fixture = Fixture::new();
        fixture.file("closed/Cargo.toml");
        let closed = fixture.folder("closed/target");
        fixture.file("unmarked/Cargo.toml");
        fixture.package("unmarked/target/app");
        set_mode(&closed, 0o000);

        let found = find_marked(&fixture.root);

        set_mode(&closed, 0o700);
        let unmarked = fixture.root.join("unmarked/target");
        assert_eq!(found, only(vec![closed, unmarked]));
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
        let link = fixture.root.with_file_name("link");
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
        let link = fixture.root.with_file_name("link");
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

    #[test]
    fn lists_nothing_through_a_link() {
        let fixture = Fixture::new();
        fixture.folder("real/inside");
        symlink(fixture.root.join("real"), fixture.root.join("linked")).unwrap();

        let answer = entries(&fixture.root.join("linked/inside"));

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    /// One visit of `folder`, as a thread of a search of the root makes it.
    fn visit(fixture: &Fixture, device: u64, folder: &Path) -> (Gathered, Vec<PathBuf>) {
        let signs = [beside("node_modules", "package.json")];
        let search = Search {
            root: &fixture.root,
            device,
            signs: &signs,
        };
        let (mut gathered, mut subfolders) = (Gathered::default(), Vec::new());
        search.visit(folder, &mut gathered, &mut subfolders);
        (gathered, subfolders)
    }

    fn device(fixture: &Fixture) -> u64 {
        fs::metadata(&fixture.root).unwrap().dev()
    }

    #[test]
    fn a_visit_reads_nothing_on_another_volume() {
        let fixture = Fixture::new();
        fixture.package("app");
        fixture.folder("app/src");
        let other = device(&fixture) + 1;

        let (gathered, subfolders) = visit(&fixture, other, &fixture.root.join("app"));

        assert_eq!(gathered.found, FoundFolders::default());
        assert_eq!(gathered.failed, None);
        assert!(subfolders.is_empty(), "{subfolders:?}");
        // For the root itself there is no search to go on with.
        let (gathered, _) = visit(&fixture, other, &fixture.root);
        assert!(gathered.failed.is_some());
    }

    #[test]
    fn leaves_out_a_folder_with_a_mark_on_another_volume() {
        let fixture = Fixture::new();
        fixture.file("venv/pyvenv.cfg");
        let take_in = |device: u64| {
            let search = Search {
                root: &fixture.root,
                device,
                signs: &[venv()],
            };
            let entries = [Named {
                name: "venv".into(),
                kind: NamedKind::Folder,
            }];
            let mut gathered = Gathered::default();
            let others = search.take_in(&fixture.root, &entries, &mut gathered);
            assert!(others.is_empty(), "{others:?}");
            gathered.found
        };

        let here = device(&fixture);
        assert_eq!(take_in(here), only(vec![fixture.root.join("venv")]));
        assert_eq!(take_in(here + 1), only(Vec::new()));
    }

    #[test]
    fn a_visit_of_a_folder_that_vanished_counts_nothing() {
        let fixture = Fixture::new();

        let (gathered, subfolders) = visit(&fixture, device(&fixture), &fixture.root.join("gone"));

        assert_eq!(gathered.found, FoundFolders::default());
        assert_eq!(gathered.failed, None);
        assert!(subfolders.is_empty());
    }

    #[test]
    fn a_visit_does_not_read_through_a_parent_that_became_a_link() {
        let fixture = Fixture::new();
        fixture.package("../outside/app");
        fixture.folder("../outside/app/src");
        symlink(
            fixture.root.with_file_name("outside"),
            fixture.root.join("a"),
        )
        .unwrap();

        let (gathered, subfolders) = visit(&fixture, device(&fixture), &fixture.root.join("a/app"));

        let expected = FoundFolders {
            folders: Vec::new(),
            unreadable: 1,
        };
        assert_eq!(gathered.found, expected);
        assert!(subfolders.is_empty(), "{subfolders:?}");
    }
}
