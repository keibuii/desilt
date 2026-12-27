//! The questions that decide whether a cache or a build folder may be removed. The survey asks
//! them, and they are asked again right before a removal.
//!
//! When something is unknown, the answer counts against removal.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::guard::{ApprovedPath, Refusal};
use crate::ports::{Measurement, PortError, ReadPorts};
use crate::rule::{Action, Location, ProjectRule, Rule, Verified};
use crate::survey::Hold;

/// What is inside the folder, unless cleaning keeps a part of it.
pub(crate) fn measure(
    rule: &Rule,
    path: &ApprovedPath,
    read: &ReadPorts<'_>,
) -> Result<Measurement, PortError> {
    // Cleaning keeps part of the folder, so its size would promise too much.
    if let Action::Command { partial: true, .. } = rule.action {
        return Ok(Measurement::default());
    }
    read.meter.measure(path)
}

/// Whether what is inside a folder can forbid removing it. Only a trash rule that does not
/// allow repositories is held, as anything else removes them knowingly or leaves them to its
/// tool.
pub(crate) fn holds_by_content(rule: &Rule) -> bool {
    rule.action == Action::Trash && rule.safety.allow_git.is_none()
}

/// Why what is inside a folder forbids removing it.
pub(crate) fn content_hold(rule: &Rule, found: &Measurement) -> Option<Hold> {
    if !holds_by_content(rule) {
        return None;
    }
    inside_hold(found)
}

/// Why what is inside forbids removing a folder that should hold no repository.
pub(crate) fn inside_hold(found: &Measurement) -> Option<Hold> {
    if found.contains_repository {
        return Some(Hold::Refused(Refusal::ContainsRepository));
    }
    // A repository could be in the part nobody saw.
    (found.unreadable > 0).then_some(Hold::Unreadable(PortError::Denied))
}

/// The reasons that do not depend on any one path, the one to report first.
pub(crate) fn rule_holds(rule: &Rule, read: &ReadPorts<'_>) -> impl Iterator<Item = Hold> {
    let failed = rule
        .safety
        .precheck
        .filter(|check| !read.prechecks.passes(*check).unwrap_or(false));
    let pending = rule.evidence.verified == Verified::Pending;
    let running = read.apps.any_running(&rule.safety.running);
    [
        failed.map(Hold::PrecheckFailed),
        pending.then_some(Hold::NotVerified),
        hold_if(running, Hold::AppRunning),
    ]
    .into_iter()
    .flatten()
}

/// Whether a running program works from inside one of the folders.
pub(crate) fn use_hold(folders: &[PathBuf], read: &ReadPorts<'_>) -> Option<Hold> {
    if folders.is_empty() {
        return None;
    }
    hold_if(read.apps.any_running_from(folders), Hold::InUse)
}

/// `hold` when a program was seen. Not knowing holds as well, with a reason that claims no
/// program.
fn hold_if(seen: Result<bool, PortError>, hold: Hold) -> Option<Hold> {
    match seen {
        Ok(is_seen) => is_seen.then_some(hold),
        Err(error) => Some(Hold::UseUnknown(error)),
    }
}

/// Whether Git sees something in one of the build folders, which lie in `repository`.
pub(crate) fn git_hold(
    repository: &Path,
    folders: &[PathBuf],
    read: &ReadPorts<'_>,
) -> Option<Hold> {
    match read.git.sees_any(repository, folders) {
        Ok(false) => None,
        Ok(true) => Some(Hold::SeenByGit),
        Err(error) => Some(Hold::GitUnknown(error)),
    }
}

/// The project of a build folder, where a program that works on what it is built from would be:
/// the repository around it, or else the folder it is in.
///
/// Where the rule asks for the name of that folder, it is a part of the project that the tool
/// knows by this name, and the tool works in the folder above. sbt does so with `project/target`.
/// The name is enough: `build.properties` need not be there for sbt to build in `project`. Taking
/// too large a folder for the project only holds what could have gone.
pub(crate) fn project_of<'p>(
    rule: &ProjectRule,
    folder: &'p Path,
    repository: Option<&'p Path>,
) -> &'p Path {
    let signs = || rule.folder.beside.iter().flatten();
    let is_a_part = |around: &&Path| {
        let mut parts = signs().filter_map(|sign| sign.within.as_deref());
        parts.any(|part| around.file_name() == Some(OsStr::new(part)))
    };
    let mut around = folder.ancestors().skip(1).skip_while(is_a_part);
    repository.or_else(|| around.next()).unwrap_or(folder)
}

/// Whether one of these programs works in the project of a build folder.
pub(crate) fn project_hold(
    programs: &[String],
    project: &Path,
    read: &ReadPorts<'_>,
) -> Option<Hold> {
    let works_there = read.apps.any_working_in(programs, project);
    hold_if(works_there, Hold::ProjectInUse)
}

/// Why a cache that could not be located is held.
pub(crate) fn locate_hold(location: &Location, error: PortError) -> Hold {
    match error {
        PortError::ToolMissing(tool) => Hold::ToolMissing(tool),
        PortError::NotFound | PortError::Denied | PortError::TimedOut(_) | PortError::Other(_) => {
            match location {
                Location::Ask { command, .. } => Hold::ToolFailed(command.program.clone(), error),
                Location::Paths(_) => Hold::Unreadable(error),
            }
        }
    }
}
