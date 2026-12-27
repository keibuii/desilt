//! What the folders above a project say about who filled a build folder in it.
//!
//! A workspace has one lockfile, at its top. A project that became a part of one may still have
//! the lockfile and the mark of the tool that it had before, so the names in it and around the
//! build folder do not tell.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{Judged, makes, may_have};
use crate::ports::{Named, PortError, ReadPorts};
use crate::rule::Recipe;
use crate::survey::Hold;

/// Looks into the folders above projects, and into each only once, however many projects of a
/// repository lie below it.
pub(crate) struct Above<'a> {
    read: &'a ReadPorts<'a>,
    listings: HashMap<PathBuf, Result<Vec<Named>, PortError>>,
}

impl<'a> Above<'a> {
    pub fn new(read: &'a ReadPorts<'a>) -> Above<'a> {
        Above {
            read,
            listings: HashMap::new(),
        }
    }

    /// Why `folder` may not be removed although its names say that it can be made again: above its
    /// project, up to the top of its repository, is the record of a way with another command. A
    /// mark there says nothing about this folder, so none is asked for. Neither is it asked
    /// whether that way was tried.
    pub fn hold(&mut self, judged: &Judged<'_>, folder: &Path, repository: &Path) -> Option<Hold> {
        let records = other_records(judged, folder);
        if records.is_empty() {
            return None;
        }
        let project_and_folder = 2;
        let above = folder.ancestors().skip(project_and_folder);
        for dir in above.take_while(|dir| dir.starts_with(repository)) {
            match self.names_in(dir) {
                Err(error) => return Some(Hold::Unreadable(error.clone())),
                Ok(names) if records.iter().any(|record| may_have(record, names)) => {
                    return Some(Hold::SeveralRecords);
                }
                Ok(_) => {}
            }
        }
        None
    }

    fn names_in(&mut self, dir: &Path) -> &Result<Vec<Named>, PortError> {
        let list = || self.read.projects.entries(dir);
        self.listings.entry(dir.to_owned()).or_insert_with(list)
    }
}

/// The files that would say to make `folder` with another command than the one that counts.
fn other_records<'r>(judged: &Judged<'r>, folder: &Path) -> Vec<&'r str> {
    let command = judged.recipe.map(|recipe| &recipe.command);
    let is_other = |way: &&Recipe| makes(way, folder) && Some(&way.command) != command;
    let others = judged.rule.again.iter().filter(is_other);
    others.filter_map(|way| way.file.as_deref()).collect()
}
