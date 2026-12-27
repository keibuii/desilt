//! Adds up what a folder holds, reading its folders in parallel.

use std::fs::{File, OpenOptions};
use std::io::{self, Seek};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use desilt_core::guard::ApprovedPath;
use desilt_core::ports::{DisplaySize, Measurement, Measuring, PortError, UsageMeter};

use super::bulk::{Ask, Entry, EntryKind, read_folder};
use super::crawl::crawl;
use super::{port_error, snapshots};
use crate::ahead::Ahead;

/// How many read one folder. A thread mostly waits for the system, so the number of cores does
/// not matter much: with 3 cores, 6 threads took a quarter less time than 3, and with 8 cores 12
/// were no better than 6. As many folders are measured at the same time, each with its own
/// threads; those that find nothing to read only wait.
const THREADS: usize = 6;

/// Measures with this many threads.
pub struct MacMeter {
    pub threads: usize,
}

impl Default for MacMeter {
    fn default() -> Self {
        MacMeter { threads: THREADS }
    }
}

impl UsageMeter for MacMeter {
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        walk(target.as_path(), self.threads, PrivateSizes::Needed)
    }

    /// A folder that holds everything in one place keeps one thread busy while the others wait,
    /// so several folders are measured at the same time.
    fn measure_together<'a>(&'a self, targets: Vec<ApprovedPath>) -> Box<dyn Measuring + 'a> {
        let threads = self.threads;
        let folders = targets.iter().map(|target| target.as_path().to_owned());
        let work = move |folder: &PathBuf| walk(folder, threads, PrivateSizes::Needed);
        Box::new(UnderWay {
            meter: self,
            ahead: Ahead::start(folders.collect(), threads, work),
        })
    }

    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError> {
        walk(dir, self.threads, PrivateSizes::LeftOut).map(|found| DisplaySize {
            size: found.usage.allocated(),
            unreadable: found.unreadable,
        })
    }
}

struct UnderWay<'a> {
    meter: &'a MacMeter,
    ahead: Ahead<PathBuf, Result<Measurement, PortError>>,
}

impl Measuring for UnderWay<'_> {
    fn finish(&mut self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        let found = self.ahead.take(&target.as_path().to_owned());
        found.unwrap_or_else(|| self.meter.measure(target))
    }
}

/// What becomes of the private sizes of files, which take long to ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrivateSizes {
    /// Every one is known in the end. One is asked for only where it may differ from what the
    /// file has allocated.
    Needed,
    /// Only what is allocated matters.
    LeftOut,
}

/// Which folders are asked for private sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AskedFor {
    All,
    /// Those with a file that may share data with another.
    WithSharedData,
    None,
}

/// What one thread needs to read folders, and what it has found so far.
#[derive(Default)]
struct Scanner {
    buffer: Vec<u8>,
    entries: Vec<Entry>,
    found: Measurement,
    /// The last folder held clones, so the next one is likely to hold some as well.
    met_clones: bool,
}

impl Scanner {
    fn read(&mut self, folder: &File, private_sizes: AskedFor) -> Result<(), PortError> {
        let asks_at_once = match private_sizes {
            AskedFor::All => true,
            AskedFor::WithSharedData => self.met_clones,
            AskedFor::None => false,
        };
        if !asks_at_once {
            self.read_asking(folder, Ask::WhetherShared)?;
            let is_enough = !self.entries.iter().any(|entry| entry.needs_private_size);
            if is_enough || private_sizes == AskedFor::None {
                return Ok(());
            }
            let mut folder = folder;
            folder.rewind().map_err(port_error)?;
        }
        self.read_asking(folder, Ask::PrivateSize)?;
        let mut records = self.entries.iter().filter_map(|entry| entry.record);
        self.met_clones = records.any(|record| record.clone.is_some());
        Ok(())
    }

    fn read_asking(&mut self, folder: &File, ask: Ask) -> Result<(), PortError> {
        read_folder(folder, ask, &mut self.buffer, &mut self.entries)
    }
}

/// The volume to stay on, and how files on it are asked.
#[derive(Clone, Copy)]
struct Volume {
    device: u64,
    private_sizes: AskedFor,
}

/// Looks at everything below `target`, staying on its volume and following no links.
fn walk(
    target: &Path,
    threads: usize,
    private_sizes: PrivateSizes,
) -> Result<Measurement, PortError> {
    let folder = open_folder(target).map_err(port_error)?;
    let device = folder.metadata().map_err(port_error)?.dev();
    let walk_asking = |private_sizes: AskedFor| {
        let volume = Volume {
            device,
            private_sizes,
        };
        walk_on(volume, target, threads)
    };
    if private_sizes == PrivateSizes::LeftOut {
        return walk_asking(AskedFor::None);
    }
    // A snapshot can hold the data of any file, and only the private size tells.
    if snapshots::has_none(&folder) {
        let found = walk_asking(AskedFor::WithSharedData);
        // Unless one was made meanwhile.
        if snapshots::has_none(&folder) {
            return found;
        }
    }
    walk_asking(AskedFor::All)
}

fn walk_on(volume: Volume, target: &Path, threads: usize) -> Result<Measurement, PortError> {
    let visit = |folder: &Path, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>| {
        scan(folder, volume, scanner, subfolders);
    };
    let scanners = crawl(target.to_path_buf(), threads, visit)?;
    let mut total = Measurement {
        contains_repository: target
            .file_name()
            .is_some_and(|name| is_named(name, ".git") || is_of_other_version_control(name)),
        ..Measurement::default()
    };
    for Scanner { found, .. } in scanners {
        total.usage.merge(&found.usage);
        total.unreadable += found.unreadable;
        total.contains_repository |= found.contains_repository;
        // `None` is below every time, so what says nothing adds nothing.
        total.last_changed = total.last_changed.max(found.last_changed);
    }
    Ok(total)
}

/// Opens a folder, but not through a link at the end of its path.
fn open_folder(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
}

fn scan(folder: &Path, volume: Volume, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>) {
    match list(folder, volume, scanner) {
        Ok(()) => take_in(folder, scanner, subfolders),
        // It vanished since its name was read, so there is nothing left to count.
        Err(PortError::NotFound) if !reads_as_resource_fork(folder) => {}
        Err(_) => scanner.found.unreadable += 1,
    }
}

/// macOS reads a path ending in `..namedfork/rsrc` as the resource fork of what comes before,
/// so a real folder of that name is "not found" although it is there.
/// Test: counts_a_folder_that_the_system_takes_for_a_resource_fork.
pub(super) fn reads_as_resource_fork(path: &Path) -> bool {
    path.components()
        .any(|part| is_named(part.as_os_str(), "..namedfork"))
}

fn list(path: &Path, volume: Volume, scanner: &mut Scanner) -> Result<(), PortError> {
    let folder = open_folder(path).map_err(port_error)?;
    // The opened folder tells the truth: the entry of a mount point has the device below it.
    let metadata = folder.metadata().map_err(port_error)?;
    if metadata.dev() != volume.device {
        return Err(PortError::Other("on another volume".to_owned()));
    }
    // Its own time, which counts even if what is in it cannot be read.
    let changed = metadata.modified().ok();
    scanner.found.last_changed = scanner.found.last_changed.max(changed);
    scanner.read(&folder, volume.private_sizes)
}

fn take_in(folder: &Path, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>) {
    let Scanner { entries, found, .. } = scanner;
    found.contains_repository |= is_repository(entries);
    for entry in entries.drain(..) {
        // A folder says its own time once it is opened.
        if entry.kind != EntryKind::Folder {
            found.last_changed = found.last_changed.max(entry.modified);
        }
        match entry.kind {
            EntryKind::Folder => subfolders.push(folder.join(entry.name)),
            // A link and its like may take room of their own.
            EntryKind::File | EntryKind::Other => {
                if let Some(record) = entry.record {
                    found.usage.add(&record);
                }
            }
            EntryKind::Unreadable => found.unreadable += 1,
        }
    }
}

/// The folders in which Subversion, Mercurial and Jujutsu keep what they know of the files around.
const OF_OTHER_VERSION_CONTROL: [&str; 3] = [".svn", ".hg", ".jj"];

/// Whether a folder with these entries is, or holds, a repository or a checkout. The names are
/// compared without case, as the usual volume of a Mac does.
fn is_repository(entries: &[Entry]) -> bool {
    let holds = |wanted: &str| entries.iter().any(|entry| is_named(&entry.name, wanted));
    let mut folders = entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::Folder);
    // `.git` is a folder, or a file in a worktree or submodule. A bare repository has none.
    holds(".git")
        || ["HEAD", "objects", "refs"].into_iter().all(holds)
        || folders.any(|folder| is_of_other_version_control(&folder.name))
}

fn is_of_other_version_control(name: &std::ffi::OsStr) -> bool {
    let mut names = OF_OTHER_VERSION_CONTROL.into_iter();
    names.any(|known| is_named(name, known))
}

fn is_named(name: &std::ffi::OsStr, wanted: &str) -> bool {
    name.eq_ignore_ascii_case(wanted)
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::fs::{self, File, Permissions};
    use std::os::macos::fs::MetadataExt as _;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use desilt_core::guard::approve;
    use desilt_core::ports::PathInspector;
    use desilt_core::usage::{Bytes, Reclaimable};
    use tempfile::TempDir;

    use super::*;
    use crate::macos::paths::{MacPaths, policy_for};

    const MIB: u64 = 1 << 20;

    /// A cache folder `x` in a home of its own, with a folder outside of it.
    struct Fixture {
        temp: TempDir,
        home: PathBuf,
        cache: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let temp = tempfile::tempdir().unwrap();
            let home = fs::canonicalize(temp.path()).unwrap().join("home");
            let cache = home.join("Library/Caches/x");
            fs::create_dir_all(&cache).unwrap();
            Fixture { temp, home, cache }
        }

        /// A file of 1 MiB below the cache, or beside it for a path starting with `..`.
        fn file(&self, name: &str) -> PathBuf {
            let file = self.cache.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, vec![3; MIB as usize]).unwrap();
            file
        }

        fn folder(&self, name: &str) -> PathBuf {
            let folder = self.cache.join(name);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        fn approved(&self) -> ApprovedPath {
            let paths = MacPaths {
                home: self.home.clone(),
            };
            let facts = paths.facts(&self.cache).unwrap();
            approve(facts, &policy_for(&self.home).unwrap()).unwrap()
        }

        fn measure_with(&self, threads: usize) -> Measurement {
            let meter = MacMeter { threads };
            meter.measure(&self.approved()).unwrap()
        }

        fn measure(&self) -> Measurement {
            self.measure_with(4)
        }

        fn display_size(&self, dir: &Path) -> Result<DisplaySize, PortError> {
            MacMeter { threads: 4 }.size_for_display(dir)
        }
    }

    fn all(bytes: u64) -> Reclaimable {
        Reclaimable {
            at_least: Bytes(bytes),
            likely: Bytes(bytes),
            unmeasured: Bytes(0),
        }
    }

    fn whole(bytes: u64) -> DisplaySize {
        DisplaySize {
            size: Bytes(bytes),
            unreadable: 0,
        }
    }

    #[test]
    fn a_size_to_show_says_what_it_leaves_out() {
        let fixture = Fixture::new();
        fixture.file("a");
        let locked = fixture.folder("locked");
        set_mode(&locked, 0o000);

        let found = fixture.display_size(&fixture.cache);

        // Given back first, so that the temporary folder can be removed.
        set_mode(&locked, 0o700);
        let expected = DisplaySize {
            unreadable: 1,
            ..whole(MIB)
        };
        assert_eq!(found, Ok(expected));
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn adds_up_a_tree() {
        let fixture = Fixture::new();
        fixture.file("a");
        fixture.file("one/b");
        fixture.file("one/two/c");

        let found = fixture.measure();

        assert_eq!(found.usage.reclaimable(), all(3 * MIB));
        assert_eq!(found.unreadable, 0);
        assert!(!found.contains_repository);
        assert_eq!(fixture.display_size(&fixture.cache), Ok(whole(3 * MIB)));
    }

    #[test]
    fn counts_a_file_with_a_second_name_only_when_both_are_inside() {
        let fixture = Fixture::new();
        let inside = fixture.file("a");
        fs::hard_link(&inside, fixture.folder("sub").join("b")).unwrap();
        assert_eq!(fixture.measure().usage.reclaimable(), all(MIB));

        let kept = fixture.file("c");
        fs::hard_link(&kept, fixture.home.join("outside")).unwrap();

        let usage = fixture.measure().usage;
        assert_eq!(usage.reclaimable(), all(MIB));
        assert_eq!(usage.allocated(), Bytes(2 * MIB));
    }

    #[test]
    fn measures_an_empty_folder_as_nothing() {
        let found = Fixture::new().measure();

        assert_eq!(found.usage.reclaimable(), all(0));
        assert_eq!(found.unreadable, 0);
        assert!(!found.contains_repository);
    }

    #[test]
    fn does_not_follow_symlinks() {
        let fixture = Fixture::new();
        let outside = fixture.file("../outside/big");
        fixture.file("../outside/.git/HEAD");
        symlink(outside.parent().unwrap(), fixture.cache.join("folder")).unwrap();
        symlink(&outside, fixture.cache.join("file")).unwrap();
        symlink("/nowhere", fixture.cache.join("dangling")).unwrap();

        let found = fixture.measure();

        assert_eq!(found.usage.allocated(), Bytes(0));
        assert_eq!(found.unreadable, 0);
        assert!(!found.contains_repository);
    }

    #[expect(clippy::disallowed_methods, reason = "moves what the test made")]
    fn rename(from: &Path, to: &Path) {
        fs::rename(from, to).unwrap();
    }

    #[test]
    fn counts_a_folder_that_the_system_takes_for_a_resource_fork() {
        let fixture = Fixture::new();
        fixture.folder("a/other/rsrc/.git");
        // It cannot be made under this name, only given it.
        rename(
            &fixture.cache.join("a/other"),
            &fixture.cache.join("a/..namedfork"),
        );

        let found = fixture.measure();

        assert_eq!(found.unreadable, 1);
        assert!(!found.contains_repository);
    }

    #[test]
    fn does_not_count_what_has_no_data_as_unreadable() {
        let fixture = Fixture::new();
        symlink("/nowhere", fixture.cache.join("link")).unwrap();
        let pipe = CString::new(fixture.cache.join("pipe").into_os_string().into_vec()).unwrap();
        // SAFETY: the path is a string ending in zero that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        // The path of a socket may hold about 100 bytes, so it is made where that is enough.
        let short = fixture.temp.path().join("s");
        let _socket = UnixListener::bind(&short).unwrap();
        rename(&short, &fixture.cache.join("socket"));

        let found = fixture.measure();

        assert_eq!(found.unreadable, 0);
        assert_eq!(found.usage.reclaimable(), all(0));
    }

    #[expect(clippy::disallowed_methods, reason = "only `ditto` compresses a file")]
    fn compress(from: &Path, to: &Path) {
        let mut command = std::process::Command::new("/usr/bin/ditto");
        command.args(["--noclone", "--hfsCompression"]);
        assert!(command.args([from, to]).status().unwrap().success());
    }

    #[test]
    fn counts_a_compressed_file_as_unmeasured() {
        let fixture = Fixture::new();
        let plain = fixture.temp.path().join("plain");
        fs::write(&plain, b"hello\n".repeat(1 << 20)).unwrap();
        let packed = fixture.cache.join("packed");
        compress(&plain, &packed);
        let metadata = fs::metadata(&packed).unwrap();
        assert_ne!(metadata.st_flags() & libc::UF_COMPRESSED, 0);
        let allocated = Bytes(metadata.blocks() * 512);
        assert_ne!(allocated, Bytes(0));

        let found = fixture.measure();

        let expected = Reclaimable {
            unmeasured: allocated,
            ..all(0)
        };
        assert_eq!(found.usage.reclaimable(), expected);
        assert_eq!(found.unreadable, 0);
    }

    // macOS runs from a snapshot, which holds all that is in this folder. It is only looked at.
    #[test]
    fn promises_nothing_that_a_snapshot_holds() {
        let fonts = Path::new("/System/Library/Fonts");
        let volume = Volume {
            device: fs::metadata(fonts).unwrap().dev(),
            private_sizes: AskedFor::WithSharedData,
        };
        let hasty = walk_on(volume, fonts, 2).unwrap().usage.reclaimable();
        assert!(hasty.at_least > Bytes(0), "this folder shows nothing");

        let found = walk(fonts, 2, PrivateSizes::Needed).unwrap();

        assert_eq!(found.usage.reclaimable().at_least, Bytes(0));
    }

    // Folders with clones and without take turns, as what one held decides how the next is read.
    #[test]
    fn finds_the_same_whichever_folders_are_asked_for_private_sizes() {
        let fixture = Fixture::new();
        for number in 0..6 {
            let plain = fixture.file(&format!("{number}/plain/file"));
            let copy = fixture.folder(&format!("{number}/clones")).join("copy");
            fs::copy(&plain, &copy).unwrap();
            let beside = fixture.file(&format!("{number}/clones/beside"));
            let later = fixture.file(&format!("{number}/later/file"));
            let forked = fixture.file(&format!("{number}/forked/file"));
            fs::write(forked.join("..namedfork/rsrc"), vec![5; 9000]).unwrap();
            // Until its data is on the disk, a file may have a private size of zero.
            for file in [plain, copy, beside, later, forked] {
                File::open(file).unwrap().sync_all().unwrap();
            }
        }
        let device = fs::metadata(&fixture.cache).unwrap().dev();
        let read_all = |private_sizes: AskedFor| {
            let volume = Volume {
                device,
                private_sizes,
            };
            let mut scanner = Scanner::default();
            let mut folders = vec![fixture.cache.clone()];
            while let Some(folder) = folders.pop() {
                scan(&folder, volume, &mut scanner, &mut folders);
            }
            let usage = scanner.found.usage;
            (usage.reclaimable(), usage.allocated())
        };

        let all = read_all(AskedFor::All);

        // Without the 6 MiB that each pair of clones shares.
        assert_eq!(all.0.at_least, Bytes(18 * MIB));
        assert_eq!(read_all(AskedFor::WithSharedData), all);
        let left_out = read_all(AskedFor::None);
        assert_eq!(left_out.1, all.1);
        assert_ne!(left_out.0, all.0);
    }

    #[test]
    fn measures_several_folders_as_it_measures_each_alone() {
        let fixtures = [1, 2, 3].map(|files| {
            let fixture = Fixture::new();
            (0..files).for_each(|file| drop(fixture.file(&format!("{file}/file"))));
            fixture
        });
        let gone = Fixture::new();
        let targets = [&fixtures[0], &fixtures[1], &gone].map(Fixture::approved);
        drop(gone);
        let meter = MacMeter { threads: 4 };

        let mut sizes = meter.measure_together(targets.to_vec());

        // The last one was never begun, so it is measured when it is asked for.
        for (fixture, size) in fixtures.iter().zip([1, 2, 3]).rev() {
            let found = sizes.finish(&fixture.approved()).unwrap();
            assert_eq!(found.usage.reclaimable(), all(size * MIB));
        }
        let found = sizes.finish(&targets[2]);
        assert_eq!(found.map(|_| ()), Err(PortError::NotFound));
    }

    #[test]
    fn counts_unreadable_folders() {
        let fixture = Fixture::new();
        fixture.file("seen");
        fixture.file("closed/.git/HEAD");
        fixture.file("unsearchable/file");
        set_mode(&fixture.cache.join("closed"), 0o000);
        // Its names can be listed, but nothing about them can be read.
        set_mode(&fixture.cache.join("unsearchable"), 0o600);

        let found = fixture.measure();

        set_mode(&fixture.cache.join("closed"), 0o700);
        set_mode(&fixture.cache.join("unsearchable"), 0o700);
        assert_eq!(found.unreadable, 2);
        assert_eq!(found.usage.reclaimable(), all(MIB));
    }

    #[test]
    fn fails_for_a_target_that_may_not_be_opened() {
        let fixture = Fixture::new();
        let approved = fixture.approved();
        set_mode(&fixture.cache, 0o000);

        let found = MacMeter { threads: 4 }.measure(&approved);

        set_mode(&fixture.cache, 0o700);
        assert_eq!(found.map(|_| ()), Err(PortError::Denied));
    }

    /// A folder chain of about 600 bytes below `top`, and its deepest folder.
    fn chain(top: &Path) -> PathBuf {
        let deep = (0..6).fold(top.to_owned(), |path, _| path.join("d".repeat(100)));
        fs::create_dir_all(&deep).unwrap();
        deep
    }

    #[test]
    fn counts_a_path_too_long_to_open() {
        let fixture = Fixture::new();
        let deep = chain(&fixture.cache);
        let other = fixture.temp.path().join("other");
        fs::create_dir_all(chain(&other).join(".git")).unwrap();
        // Only a move makes a path longer than a path may be.
        rename(&other, &deep.join("moved"));

        let found = fixture.measure();

        // The repository at the bottom was not seen, which `unreadable` tells.
        assert_eq!(found.unreadable, 1);
        assert!(!found.contains_repository);
    }

    fn contains_repository(make: impl FnOnce(&Fixture)) -> bool {
        let fixture = Fixture::new();
        make(&fixture);
        fixture.measure().contains_repository
    }

    #[test]
    fn finds_a_git_folder() {
        assert!(contains_repository(|f| {
            f.folder("checkout/deep/.git");
        }));
        assert!(!contains_repository(|f| {
            f.file("checkout/.gitignore");
            f.file("checkout/git");
        }));
    }

    #[test]
    fn finds_a_worktree_and_a_bare_repository() {
        assert!(contains_repository(|f| {
            f.file("worktree/.git");
        }));
        assert!(contains_repository(|f| {
            f.folder("copy/.GIT");
        }));
        assert!(contains_repository(|f| {
            f.file("bare.git/HEAD");
            f.folder("bare.git/objects");
            f.folder("bare.git/refs");
        }));
        // The target itself.
        assert!(contains_repository(|f| {
            f.file("HEAD");
            f.folder("objects");
            f.folder("refs");
        }));
        assert!(!contains_repository(|f| {
            f.file("HEAD");
            f.folder("objects");
        }));
    }

    #[test]
    fn finds_the_folders_of_other_version_control() {
        for name in [".svn", ".hg", ".jj", ".Svn"] {
            assert!(contains_repository(|f| {
                f.folder(&format!("checkout/deep/{name}"));
            }));
            assert!(!contains_repository(|f| {
                f.file(&format!("checkout/{name}"));
                symlink("/nowhere", f.folder("other").join(name)).unwrap();
            }));
        }
        assert!(!contains_repository(|f| {
            f.folder("checkout/svn");
            f.file("checkout/.hgignore");
        }));
    }

    #[test]
    fn finds_a_target_that_is_itself_a_folder_of_version_control() {
        let fixture = Fixture::new();
        for name in [".git", ".svn", ".hg", ".jj"] {
            let folder = fixture.folder(name);

            assert!(
                walk(&folder, 1, PrivateSizes::Needed)
                    .unwrap()
                    .contains_repository,
                "{name}"
            );
        }
    }

    #[test]
    fn gives_the_same_result_with_1_and_6_threads() {
        let fixture = Fixture::new();
        for n in 0..200 {
            let file = fixture.file(&format!("{}/{}/{n}", n % 7, n % 13));
            if n % 5 == 0 {
                fs::hard_link(&file, fixture.folder("links").join(n.to_string())).unwrap();
            }
            if n % 6 == 0 {
                fs::copy(&file, fixture.folder("clones").join(n.to_string())).unwrap();
            }
        }
        fixture.folder("repo/.git");

        let (one, six) = (fixture.measure_with(1), fixture.measure_with(6));

        assert_eq!(one.usage.reclaimable(), six.usage.reclaimable());
        assert_eq!(one.usage.allocated(), six.usage.allocated());
        assert_eq!(one.unreadable, six.unreadable);
        assert_eq!(one.contains_repository, six.contains_repository);
        assert_eq!(one.usage.allocated(), Bytes(234 * MIB));
    }

    #[expect(clippy::disallowed_methods, reason = "removes files the test made")]
    fn remove_all(files: &[PathBuf]) {
        for file in files {
            fs::remove_file(file).unwrap();
            fs::remove_dir(file.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn survives_files_vanishing_during_the_scan() {
        let fixture = Fixture::new();
        let files: Vec<PathBuf> = (0..3000)
            .map(|n| fixture.folder(&n.to_string()).join("f"))
            .inspect(|file| drop(File::create(file).unwrap()))
            .collect();
        let approved = fixture.approved();

        let remover = thread::spawn(move || remove_all(&files));
        while !remover.is_finished() {
            let found = MacMeter { threads: 4 }.measure(&approved).unwrap();
            assert_eq!(found.unreadable, 0);
        }
        remover.join().unwrap();
    }

    /// A time `days` after 2001-09-09.
    fn day(days: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_000_000_000 + days * 86_400)
    }

    fn set_time(path: &Path, time: SystemTime) {
        File::open(path).unwrap().set_modified(time).unwrap();
    }

    /// Sets the times in the order given. To be called once everything has been made, as
    /// making a file changes the time of its folder.
    fn set_times(fixture: &Fixture, times: &[(&str, u64)]) {
        for &(name, days) in times {
            set_time(&fixture.cache.join(name), day(days));
        }
    }

    #[test]
    fn last_changed_is_the_newest_of_files_and_folders() {
        let fixture = Fixture::new();
        for name in ["a", "b", "c"] {
            fixture.file(name);
        }
        fixture.folder("installed");
        set_times(&fixture, &[("a", 1), ("b", 3), ("c", 2), ("", 0)]);
        set_times(&fixture, &[("installed", 4)]);

        assert_eq!(fixture.measure().last_changed, Some(day(4)));

        set_times(&fixture, &[("b", 5)]);
        assert_eq!(fixture.measure().last_changed, Some(day(5)));
    }

    #[test]
    fn last_changed_sees_a_file_deep_inside() {
        let fixture = Fixture::new();
        fixture.file("one/two/three/deep");
        fixture.folder("repo/.git");
        set_times(&fixture, &[("one/two/three/deep", 9), ("one/two/three", 1)]);
        set_times(&fixture, &[("one/two", 1), ("one", 1), ("repo/.git", 2)]);
        set_times(&fixture, &[("repo", 1), ("", 1)]);

        for threads in [1, 6] {
            assert_eq!(fixture.measure_with(threads).last_changed, Some(day(9)));
        }

        set_times(&fixture, &[("repo/.git", 10)]);
        assert_eq!(fixture.measure().last_changed, Some(day(10)));
    }

    #[test]
    fn last_changed_counts_the_target_itself() {
        let fixture = Fixture::new();
        fixture.file("a");
        set_times(&fixture, &[("a", 1), ("", 2)]);

        assert_eq!(fixture.measure().last_changed, Some(day(2)));
    }

    #[test]
    fn last_changed_gives_a_time_in_the_future_as_it_is() {
        let fixture = Fixture::new();
        fixture.file("a");
        // In the year 2138.
        let future = day(50_000);
        set_time(&fixture.cache.join("a"), future);

        assert_eq!(fixture.measure().last_changed, Some(future));
    }

    /// Sets the time of the link itself, which `File` cannot open.
    fn set_link_time(link: &Path, time: SystemTime) {
        let seconds = time.duration_since(UNIX_EPOCH).unwrap().as_secs();
        let stamp = libc::timespec {
            tv_sec: seconds.try_into().unwrap(),
            tv_nsec: 0,
        };
        let times = [stamp, stamp];
        let path = CString::new(link.as_os_str().to_owned().into_vec()).unwrap();
        let flag = libc::AT_SYMLINK_NOFOLLOW;
        // SAFETY: the path ends in zero, and it and the two times outlive the call.
        let done = unsafe { libc::utimensat(libc::AT_FDCWD, path.as_ptr(), times.as_ptr(), flag) };
        assert_eq!(done, 0);
    }

    #[test]
    fn last_changed_takes_the_time_of_a_link_not_of_what_it_leads_to() {
        let fixture = Fixture::new();
        let outside = fixture.file("../outside/new");
        set_time(&outside, day(20));
        set_time(outside.parent().unwrap(), day(20));
        symlink(&outside, fixture.cache.join("file")).unwrap();
        symlink(outside.parent().unwrap(), fixture.cache.join("folder")).unwrap();
        set_link_time(&fixture.cache.join("file"), day(3));
        set_link_time(&fixture.cache.join("folder"), day(2));
        set_times(&fixture, &[("", 1)]);

        assert_eq!(fixture.measure().last_changed, Some(day(3)));
    }

    #[test]
    fn last_changed_counts_a_folder_that_cannot_be_looked_into() {
        let fixture = Fixture::new();
        fixture.file("unsearchable/file");
        set_times(&fixture, &[("unsearchable/file", 8), ("unsearchable", 6)]);
        set_times(&fixture, &[("", 1)]);
        set_mode(&fixture.cache.join("unsearchable"), 0o600);

        let found = fixture.measure();

        set_mode(&fixture.cache.join("unsearchable"), 0o700);
        assert_eq!(found.unreadable, 1);
        assert_eq!(found.last_changed, Some(day(6)));
    }

    #[test]
    fn says_what_is_wrong_with_the_target() {
        let fixture = Fixture::new();
        let file = fixture.file("file");
        let link = fixture.temp.path().join("link");
        symlink(&fixture.cache, &link).unwrap();
        let missing = fixture.cache.join("missing");

        assert_eq!(fixture.display_size(&missing), Err(PortError::NotFound));
        for not_a_folder in [&file, &link] {
            let answer = fixture.display_size(not_a_folder);
            assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        }
    }
}
