//! What a search in the folders of the user's projects finds: the build folders there, and
//! whether each may be selected.
//!
//! One missing, unclear or unreadable piece of evidence holds a folder. The first reason is
//! reported, and what is held is asked nothing further: the guard, the size, the names in and
//! around the folder, those above its project, Git, the running programs. Only what the measuring
//! saw inside is told last, when nothing else holds the folder.
//!
//! Something foreign in a folder keeps it from going whole. Where the rule can tell what the tool
//! surely made in it, those parts are offered instead, and only they are measured. Git and the
//! programs are still asked about the whole folder.

mod parts;
mod roots;

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::slice;
use std::time::SystemTime;

use self::parts::{Offer, find_offer, inspect_parts};
use crate::checks::{git_answer, inside_hold, project_hold, project_of, use_hold};
use crate::evidence::{Above, Judged, judge, rule_about};
use crate::guard::{ApprovedPath, Policy, approve_build_folder};
use crate::ports::{InRepository, Measurement, Measuring, PortError, ReadPorts};
use crate::rule::{ProjectRule, Recipe};
use crate::survey::{Hold, Target};
use crate::usage::{Bytes, Usage};

/// A folder that a tool built in a project.
#[derive(Debug, Clone)]
pub struct BuildFolder {
    pub rule: ProjectRule,
    pub path: PathBuf,
    /// What would be removed: the folder itself, or only parts of it when there is something
    /// [`foreign`](Self::foreign). Empty when the guard refused the folder, or it could not be
    /// measured.
    pub targets: Vec<Target>,
    /// Something in the folder that its tool is not known to make. It is why only `targets` go
    /// and all else in the folder stays. `None` when the folder goes whole or not at all.
    pub foreign: Option<String>,
    /// How to make it again. A held folder may have one, for display: only `hold` decides
    /// whether the folder may be selected.
    pub recipe: Option<Recipe>,
    pub repository: Repository,
    /// Only for display: see [`Measurement::last_changed`].
    pub last_changed: Option<SystemTime>,
    /// `None` when the user may select the folder.
    pub hold: Option<Hold>,
}

impl BuildFolder {
    /// What all targets take together. Merged, as they can share data that only removing all of
    /// them frees.
    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        let targets = self.targets.iter();
        targets.for_each(|target| usage.merge(&target.usage));
        usage
    }

    /// The parts that would go. `None` when it is not only parts.
    pub fn parts(&self) -> Option<Vec<&Path>> {
        self.foreign.as_ref()?;
        let targets = self.targets.iter();
        Some(targets.map(|target| target.path.as_path()).collect())
    }

    fn at_least(&self) -> Bytes {
        self.usage().reclaimable().at_least
    }
}

/// The Git repository that a build folder is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repository {
    /// Nobody asked, as the folder was held before that, or there was no answer.
    Unknown,
    None,
    /// The folder with its `.git`.
    At(PathBuf),
}

impl Repository {
    fn path(&self) -> Option<&Path> {
        match self {
            Repository::Unknown | Repository::None => None,
            Repository::At(path) => Some(path),
        }
    }
}

/// The result of one search.
#[derive(Debug, Clone)]
pub struct ProjectSurvey {
    /// The one that frees most first, then by path.
    pub folders: Vec<BuildFolder>,
    /// How many folders on the way could not be looked into.
    pub unreadable: u64,
}

/// Why a folder that the user named cannot be searched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootProblem {
    Unreadable(PortError),
    /// It is a build folder itself, or lies in one.
    InBuildFolder,
}

/// Looks for build folders in the project roots of `policy`. Every one of them must have passed
/// [`check_project_root`](crate::guard::check_project_root): this does not ask again. The error
/// names the root that cannot be searched.
pub fn survey(
    rules: &[ProjectRule],
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Result<ProjectSurvey, (PathBuf, RootProblem)> {
    let found = roots::search(rules, policy, read)?;
    let mut inspected = inspect_all(&found.folders, rules, policy, read);
    find_repositories(&mut inspected, read);
    hold_by_records_above(&mut inspected, read);
    hold_by_git(&mut inspected, read);
    hold_by_programs(&mut inspected, read);
    let mut folders: Vec<_> = inspected.into_iter().map(Inspected::finish).collect();
    folders.sort_by_cached_key(|folder| (Reverse(folder.at_least()), folder.path.clone()));
    Ok(ProjectSurvey {
        folders,
        unreadable: found.unreadable,
    })
}

/// A folder on its way through the questions.
struct Inspected {
    folder: BuildFolder,
    /// Why what is inside forbids removing it. Told last.
    inside: Option<Hold>,
}

impl Inspected {
    fn finish(self) -> BuildFolder {
        let Inspected { mut folder, inside } = self;
        folder.hold = folder.hold.or(inside);
        folder
    }
}

/// Everything up to the names in and around each folder. Leaves out what is gone, or what no
/// rule is about any more.
fn inspect_all(
    folders: &[PathBuf],
    rules: &[ProjectRule],
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Vec<Inspected> {
    let approve = |path: &PathBuf| {
        let approved = approve(path, policy, read).transpose()?;
        let offer = approved.as_ref().ok();
        let offer = offer.and_then(|path| find_offer(path.as_path(), rules, policy, read));
        Some(Candidate {
            path: path.clone(),
            approved,
            offer,
        })
    };
    let candidates: Vec<_> = folders.iter().filter_map(approve).collect();
    let to_measure = candidates.iter().flat_map(Candidate::to_measure);
    let mut sizes = read.meter.measure_together(to_measure.cloned().collect());
    let inspect = |candidate: Candidate| candidate.inspect(rules, sizes.as_mut(), read);
    candidates.into_iter().filter_map(inspect).collect()
}

/// A folder that was found and is not looked into yet.
struct Candidate {
    /// As the search spells it.
    path: PathBuf,
    approved: Result<ApprovedPath, Hold>,
    offer: Option<Offer>,
}

impl Candidate {
    /// The parts of it when only these may go, or else the whole folder.
    fn to_measure(&self) -> &[ApprovedPath] {
        match (&self.offer, &self.approved) {
            (Some(offer), _) => &offer.parts,
            (None, Ok(path)) => slice::from_ref(path),
            (None, Err(_)) => &[],
        }
    }

    /// `None` when the folder is gone, or no rule is about it any more.
    fn inspect(
        self,
        rules: &[ProjectRule],
        sizes: &mut dyn Measuring,
        read: &ReadPorts<'_>,
    ) -> Option<Inspected> {
        let mut after_all;
        let sizes = match (self.offer, &self.approved) {
            (Some(offer), Ok(path)) => {
                let parts = inspect_parts(path.as_path(), offer, sizes);
                if parts.is_some() {
                    return parts;
                }
                // No part is left, so only now the whole folder is measured, to be shown.
                after_all = read.meter.measure_together(vec![path.clone()]);
                after_all.as_mut()
            }
            _ => sizes,
        };
        let measured = self.approved.and_then(|path| measure(path, sizes));
        match measured {
            Ok(found) => {
                let (path, found) = found?;
                inspect(path, found, rules, read)
            }
            Err(hold) => {
                let rule = rule_about(rules, &self.path, read)?;
                Some(unmeasured(rule, &self.path, hold))
            }
        }
    }
}

fn inspect(
    path: ApprovedPath,
    found: Measurement,
    rules: &[ProjectRule],
    read: &ReadPorts<'_>,
) -> Option<Inspected> {
    let judged = judge(rules, path.as_path(), read)?;
    let inside = inside_hold(&found);
    let folder = BuildFolder {
        rule: judged.rule.clone(),
        path: path.as_path().to_owned(),
        targets: vec![Target {
            path,
            usage: found.usage,
            unreadable: found.unreadable,
        }],
        foreign: None,
        recipe: judged.recipe.cloned(),
        repository: Repository::Unknown,
        last_changed: found.last_changed,
        hold: judged.hold,
    };
    Some(Inspected { folder, inside })
}

/// `None` when the folder is gone.
fn approve(
    path: &Path,
    policy: &Policy,
    read: &ReadPorts<'_>,
) -> Result<Option<ApprovedPath>, Hold> {
    let facts = match read.paths.facts(path) {
        Err(PortError::NotFound) => return Ok(None),
        facts => facts.map_err(Hold::Unreadable)?,
    };
    let approved = approve_build_folder(facts, policy);
    approved.map(Some).map_err(Hold::Refused)
}

/// `None` when the folder is gone.
fn measure(
    path: ApprovedPath,
    sizes: &mut dyn Measuring,
) -> Result<Option<(ApprovedPath, Measurement)>, Hold> {
    match sizes.finish(&path) {
        Err(PortError::NotFound) => Ok(None),
        found => Ok(Some((path, found.map_err(Hold::Unreadable)?))),
    }
}

/// A folder that the guard refused, or that could not be measured.
fn unmeasured(rule: &ProjectRule, path: &Path, hold: Hold) -> Inspected {
    let folder = BuildFolder {
        rule: rule.clone(),
        path: path.to_owned(),
        targets: Vec::new(),
        foreign: None,
        recipe: None,
        repository: Repository::Unknown,
        last_changed: None,
        hold: Some(hold),
    };
    Inspected {
        folder,
        inside: None,
    }
}

/// The folders that nothing holds yet.
fn unheld(inspected: &mut [Inspected]) -> impl Iterator<Item = &mut BuildFolder> {
    let folders = inspected.iter_mut().map(|inspected| &mut inspected.folder);
    folders.filter(|folder| folder.hold.is_none())
}

fn find_repositories(inspected: &mut [Inspected], read: &ReadPorts<'_>) {
    for folder in unheld(inspected) {
        match read.git.repository_of(&folder.path) {
            Ok(Some(repository)) => folder.repository = Repository::At(repository),
            Ok(None) => folder.repository = Repository::None,
            Err(error) => folder.hold = Some(Hold::GitUnknown(error)),
        }
    }
}

/// Holds each folder that another tool may have filled, going by the folders above its project.
/// Outside of Git nothing says where a project ends, so nothing is looked for there.
fn hold_by_records_above(inspected: &mut [Inspected], read: &ReadPorts<'_>) {
    let mut above = Above::new(read);
    for folder in unheld(inspected) {
        let Some(repository) = folder.repository.path() else {
            continue;
        };
        let judged = Judged {
            rule: &folder.rule,
            recipe: folder.recipe.as_ref(),
            hold: None,
        };
        if let Some(hold) = above.hold(&judged, &folder.path, repository) {
            folder.hold = Some(hold);
            // It may be the wrong one.
            folder.recipe = None;
        }
    }
}

type ByRepository<'f> = Vec<(PathBuf, Vec<&'f mut BuildFolder>)>;

/// Asks Git about all the folders in one repository together. When that does not clear them, asks
/// about each alone, so that only the ones with a fault of their own are held.
fn hold_by_git(inspected: &mut [Inspected], read: &ReadPorts<'_>) {
    let mut by_repository: BTreeMap<PathBuf, Vec<&mut BuildFolder>> = BTreeMap::new();
    for folder in unheld(inspected) {
        if let Some(repository) = folder.repository.path() {
            let repository = repository.to_owned();
            by_repository.entry(repository).or_default().push(folder);
        }
    }
    let unclear = ask_git(by_repository.into_iter().collect(), read);
    let alone = |(repository, folders): (PathBuf, Vec<_>)| {
        let each = folders.into_iter();
        each.map(move |folder| (repository.clone(), vec![folder]))
    };
    ask_git(unclear.into_iter().flat_map(alone).collect(), read);
}

/// Asks one question about each repository, and returns those whose folders have to be asked about
/// one by one. Not after a question that was waited for in vain: it was about all of them, and
/// each alone could take as long again.
fn ask_git<'f>(groups: ByRepository<'f>, read: &ReadPorts<'_>) -> ByRepository<'f> {
    let question = |(repository, folders): &(PathBuf, Vec<&mut BuildFolder>)| InRepository {
        repository: repository.clone(),
        folders: folders.iter().map(|folder| folder.path.clone()).collect(),
    };
    let questions: Vec<_> = groups.iter().map(question).collect();
    let mut answers = read.git.sees_any_of_each(&questions).into_iter();
    let mut unclear = Vec::new();
    for (repository, folders) in groups {
        let missing = || Err(PortError::Other("Git was not asked".to_owned()));
        let Some(hold) = git_answer(answers.next().unwrap_or_else(missing)) else {
            continue;
        };
        let in_vain = matches!(hold, Hold::GitUnknown(PortError::TimedOut(_)));
        if folders.len() > 1 && !in_vain {
            unclear.push((repository, folders));
            continue;
        }
        for folder in folders {
            folder.hold = Some(hold.clone());
        }
    }
    unclear
}

/// Asks whether a program uses a folder, or works in its project.
fn hold_by_programs(inspected: &mut [Inspected], read: &ReadPorts<'_>) {
    hold_each(unheld(inspected).collect(), &|paths| use_hold(paths, read));
    for folder in unheld(inspected) {
        let project = project_of(&folder.rule, &folder.path, folder.repository.path());
        folder.hold = project_hold(&folder.rule.running, project, read);
    }
}

/// Asks about all folders at once. When that does not clear them, asks about each alone, so that
/// only the ones with a fault of their own are held.
fn hold_each(folders: Vec<&mut BuildFolder>, ask: &dyn Fn(&[PathBuf]) -> Option<Hold>) {
    let paths: Vec<PathBuf> = folders.iter().map(|folder| folder.path.clone()).collect();
    let Some(together) = ask(&paths) else {
        return;
    };
    let is_alone = folders.len() == 1;
    for (folder, path) in folders.into_iter().zip(&paths) {
        folder.hold = if is_alone {
            Some(together.clone())
        } else {
            ask(slice::from_ref(path))
        };
    }
}
