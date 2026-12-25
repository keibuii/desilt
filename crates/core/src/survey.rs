//! What `scan` finds: for each rule, the cache on this Mac and whether it may be selected.
//!
//! When something is unknown, the item is held.

use std::path::{Path, PathBuf};

use crate::guard::{self, ApprovedPath, PathFacts, Policy, Refusal};
use crate::ports::{Measurement, PortError, ReadPorts};
use crate::rule::{Action, Location, Rule, RuleId, Tier, Verified};
use crate::usage::{Bytes, Usage};

/// The smallest folder without a rule that is worth showing.
const UNRECOGNIZED_MINIMUM: Bytes = Bytes(100_000_000);

/// Why an item may not be selected.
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
    PrecheckFailed,
    NotVerified,
    /// A running program works from inside the cache.
    InUse,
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
    let sightings = sight_all(rules, read);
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

/// In the order of the rules. All are located at once, as asking a tool takes a while.
fn sight_all<'r>(rules: &'r [Rule], read: &ReadPorts<'_>) -> Vec<Sighting<'r>> {
    let locations: Vec<_> = rules.iter().map(|rule| &rule.location).collect();
    let mut answers = read.locator.locate_all(&locations);
    // With one too few or too many, which rule an answer belongs to is unknown.
    if answers.len() != rules.len() {
        let text = "the locator did not give one answer for each rule".to_owned();
        answers = vec![Err(PortError::Other(text)); rules.len()];
    }
    let located = rules.iter().zip(answers);
    located
        .map(|(rule, paths)| sight(rule, paths, read))
        .collect()
}

fn sight<'r>(
    rule: &'r Rule,
    paths: Result<Vec<PathBuf>, PortError>,
    read: &ReadPorts<'_>,
) -> Sighting<'r> {
    let look = |path: PathBuf| Seen {
        facts: read.paths.facts(&path),
        path,
    };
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
struct Claim {
    rule: RuleId,
    path: PathBuf,
}

/// In the order of the rules.
fn claims(sightings: &[Sighting<'_>]) -> Vec<Claim> {
    let of_one = |sighting: &Sighting<'_>| {
        let rule = sighting.rule.id.clone();
        let facts = sighting.paths.iter().flatten();
        let claim = move |facts: &PathFacts| Claim {
            rule: rule.clone(),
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
fn every_path(sightings: &[Sighting<'_>], claims: &[Claim]) -> Vec<PathBuf> {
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
    claims: Vec<Claim>,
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
        found.holds.extend(use_hold(&found.targets, &self.read));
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
        if let Some(other) = self.overlapping_rule(&rule.id, path.as_path()) {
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
    /// it, or else this rule when another of its own paths is. Such a folder is not measured,
    /// so that no file is counted twice.
    fn overlapping_rule(&self, rule: &RuleId, path: &Path) -> Option<RuleId> {
        let hits = self.claims.iter().filter(|c| overlaps(path, &c.path));
        let other = hits.clone().find(|claim| claim.rule != *rule);
        // One of the hits is the path's own claim.
        let own = || (hits.count() > 1).then(|| rule.clone());
        other.map(|claim| claim.rule.clone()).or_else(own)
    }
}

fn overlaps(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

/// The item of a rule whose cache could not be located.
fn unlocated(rule: &Rule, error: PortError) -> Item {
    let hold = match error {
        PortError::ToolMissing(tool) => Hold::ToolMissing(tool),
        PortError::NotFound | PortError::Denied | PortError::TimedOut(_) | PortError::Other(_) => {
            match &rule.location {
                Location::Ask { command, .. } => Hold::ToolFailed(command.program.clone(), error),
                Location::Paths(_) => Hold::Unreadable(error),
            }
        }
    };
    Item {
        rule: rule.clone(),
        targets: Vec::new(),
        hold: Some(hold),
        every_path_measured: false,
    }
}

fn measure(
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

/// Why what is inside a folder forbids removing it. Only a trash rule that does not allow
/// repositories is held, as anything else removes them knowingly or leaves them to its tool.
fn content_hold(rule: &Rule, found: &Measurement) -> Option<Hold> {
    if rule.action != Action::Trash || rule.safety.allow_git.is_some() {
        return None;
    }
    if found.contains_git {
        return Some(Hold::Refused(Refusal::ContainsRepository));
    }
    // A repository could be in the part nobody saw.
    (found.unreadable > 0).then_some(Hold::Unreadable(PortError::Denied))
}

/// The reasons that do not depend on any one path.
fn rule_holds(rule: &Rule, read: &ReadPorts<'_>) -> impl Iterator<Item = Hold> {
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

/// Whether a running program works from inside one of the targets.
fn use_hold(targets: &[Target], read: &ReadPorts<'_>) -> Option<Hold> {
    if targets.is_empty() {
        return None;
    }
    let path = |target: &Target| target.path.as_path().to_owned();
    let folders: Vec<_> = targets.iter().map(path).collect();
    // Not knowing counts as in use.
    let in_use = read.apps.any_running_from(&folders).unwrap_or(true);
    in_use.then_some(Hold::InUse)
}

/// Of several reasons, the one with the smallest number is reported.
fn precedence(hold: &Hold) -> u8 {
    match hold {
        Hold::Refused(_) => 0,
        Hold::Unreadable(_) => 1,
        Hold::Overlaps(_) => 2,
        Hold::ToolMissing(_) => 3,
        Hold::ToolFailed(..) => 4,
        Hold::PrecheckFailed => 5,
        Hold::NotVerified => 6,
        Hold::AppRunning => 7,
        Hold::InUse => 8,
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
