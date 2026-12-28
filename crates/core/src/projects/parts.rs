//! Offers what a tool surely made of a build folder that holds something foreign as well.

use std::path::{Path, PathBuf};

use super::{BuildFolder, Inspected, Repository, approve, measure};
use crate::checks::inside_hold;
use crate::evidence::find_parts;
use crate::guard::{ApprovedPath, Policy};
use crate::ports::{Measurement, Measuring, ReadPorts};
use crate::rule::{ProjectRule, Recipe};
use crate::survey::{Hold, Target};

/// What may take the place of a whole folder.
pub(super) struct Offer {
    rule: ProjectRule,
    foreign: String,
    /// The ones that the guard lets pass, at least one.
    pub parts: Vec<ApprovedPath>,
    recipe: Option<Recipe>,
    hold: Option<Hold>,
}

/// Looks for parts that can go alone in a folder that something foreign keeps from going whole.
/// This is asked before anything is measured, so that nothing is walked through twice.
pub(super) fn find_offer(
    folder: &Path,
    rules: &[ProjectRule],
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Option<Offer> {
    let (foreign, found) = find_parts(rules, folder, read)?;
    let approve = |path: &PathBuf| approve(path, policy, read).ok().flatten();
    let parts: Vec<_> = found.folders.iter().filter_map(approve).collect();
    (!parts.is_empty()).then(|| Offer {
        rule: found.judged.rule.clone(),
        foreign,
        parts,
        recipe: found.judged.recipe.cloned(),
        hold: found.judged.hold,
    })
}

/// The folder at `path` with only the parts of `offer`. What is unclear about a part leaves that
/// part where it is. `None` when no part is left.
pub(super) fn inspect_parts(
    path: &Path,
    offer: Offer,
    sizes: &mut dyn Measuring,
) -> Option<Inspected> {
    let parts = offer.parts.into_iter();
    let parts: Vec<_> = parts.filter_map(|part| size_up(part, sizes)).collect();
    if parts.is_empty() {
        return None;
    }
    let last_changed = parts.iter().filter_map(|(_, found)| found.last_changed);
    let folder = BuildFolder {
        rule: offer.rule,
        path: path.to_owned(),
        last_changed: last_changed.max(),
        targets: parts.into_iter().map(target).collect(),
        foreign: Some(offer.foreign),
        recipe: offer.recipe,
        repository: Repository::Unknown,
        hold: offer.hold,
    };
    // Of each part it was asked already, and what stays may hold anything.
    let inside = None;
    Some(Inspected { folder, inside })
}

/// `None` when the part is gone, could not be measured or holds what forbids removing it.
fn size_up(part: ApprovedPath, sizes: &mut dyn Measuring) -> Option<(ApprovedPath, Measurement)> {
    let (part, found) = measure(part, sizes).ok()??;
    inside_hold(&found).is_none().then_some((part, found))
}

fn target((path, found): (ApprovedPath, Measurement)) -> Target {
    Target {
        path,
        usage: found.usage,
        unreadable: found.unreadable,
    }
}
