//! The questions that decide whether a cache may be removed. The survey asks them, and they
//! are asked again right before a removal.
//!
//! When something is unknown, the answer counts against removal.

use std::path::PathBuf;

use crate::guard::{ApprovedPath, Refusal};
use crate::ports::{Measurement, PortError, ReadPorts};
use crate::rule::{Action, Location, Rule, Verified};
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
    if found.contains_git {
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
        .is_some_and(|check| !read.prechecks.passes(check).unwrap_or(false));
    let pending = rule.evidence.verified == Verified::Pending;
    // Not knowing counts as running.
    let running = read.apps.any_running(&rule.safety.running).unwrap_or(true);
    [
        failed.then_some(Hold::PrecheckFailed),
        pending.then_some(Hold::NotVerified),
        running.then_some(Hold::AppRunning),
    ]
    .into_iter()
    .flatten()
}

/// Whether a running program works from inside one of the folders.
pub(crate) fn use_hold(folders: &[PathBuf], read: &ReadPorts<'_>) -> Option<Hold> {
    if folders.is_empty() {
        return None;
    }
    // Not knowing counts as in use.
    let in_use = read.apps.any_running_from(folders).unwrap_or(true);
    in_use.then_some(Hold::InUse)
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
