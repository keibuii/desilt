//! Searches the folders that the user named for their projects.

use std::path::{Path, PathBuf};

use super::RootProblem;
use crate::evidence::is_build_folder;
use crate::guard::{Policy, is_below_home};
use crate::ports::{FoundFolders, PortError, ReadPorts};
use crate::rule::{FolderSigns, ProjectRule};

/// Everything found in the project roots of `policy`, which have to have passed
/// [`check_project_root`](crate::guard::check_project_root). The error names the first one that
/// cannot be searched.
pub(super) fn search(
    rules: &[ProjectRule],
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Result<FoundFolders, (PathBuf, RootProblem)> {
    let signs: Vec<FolderSigns> = rules.iter().map(|rule| rule.folder.clone()).collect();
    let mut total = FoundFolders::default();
    for root in outermost(&policy.project_roots) {
        let fail = |problem| (root.to_owned(), problem);
        let unreadable = |error| fail(RootProblem::Unreadable(error));
        if is_in_build_folder(rules, root, policy, read).map_err(unreadable)? {
            return Err(fail(RootProblem::InBuildFolder));
        }
        let found = read.projects.find(root, &signs).map_err(unreadable)?;
        total.folders.extend(found.folders);
        total.unreadable = total.unreadable.saturating_add(found.unreadable);
    }
    Ok(total)
}

/// The roots that lie in no other one, each once, so that nothing is found twice.
fn outermost(roots: &[PathBuf]) -> Vec<&Path> {
    let mut kept: Vec<&Path> = Vec::new();
    for root in roots {
        if kept.iter().any(|other| root.starts_with(other)) {
            continue;
        }
        kept.retain(|other| !other.starts_with(root));
        kept.push(root);
    }
    kept
}

/// Whether `root`, or a folder around it below home, is itself a build folder. What is in there
/// belongs to the tool, so nothing in it is a project.
fn is_in_build_folder(
    rules: &[ProjectRule],
    root: &Path,
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Result<bool, PortError> {
    let around = root.ancestors();
    for folder in around.take_while(|folder| is_below_home(folder, &policy.home)) {
        if is_build_folder(rules, folder, read)? {
            return Ok(true);
        }
    }
    Ok(false)
}
