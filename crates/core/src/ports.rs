//! What the use cases need from the system. `platform` implements these, tests fake them.
//!
//! Every port here only reads.

use std::path::{Path, PathBuf};

use crate::guard::{ApprovedPath, PathFacts};
use crate::rule::{Location, Precheck};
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
    #[error("`{0}` did not answer in time")]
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
    /// Whether a Git repository was seen inside.
    pub contains_git: bool,
}

/// The size of a folder that is only shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplaySize {
    pub size: Bytes,
    /// How many entries inside could not be read, and so are not counted.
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
    /// What [`CacheLocator::locate`] answers for each location, in their order and one answer
    /// for each. An implementation may look for several at the same time.
    fn locate_all(&self, locations: &[&Location]) -> Vec<Result<Vec<PathBuf>, PortError>> {
        locations
            .iter()
            .map(|location| self.locate(location))
            .collect()
    }
}

/// Adds up sizes.
pub trait UsageMeter {
    /// Looks at everything inside an approved path. [`PortError::NotFound`] means the path
    /// itself is gone, and the survey then leaves it out.
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError>;
    /// The size of any folder, to show it and for nothing else.
    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError>;
}

/// Sees which applications run.
pub trait RunningApps {
    /// Whether any of these `.app` bundles or executables is running.
    fn any_running(&self, names: &[String]) -> Result<bool, PortError>;
    /// Whether a running program other than this one works from inside any of these folders:
    /// its file lies there, it was run by a path that leads there, or one of its arguments
    /// names the folder.
    fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError>;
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

/// Every port that only reads.
#[derive(Clone, Copy)]
pub struct ReadPorts<'a> {
    pub paths: &'a dyn PathInspector,
    pub locator: &'a dyn CacheLocator,
    pub meter: &'a dyn UsageMeter,
    pub apps: &'a dyn RunningApps,
    pub space: &'a dyn DiskSpace,
    pub prechecks: &'a dyn Prechecks,
}
