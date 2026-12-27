//! What `scan` finds: for each rule, the cache on this Mac and whether it may be selected.
//!
//! When something is unknown, the item is held.

use std::path::{Path, PathBuf};

use crate::checks::{content_hold, locate_hold, measure, rule_holds, use_hold};
use crate::guard::{self, ApprovedPath, PathFacts, Policy, Refusal};
use crate::ports::{PortError, ReadPorts};
use crate::rule::{Action, Precheck, Rule, RuleId, Tier};
use crate::usage::{Bytes, Usage};

/// The smallest folder without a rule that is worth showing.
const UNRECOGNIZED_MINIMUM: Bytes = Bytes(100_000_000);

/// Why an item may not be selected, or why cleaning skipped a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    AppRunning,
    Refused(Refusal),
    Unreadable(PortError),
    /// This rule found the same folder, a part of it or a folder around it.
    Overlaps(RuleId),
    ToolMissing(String),
    /// The tool that owns the cache could not say where it is.
    ToolFailed(String, PortError),
    /// The check that the rule names did not pass, or could not be made.
    PrecheckFailed(Precheck),
    NotVerified,
    /// A running program works from inside the cache or the build folder.
    InUse,
    /// Nothing inside a build folder shows that the tool made it.
    NoMark,
    /// A build folder holds something of this name, which its tool is not known to make.
    Foreign(String),
    /// Nothing beside a build folder says what to install to have it again.
    NoRecord,
    /// Something beside a build folder does, but nothing inside shows that the tool which wrote
    /// it also filled the folder.
    OtherRecord,
    /// What is beside a build folder, or above its project in the same repository, is of more than
    /// one tool, and any of these could have filled it. So the command of one may be the wrong one.
    SeveralRecords,
    /// Git tracks something in a build folder, or does not ignore all of it.
    SeenByGit,
    /// Git could not say whether it sees something in a build folder.
    GitUnknown(PortError),
    /// A program that the rule names works in the project of a build folder.
    ProjectInUse,
    /// Nobody could see all running programs, so one of them may use the cache, or the build
    /// folder or its project.
    UseUnknown(PortError),
    /// A build folder is made again with another command now than the one that was shown.
    WayBackChanged,
}

/// One folder that a rule found, approved and measured.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: ApprovedPath,
    /// Empty for a command that keeps part of the folder, which is not measured.
    pub usage: Usage,
    /// How many entries inside could not be read.
    pub unreadable: u64,
}

/// A rule whose cache is on this Mac.
#[derive(Debug, Clone)]
pub struct Item {
    pub rule: Rule,
    /// The folders that were approved and measured. A held item may list some, for display:
    /// only `hold` decides whether the item may be selected.
    pub targets: Vec<Target>,
    /// `None` when the user may select the item.
    pub hold: Option<Hold>,
    /// `false` when a path of the rule was left unmeasured, or none was found at all.
    pub every_path_measured: bool,
}

impl Item {
    /// What every target holds, together.
    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        for target in &self.targets {
            usage.merge(&target.usage);
        }
        usage
    }

    /// How many entries inside could not be read. `None` when that cannot be told: a path was
    /// left unmeasured, or the folder is not measured.
    pub fn unreadable(&self) -> Option<u64> {
        let is_whole = self.every_path_measured && !self.targets.is_empty();
        if !is_whole || self.keeps_a_part() {
            return None;
        }
        let count = self.targets.iter().map(|target| target.unreadable);
        Some(count.fold(0, u64::saturating_add))
    }

    /// Whether the item is selected before the user chooses: it is safe, nothing holds it,
    /// and removing it can free something. Otherwise the cache would be lost for nothing.
    pub fn is_preselected(&self) -> bool {
        self.rule.tier == Tier::Safe && self.hold.is_none() && self.can_free_something()
    }

    /// Whether cleaning keeps part of the folder, which is then not measured.
    pub fn keeps_a_part(&self) -> bool {
        matches!(self.rule.action, Action::Command { partial: true, .. })
    }

    fn can_free_something(&self) -> bool {
        // Nothing of it is measured, and its tool removes what it no longer needs.
        if self.keeps_a_part() {
            return true;
        }
        let found = self.usage().reclaimable();
        found.likely > Bytes(0) || found.unmeasured > Bytes(0)
    }
}

/// A large folder in a cache root that no rule found. It has no [`ApprovedPath`], so it
/// cannot become part of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unrecognized {
    pub path: PathBuf,
    pub size: Bytes,
    /// How many entries inside could not be read, and so are not in `size`.
    pub unreadable: u64,
}

/// The result of one scan.
#[derive(Debug, Clone)]
pub struct Survey {
    pub items: Vec<Item>,
    /// Largest first.
    pub unrecognized: Vec<Unrecognized>,
}

/// Whether local snapshots may be holding removed data. Ask before [`survey`], as it changes
/// what an item may promise while the items are still coming.
pub fn has_snapshots(read: &ReadPorts<'_>) -> bool {
    // Not knowing counts as having them, which promises less.
    read.space.has_snapshots().unwrap_or(true)
}

/// Looks for the cache of every rule. `on_item` gets each item as soon as it is ready.
pub fn survey(
    rules: &[Rule],
    policy: &Policy,
    read: &ReadPorts<'_>,
    on_item: &mut dyn FnMut(&Item),
) -> Survey {
    // Every path is read before any item is judged, so that an overlap holds both sides,
    // whatever the order of the rules.
    let sightings: Vec<_> = rules.iter().map(|rule| sight(rule, read)).collect();
    let pass = Pass {
        policy,
        read: *read,
        claims: claims(&sightings),
    };
    let located = every_path(&sightings, &pass.claims);
    let mut items = Vec::new();
    for sighting in sightings {
        if let Some(item) = pass.inspect(sighting) {
            on_item(&item);
            items.push(item);
        }
    }
    Survey {
        items,
        unrecognized: find_unrecognized(policy, read, &located),
    }
}

/// What the first pass read about one rule.
struct Sighting<'r> {
    rule: &'r Rule,
    paths: Result<Vec<Seen>, PortError>,
}

/// One located path, and what the disk says about it.
struct Seen {
    path: PathBuf,
    facts: Result<PathFacts, PortError>,
}

fn sight<'r>(rule: &'r Rule, read: &ReadPorts<'_>) -> Sighting<'r> {
    let look = |path: PathBuf| Seen {
        facts: read.paths.facts(&path),
        path,
    };
    let paths = read.locator.locate(&rule.location);
    Sighting {
        rule,
        paths: paths.map(|paths| paths.into_iter().map(look).collect()),
    }
}

/// A path whose facts were read, and the rule that found it.
///
/// The guard need not approve it: a folder it refuses still belongs to its rule. Three cases
/// are accepted, where a folder is not claimed. A tool that cannot be asked claims nothing,
/// which leaves little room, as trash rules may not name its default folders. A path whose
/// facts cannot be read claims nothing. A symlink claims the link, not the folder behind it.
struct Claim<'r> {
    rule: &'r Rule,
    path: PathBuf,
}

/// In the order of the rules.
fn claims<'r>(sightings: &[Sighting<'r>]) -> Vec<Claim<'r>> {
    let of_one = |sighting: &Sighting<'r>| {
        let rule = sighting.rule;
        let facts = sighting.paths.iter().flatten();
        let claim = move |facts: &PathFacts| Claim {
            rule,
            path: facts.path.clone(),
        };
        facts
            .filter_map(|seen| seen.facts.as_ref().ok())
            .map(claim)
            .collect::<Vec<_>>()
    };
    sightings.iter().flat_map(of_one).collect()
}

/// Every path any rule found, as located and as the disk spells it.
fn every_path(sightings: &[Sighting<'_>], claims: &[Claim<'_>]) -> Vec<PathBuf> {
    let seen = sightings.iter().flat_map(|s| s.paths.iter().flatten());
    let located = seen.map(|seen| seen.path.clone());
    located
        .chain(claims.iter().map(|claim| claim.path.clone()))
        .collect()
}

/// What one rule's paths led to.
#[derive(Default)]
struct Found {
    targets: Vec<Target>,
    holds: Vec<Hold>,
    /// A path could not be measured.
    left_out: bool,
}

/// What the second pass holds every rule against.
struct Pass<'a> {
    policy: &'a Policy,
    read: ReadPorts<'a>,
    claims: Vec<Claim<'a>>,
}

impl Pass<'_> {
    /// `None` when the cache is not on this Mac.
    fn inspect(&self, sighting: Sighting<'_>) -> Option<Item> {
        let rule = sighting.rule;
        let paths = match sighting.paths {
            Ok(paths) => paths,
            Err(error) => return Some(unlocated(rule, error)),
        };
        let mut found = Found::default();
        for seen in paths {
            self.examine(rule, seen.facts, &mut found);
        }
        if found.targets.is_empty() && found.holds.is_empty() {
            return None;
        }
        found.holds.extend(rule_holds(rule, &self.read));
        let path = |target: &Target| target.path.as_path().to_owned();
        let folders: Vec<_> = found.targets.iter().map(path).collect();
        found.holds.extend(use_hold(&folders, &self.read));
        Some(Item {
            rule: rule.clone(),
            targets: found.targets,
            hold: found.holds.into_iter().min_by_key(precedence),
            every_path_measured: !found.left_out,
        })
    }

    fn examine(&self, rule: &Rule, facts: Result<PathFacts, PortError>, found: &mut Found) {
        match self.approve_and_measure(rule, facts) {
            Ok(Some((target, hold))) => {
                found.targets.push(target);
                found.holds.extend(hold);
            }
            // It vanished since it was located, as caches can.
            Ok(None) => {}
            Err(hold) => {
                found.holds.push(hold);
                found.left_out = true;
            }
        }
    }

    /// The target comes with a hold when what is inside it forbids removing it.
    fn approve_and_measure(
        &self,
        rule: &Rule,
        facts: Result<PathFacts, PortError>,
    ) -> Result<Option<(Target, Option<Hold>)>, Hold> {
        let facts = match facts {
            Ok(facts) => facts,
            Err(PortError::NotFound) => return Ok(None),
            Err(error) => return Err(Hold::Unreadable(error)),
        };
        let path = guard::approve(facts, self.policy).map_err(Hold::Refused)?;
        if let Some(other) = self.overlapping_rule(rule, path.as_path()) {
            return Err(Hold::Overlaps(other));
        }
        let found = match measure(rule, &path, &self.read) {
            // It vanished after its facts were read.
            Err(PortError::NotFound) => return Ok(None),
            found => found.map_err(Hold::Unreadable)?,
        };
        let hold = content_hold(rule, &found);
        let target = Target {
            path,
            usage: found.usage,
            unreadable: found.unreadable,
        };
        Ok(Some((target, hold)))
    }

    /// The first other rule with a path that is this folder, a part of it or a folder around
    /// it, unless the two may share it, or else this rule when another of its own paths is.
    /// Such a folder is not measured, so that no file is counted twice.
    fn overlapping_rule(&self, rule: &Rule, path: &Path) -> Option<RuleId> {
        let hits = self.claims.iter().filter(|c| overlaps(path, &c.path));
        let is_own = |claim: &&Claim<'_>| claim.rule.id == rule.id;
        let holds_back = |claim: &&Claim<'_>| {
            !is_own(claim) && !(claim.path == path && may_share(rule, claim.rule))
        };
        let other = hits.clone().find(holds_back);
        // One of its own hits is the path's own claim.
        let own = || (hits.filter(is_own).count() > 1).then(|| rule.id.clone());
        other.map(|claim| claim.rule.id.clone()).or_else(own)
    }
}

fn overlaps(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

/// Whether two rules that found the very same folder may both keep it: one program cleans it
/// for both, and exactly one of them keeps a part. That one is not measured, so no file is
/// counted twice, and a plan with both has no step for it.
fn may_share(one: &Rule, other: &Rule) -> bool {
    match (&one.action, &other.action) {
        (
            Action::Command { command, partial },
            Action::Command {
                command: its,
                partial: it_keeps_a_part,
            },
        ) => command.program == its.program && partial != it_keeps_a_part,
        (Action::Trash, _) | (_, Action::Trash) => false,
    }
}

/// The item of a rule whose cache could not be located.
fn unlocated(rule: &Rule, error: PortError) -> Item {
    Item {
        rule: rule.clone(),
        targets: Vec::new(),
        hold: Some(locate_hold(&rule.location, error)),
        every_path_measured: false,
    }
}

/// Of several reasons, the one with the smallest number is reported. Some are only ever given
/// for a build folder, where the order of the questions decides: see [`crate::projects`].
fn precedence(hold: &Hold) -> u8 {
    match hold {
        Hold::Refused(_) => 0,
        Hold::Unreadable(_) => 1,
        Hold::Overlaps(_) => 2,
        Hold::ToolMissing(_) => 3,
        Hold::ToolFailed(..) => 4,
        Hold::PrecheckFailed(_) => 5,
        Hold::NoMark => 6,
        Hold::Foreign(_) => 7,
        Hold::NoRecord => 8,
        Hold::OtherRecord => 9,
        Hold::SeveralRecords => 10,
        Hold::NotVerified => 11,
        Hold::GitUnknown(_) => 12,
        Hold::SeenByGit => 13,
        Hold::AppRunning => 14,
        Hold::InUse => 15,
        Hold::ProjectInUse => 16,
        Hold::UseUnknown(_) => 17,
        Hold::WayBackChanged => 18,
    }
}

/// The large folders of the cache roots that hold nothing a rule found. They are only shown,
/// so whatever cannot be listed or sized is left out rather than reported.
fn find_unrecognized(
    policy: &Policy,
    read: &ReadPorts<'_>,
    located: &[PathBuf],
) -> Vec<Unrecognized> {
    let children = policy
        .cache_roots
        .iter()
        .filter_map(|root| read.paths.children(root).ok())
        .flatten();
    let unknown = children.filter(|child| !located.iter().any(|path| overlaps(child, path)));
    let sized = unknown.filter_map(|path| {
        let found = read.meter.size_for_display(&path).ok()?;
        Some(Unrecognized {
            path,
            size: found.size,
            unreadable: found.unreadable,
        })
    });
    let mut large: Vec<_> = sized
        .filter(|folder| folder.size >= UNRECOGNIZED_MINIMUM)
        .collect();
    large.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    large
}
