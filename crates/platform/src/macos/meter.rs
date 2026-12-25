//! Adds up what a folder holds, reading its folders in parallel.

use std::fs::{File, OpenOptions};
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use desilt_core::guard::ApprovedPath;
use desilt_core::ports::{DisplaySize, Measurement, PortError, UsageMeter};

use super::bulk::{Entry, EntryKind, read_folder};
use super::port_error;

/// More threads than this gain little, as they all wait for the same disk.
const MOST_THREADS: usize = 6;

/// Measures with this many threads.
pub struct MacMeter {
    pub threads: usize,
}

impl Default for MacMeter {
    fn default() -> Self {
        let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
        MacMeter {
            threads: cores.min(MOST_THREADS),
        }
    }
}

impl UsageMeter for MacMeter {
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        walk(target.as_path(), self.threads)
    }

    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError> {
        walk(dir, self.threads).map(|found| DisplaySize {
            size: found.usage.allocated(),
            unreadable: found.unreadable,
        })
    }
}

/// What one thread needs to read folders, and what it has found so far.
#[derive(Default)]
struct Scanner {
    buffer: Vec<u8>,
    entries: Vec<Entry>,
    found: Measurement,
}

/// Looks at everything below `target`, staying on its volume and following no links.
fn walk(target: &Path, threads: usize) -> Result<Measurement, PortError> {
    let device = open_folder(target)
        .and_then(|folder| folder.metadata())
        .map_err(port_error)?
        .dev();
    let visit = |folder: &Path, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>| {
        scan(folder, device, scanner, subfolders);
    };
    let scanners = crawl(target.to_path_buf(), threads, visit)?;
    let mut total = Measurement {
        contains_git: target
            .file_name()
            .is_some_and(|name| is_named(name, ".git")),
        ..Measurement::default()
    };
    for Scanner { found, .. } in scanners {
        total.usage.merge(&found.usage);
        total.unreadable += found.unreadable;
        total.contains_git |= found.contains_git;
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

fn scan(folder: &Path, device: u64, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>) {
    match list(folder, device, scanner) {
        Ok(()) => take_in(folder, scanner, subfolders),
        // It vanished since its name was read, so there is nothing left to count.
        Err(PortError::NotFound) if !reads_as_resource_fork(folder) => {}
        Err(_) => scanner.found.unreadable += 1,
    }
}

/// macOS reads a path ending in `..namedfork/rsrc` as the resource fork of what comes before,
/// so a real folder of that name is "not found" although it is there.
/// Test: counts_a_folder_that_the_system_takes_for_a_resource_fork.
fn reads_as_resource_fork(path: &Path) -> bool {
    path.components()
        .any(|part| is_named(part.as_os_str(), "..namedfork"))
}

fn list(path: &Path, device: u64, scanner: &mut Scanner) -> Result<(), PortError> {
    let folder = open_folder(path).map_err(port_error)?;
    // The opened folder tells the truth: the entry of a mount point has the device below it.
    if folder.metadata().map_err(port_error)?.dev() != device {
        return Err(PortError::Other("on another volume".to_owned()));
    }
    read_folder(&folder, &mut scanner.buffer, &mut scanner.entries)
}

fn take_in(folder: &Path, scanner: &mut Scanner, subfolders: &mut Vec<PathBuf>) {
    let Scanner { entries, found, .. } = scanner;
    found.contains_git |= is_repository(entries);
    for entry in entries.drain(..) {
        match entry.kind {
            EntryKind::Folder => subfolders.push(folder.join(entry.name)),
            EntryKind::File => {
                if let Some(record) = entry.record {
                    found.usage.add(&record);
                }
            }
            EntryKind::Unreadable => found.unreadable += 1,
        }
    }
}

/// Whether a folder with these entries is, or holds, a Git repository. The names are compared
/// without case, as the usual volume of a Mac does.
fn is_repository(entries: &[Entry]) -> bool {
    let holds = |wanted: &str| entries.iter().any(|entry| is_named(&entry.name, wanted));
    // `.git` is a folder, or a file in a worktree or submodule. A bare repository has none.
    holds(".git") || ["HEAD", "objects", "refs"].into_iter().all(holds)
}

fn is_named(name: &std::ffi::OsStr, wanted: &str) -> bool {
    name.eq_ignore_ascii_case(wanted)
}

/// Calls `visit` for `start` and for every folder it reports, on up to `threads` threads,
/// and returns what each thread gathered.
fn crawl<W: Default + Send>(
    start: PathBuf,
    threads: usize,
    visit: impl Fn(&Path, &mut W, &mut Vec<PathBuf>) + Sync,
) -> Result<Vec<W>, PortError> {
    let queue = Queue::new(start);
    thread::scope(|scope| {
        let work = || queue.work(&visit);
        let start_one = |_| thread::Builder::new().spawn_scoped(scope, work);
        // A thread that cannot be started costs speed only, as this one works as well.
        let others: Vec<_> = (1..threads).map(start_one).filter_map(Result::ok).collect();
        let mut gathered = vec![work()];
        let joined: Vec<_> = others.into_iter().map(|other| other.join()).collect();
        for worker in joined {
            // What it had found is gone, so the sum would be too small.
            let lost = |_| PortError::Other("a scanning thread failed".to_owned());
            gathered.push(worker.map_err(lost)?);
        }
        Ok(gathered)
    })
}

/// The folders still to visit, shared by the threads.
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    folders: Vec<PathBuf>,
    /// How many folders are being visited, each of which may add more.
    busy: usize,
    /// A thread panicked, so the result is lost and the others may stop.
    lost: bool,
}

impl Queue {
    fn new(start: PathBuf) -> Queue {
        let state = State {
            folders: vec![start],
            busy: 0,
            lost: false,
        };
        Queue {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }
    }

    // A poisoned lock still guards a sound state: nothing under it can stop half way.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work<W: Default>(&self, visit: &impl Fn(&Path, &mut W, &mut Vec<PathBuf>)) -> W {
        let mut gathered = W::default();
        while let Some(mut job) = self.take() {
            visit(&job.folder, &mut gathered, &mut job.found);
        }
        gathered
    }

    /// The next folder to visit, waiting for one while others may still add some.
    fn take(&self) -> Option<Job<'_>> {
        let nothing_yet =
            |state: &mut State| state.folders.is_empty() && state.busy > 0 && !state.lost;
        let waited = self.changed.wait_while(self.lock(), nothing_yet);
        let mut state = waited.unwrap_or_else(PoisonError::into_inner);
        if state.lost {
            return None;
        }
        let folder = state.folders.pop()?;
        state.busy += 1;
        Some(Job {
            queue: self,
            folder,
            found: Vec::new(),
        })
    }
}

/// A folder being visited. Dropping it, also while panicking, lets the other threads go on.
struct Job<'a> {
    queue: &'a Queue,
    folder: PathBuf,
    found: Vec<PathBuf>,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.lock();
        state.folders.append(&mut self.found);
        state.busy -= 1;
        state.lost |= thread::panicking();
        self.queue.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::fs::{self, File, Permissions};
    use std::os::macos::fs::MetadataExt as _;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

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
        assert!(!found.contains_git);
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
        assert!(!found.contains_git);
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
        assert!(!found.contains_git);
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
        assert!(!found.contains_git);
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
        assert!(!found.contains_git);
    }

    fn contains_git(make: impl FnOnce(&Fixture)) -> bool {
        let fixture = Fixture::new();
        make(&fixture);
        fixture.measure().contains_git
    }

    #[test]
    fn finds_a_git_folder() {
        assert!(contains_git(|f| {
            f.folder("checkout/deep/.git");
        }));
        assert!(!contains_git(|f| {
            f.file("checkout/.gitignore");
            f.file("checkout/git");
        }));
    }

    #[test]
    fn finds_a_worktree_and_a_bare_repository() {
        assert!(contains_git(|f| {
            f.file("worktree/.git");
        }));
        assert!(contains_git(|f| {
            f.folder("copy/.GIT");
        }));
        assert!(contains_git(|f| {
            f.file("bare.git/HEAD");
            f.folder("bare.git/objects");
            f.folder("bare.git/refs");
        }));
        // The target itself.
        assert!(contains_git(|f| {
            f.file("HEAD");
            f.folder("objects");
            f.folder("refs");
        }));
        assert!(!contains_git(|f| {
            f.file("HEAD");
            f.folder("objects");
        }));
    }

    #[test]
    fn finds_a_target_that_is_itself_a_git_folder() {
        let fixture = Fixture::new();
        let git = fixture.folder(".git");

        assert!(walk(&git, 1).unwrap().contains_git);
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
        assert_eq!(one.contains_git, six.contains_git);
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

    #[test]
    fn a_panicking_worker_is_an_error_and_leaves_no_one_waiting() {
        let caller = thread::current().id();
        let both = Barrier::new(2);
        let visited = AtomicUsize::new(0);

        let visit = |folder: &Path, _: &mut (), found: &mut Vec<PathBuf>| {
            if folder == Path::new("root") {
                found.extend(["a", "b"].map(PathBuf::from));
                return;
            }
            visited.fetch_add(1, Ordering::Relaxed);
            // Each of the two threads holds one folder here.
            both.wait();
            assert!(thread::current().id() == caller, "the worker fails");
        };
        let answer = crawl(PathBuf::from("root"), 2, visit);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        assert_eq!(visited.load(Ordering::Relaxed), 2);
    }
}
