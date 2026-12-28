//! Judges which parts of a build folder may go alone, when something foreign in it keeps the
//! folder as a whole.

use std::path::{Path, PathBuf};
use std::slice;

use super::{
    Beside, Judged, Proof, confirm, holds_a_mark, is_among, is_called, judge, look_beside,
    was_tried, weigh_recipes,
};
use crate::guard::Refusal;
use crate::ports::{NamedKind, PortError, ReadPorts};
use crate::rule::{PartSigns, ProjectRule, Recipe};
use crate::survey::Hold;

/// The parts of one build folder that its tool surely made.
pub(crate) struct Parts<'r> {
    /// What the names in and around the folder say about these parts. All else in it stays, so
    /// nothing in it is foreign to them.
    pub judged: Judged<'r>,
    /// At least one, in the order of their names.
    pub folders: Vec<PathBuf>,
}

/// What is foreign in `folder`, and the parts of it that can go all the same. `None` when it can go
/// whole, or not even in part. Nothing is asked unless one of the rules that know the name of the
/// folder knows parts.
pub(crate) fn find_parts<'r>(
    rules: &'r [ProjectRule],
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Option<(String, Parts<'r>)> {
    let name = folder.file_name()?;
    let knows_parts = |rule: &ProjectRule| rule.parts.is_some() && is_called(&rule.folder, name);
    if !rules.iter().any(knows_parts) {
        return None;
    }
    let Judged { rule, hold, .. } = judge(rules, folder, read)?;
    let Some(Hold::Foreign(foreign)) = hold else {
        return None;
    };
    // An error leaves the folder held, for what is foreign in it.
    let parts = judge_parts(rule, folder, read).ok()??;
    Some((foreign, parts))
}

/// `None` when `rule` is not about `folder` or knows no parts, or when none is there.
///
/// A folder in it that cannot be looked into is an error: it could be anybody's.
fn judge_parts<'r>(
    rule: &'r ProjectRule,
    folder: &Path,
    read: &ReadPorts<'_>,
) -> Result<Option<Parts<'r>>, PortError> {
    let Some(signs) = &rule.parts else {
        return Ok(None);
    };
    let Some(Beside { about, listing }) = look_beside(slice::from_ref(rule), folder, read) else {
        return Ok(None);
    };
    let beside = listing?;
    let inside = read.projects.entries(folder)?;
    if about.is_empty() || !holds_a_mark(&rule.folder, &inside) {
        return Ok(None);
    }
    let mut folders = Vec::new();
    for entry in inside.iter().filter(|one| one.kind == NamedKind::Folder) {
        let part = folder.join(&entry.name);
        if is_part(signs, &part, read)? {
            folders.push(part);
        }
    }
    folders.sort();
    let mut judged = weigh_recipes(rule, folder, &beside, &inside);
    if judged.hold.is_none() && !was_tried(&signs.evidence) {
        judged.hold = Some(Hold::NotVerified);
    }
    Ok((!folders.is_empty()).then_some(Parts { judged, folders }))
}

/// Asks for all evidence about one part of a build folder anew, as [`prove`](super::prove) does
/// about a whole one: that the tool surely made this part, and everything about the folder around
/// it. Whether something foreign is still beside the part does not matter, as that stays.
pub(crate) fn prove_part(
    rule: &ProjectRule,
    shown: &Recipe,
    part: &Path,
    read: &ReadPorts<'_>,
) -> Result<Proof, Hold> {
    let changed = || Hold::Refused(Refusal::ChangedSinceScan);
    let folder = part.parent().ok_or_else(changed)?;
    let found = judge_parts(rule, folder, read).map_err(Hold::Unreadable)?;
    let is_there = |found: &Parts<'_>| found.folders.iter().any(|one| one == part);
    let found = found.filter(is_there).ok_or_else(changed)?;
    confirm(found.judged, shown, folder, read)?;
    Ok(Proof {
        folder: part.to_owned(),
    })
}

/// Whether the folder directly holds something that only its tool puts there.
fn is_part(signs: &PartSigns, part: &Path, read: &ReadPorts<'_>) -> Result<bool, PortError> {
    let inside = read.projects.entries(part)?;
    Ok(signs.with.iter().any(|sign| is_among(sign, &inside)))
}
