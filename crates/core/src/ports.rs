//! What the use cases need from the system. `platform` implements these, tests fake them.
//!
//! The ports come in two bundles: [`ReadPorts`] cannot change anything, and [`WritePorts`] is
//! only handed to [`crate::clean::execute`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::clean::Outcome;
use crate::guard::{ApprovedPath, ClearedFolder, ClearedPath, PathFacts};
use crate::plan::Step;
use crate::rule::{FolderSigns, Location, OwnerCommand, Precheck};
use crate::usage::{Bytes, Usage};

/// Why a port could not answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PortError {
    #[error("not found")]
    NotFound,
    #[error("permission denied")]
    Denied,
    #[error("`{0}` is not installed")]
    ToolMissing(String),
    #[error("`{0}` did not finish in time")]
    TimedOut(String),
    #[error("{0}")]
    Other(String),
}

/// What was found inside a folder.
#[derive(Debug, Clone, Default)]
pub struct Measurement {
    pub usage: Usage,
    /// How many entries inside could not be read, and so are not counted.
    pub unreadable: u64,
    /// Whether a repository or a checkout was seen inside: of Git, Subversion, Mercurial or
    /// Jujutsu.
    pub contains_repository: bool,
    /// The newest time at which the folder itself, or a file or folder inside, was changed, as
    /// the disk says it. `None` when nothing said a time. Folders count, as tools such as pnpm
    /// and uv copy files with the old times they had. It can be older than the truth when
    /// something inside could not be read, and it leaves out other volumes. Only to be shown to
    /// the user: it must decide nothing about what may be removed.
    pub last_changed: Option<SystemTime>,
}

/// The size of a folder that is only shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplaySize {
    pub size: Bytes,
    /// How many entries inside could not be read, and so are not counted.
    pub unreadable: u64,
}

/// One thing directly in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: OsString,
    pub kind: NamedKind,
}

/// What a [`Named`] is, itself and not what it leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKind {
    File,
    Folder,
    /// A link, a socket or anything else that is neither.
    Other,
}

/// The folders that a search came upon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFolders {
    /// Sorted.
    pub folders: Vec<PathBuf>,
    /// How many folders on the way could not be looked into.
    pub unreadable: u64,
}

/// Reads what is at a path.
pub trait PathInspector {
    /// What the path itself leads to.
    fn facts(&self, path: &Path) -> Result<PathFacts, PortError>;
    /// The direct subfolders of a folder. Symlinks and files are left out, so that sizing
    /// them never follows a link. A `dir` that is itself a symlink has none.
    fn children(&self, dir: &Path) -> Result<Vec<PathBuf>, PortError>;
}

/// Finds where a cache is.
pub trait CacheLocator {
    /// The folders of the cache. Empty when it is not on this Mac.
    fn locate(&self, location: &Location) -> Result<Vec<PathBuf>, PortError>;
}

/// Looks for build folders in projects.
pub trait ProjectFinder {
    /// Every folder below `root` that one of `signs` is about, none inside another. Where signs
    /// ask for nothing beside a folder, it also has to hold one of their marks.
    fn find(&self, root: &Path, signs: &[FolderSigns]) -> Result<FoundFolders, PortError>;
    /// What is directly in `dir`, in no promised order. Fails when `dir` is a link or no folder.
    fn entries(&self, dir: &Path) -> Result<Vec<Named>, PortError>;
}

/// Folders to ask Git about, and the repository they lie in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InRepository {
    pub repository: PathBuf,
    pub folders: Vec<PathBuf>,
}

/// Asks Git about folders.
pub trait Git {
    /// The nearest folder around `folder` that holds a `.git`, whatever kind that is.
    fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError>;
    /// Whether Git sees a file in any of `folders`, which lie in `repository`: one that it
    /// tracks (in its index), or one that it does not ignore. All of them must be spelled as
    /// the disk has them, with no link on the way, or this is an error.
    fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError>;
    /// The answer of [`Git::sees_any`] to each of `questions`, in their order, asking several at
    /// the same time where that is faster.
    fn sees_any_of_each(&self, questions: &[InRepository]) -> Vec<Result<bool, PortError>> {
        let ask = |asked: &InRepository| self.sees_any(&asked.repository, &asked.folders);
        questions.iter().map(ask).collect()
    }
}

/// What [`UsageMeter::measure_together`] has begun.
pub trait Measuring {
    /// What [`UsageMeter::measure`] says about one of the folders, once that is known. Each
    /// folder is asked for once.
    fn finish(&mut self, target: &ApprovedPath) -> Result<Measurement, PortError>;
}

/// Begins nothing ahead: each folder is measured when it is asked for.
struct OneByOne<'a, M: ?Sized>(&'a M);

impl<M: UsageMeter + ?Sized> Measuring for OneByOne<'_, M> {
    fn finish(&mut self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        self.0.measure(target)
    }
}

/// Adds up sizes.
pub trait UsageMeter {
    /// Looks at everything inside an approved path. [`PortError::NotFound`] means the path
    /// itself is gone: the survey then leaves it out, and cleaning skips its step.
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError>;
    /// Measures each of `targets`, several at the same time where that is faster.
    fn measure_together<'a>(&'a self, _targets: Vec<ApprovedPath>) -> Box<dyn Measuring + 'a> {
        Box::new(OneByOne(self))
    }
    /// The size of any folder, to show it and for nothing else.
    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError>;
}

/// Sees which applications run.
pub trait RunningApps {
    /// Whether any of these `.app` bundles or executables is running.
    fn any_running(&self, names: &[String]) -> Result<bool, PortError>;
    /// Whether a running program other than this one works from inside any of these folders:
    /// its file lies there, or it was run by a path or given an argument that leads there, also
    /// from its current folder.
    fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError>;
    /// Whether a running program other than this one, with one of these names, works in
    /// `project`: its current folder lies there, or one of its arguments leads there, also from
    /// its current folder.
    fn any_working_in(&self, names: &[String], project: &Path) -> Result<bool, PortError>;
}

/// Reads the state of the disk.
pub trait DiskSpace {
    /// The free space.
    fn available(&self) -> Result<Bytes, PortError>;
    /// Whether local snapshots may be holding removed data.
    fn has_snapshots(&self) -> Result<bool, PortError>;
}

/// Runs the checks that rules name.
pub trait Prechecks {
    /// Whether the check allows cleaning.
    fn passes(&self, precheck: Precheck) -> Result<bool, PortError>;
}

/// Removes what is in a cache folder, or a whole build folder. Each call uses up one clearance.
///
/// The two kinds of clearance do not stand for each other:
///
/// ```compile_fail
/// use desilt_core::guard::{ClearedFolder, ClearedPath};
/// use desilt_core::ports::Remover;
/// fn remove(remover: &dyn Remover, cache: ClearedPath, build: ClearedFolder) {
///     let _ = remover.trash_contents(build);
/// }
/// ```
///
/// ```compile_fail
/// use desilt_core::guard::{ClearedFolder, ClearedPath};
/// use desilt_core::ports::Remover;
/// fn remove(remover: &dyn Remover, cache: ClearedPath, build: ClearedFolder) {
///     let _ = remover.trash_folder(cache);
/// }
/// ```
///
/// ```
/// use desilt_core::guard::{ClearedFolder, ClearedPath};
/// use desilt_core::ports::Remover;
/// fn remove(remover: &dyn Remover, cache: ClearedPath, build: ClearedFolder) {
///     let _ = remover.trash_contents(cache);
///     let _ = remover.trash_folder(build);
/// }
/// ```
pub trait Remover {
    /// Moves what is in a cache folder to the Trash. The folder itself stays.
    fn trash_contents(&self, target: ClearedPath) -> Result<(), PortError>;
    /// Deletes what is in a cache folder for good. The folder itself stays.
    fn delete_contents(&self, target: ClearedPath) -> Result<(), PortError>;
    /// Moves a build folder itself to the Trash, as one item. Returns where it lies now: many can
    /// have the same name, and macOS gives one another when it is taken. `None` when the system
    /// does not say, which is no failure.
    fn trash_folder(&self, target: ClearedFolder) -> Result<Option<PathBuf>, PortError>;
    /// Deletes a build folder for good, with all that it holds.
    fn delete_folder(&self, target: ClearedFolder) -> Result<(), PortError>;
}

/// Lets a tool clean its own cache.
pub trait ToolRunner {
    /// Runs the command, which cleans the folder of `target`.
    fn run(&self, command: &OwnerCommand, target: ClearedPath) -> Result<(), PortError>;
}

/// Keeps the log of removals.
pub trait Journal {
    /// Writes down what is about to be removed. Nothing is removed when this fails.
    fn started(&self, step: &Step) -> Result<(), PortError>;
    /// Writes down how it ended. A failure here cannot undo anything, so none is returned.
    fn finished(&self, outcome: &Outcome);
}

/// Every port that changes the disk.
pub struct WritePorts<'a> {
    pub remover: &'a dyn Remover,
    pub tools: &'a dyn ToolRunner,
    pub journal: &'a dyn Journal,
}

/// Every port that only reads. `scan` and `--dry-run` get nothing else, so they have no way to
/// remove anything:
///
/// ```compile_fail
/// use desilt_core::guard::ClearedPath;
/// use desilt_core::ports::{ReadPorts, Remover};
/// fn remove(ports: &ReadPorts<'_>, cleared: ClearedPath) {
///     let _ = ports.remover.delete_contents(cleared);
/// }
/// ```
///
/// Only the type of the ports differs from this, which compiles:
///
/// ```
/// use desilt_core::guard::ClearedPath;
/// use desilt_core::ports::{Remover, WritePorts};
/// fn remove(ports: &WritePorts<'_>, cleared: ClearedPath) {
///     let _ = ports.remover.delete_contents(cleared);
/// }
/// ```
#[derive(Clone, Copy)]
pub struct ReadPorts<'a> {
    pub paths: &'a dyn PathInspector,
    pub locator: &'a dyn CacheLocator,
    pub projects: &'a dyn ProjectFinder,
    pub meter: &'a dyn UsageMeter,
    pub apps: &'a dyn RunningApps,
    pub space: &'a dyn DiskSpace,
    pub prechecks: &'a dyn Prechecks,
    pub git: &'a dyn Git,
}

#[cfg(test)]
mod tests {
    use super::PortError;

    // Said of a tool that was cleaning, too, which was asked nothing.
    #[test]
    fn says_that_a_tool_did_not_finish_in_time() {
        let error = PortError::TimedOut("uv".to_owned());

        assert_eq!(error.to_string(), "`uv` did not finish in time");
    }
}
