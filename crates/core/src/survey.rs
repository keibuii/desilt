//! What `scan` finds: for each rule, the cache on this Mac and whether it may be selected.
//!
//! When something is unknown, the item is held.

use std::path::{Path, PathBuf};

use crate::guard::{self, ApprovedPath, Policy, Refusal};
use crate::ports::{Measurement, PortError, ReadPorts};
use crate::rule::{Action, Rule, RuleId, Verified};
use crate::usage::{Bytes, Usage};

/// The smallest folder without a rule that is worth showing.
const UNRECOGNIZED_MINIMUM: Bytes = Bytes(100_000_000);

/// Why an item may not be selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    AppRunning,
    Refused(Refusal),
    Unreadable(PortError),
    /// The folder, or part of it, already belongs to this rule.
    Overlaps(RuleId),
    ToolMissing(String),
    PrecheckFailed,
    NotVerified,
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
    pub targets: Vec<Target>,
    /// `None` when the user may select the item.
    pub hold: Option<Hold>,
}

/// A large folder in a cache root that no rule found. It has no [`ApprovedPath`], so it
/// cannot become part of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unrecognized {
    pub path: PathBuf,
    pub size: Bytes,
}

/// The result of one scan.
#[derive(Debug, Clone)]
pub struct Survey {
    pub items: Vec<Item>,
    /// Largest first.
    pub unrecognized: Vec<Unrecognized>,
    pub has_snapshots: bool,
}

/// Looks for the cache of every rule. `on_item` gets each item as soon as it is ready.
pub fn survey(
    rules: &[Rule],
    policy: &Policy,
    read: &ReadPorts<'_>,
    on_item: &mut dyn FnMut(&Item),
) -> Survey {
    let mut scan = Scan {
        policy,
        read: *read,
        claims: Vec::new(),
        located: Vec::new(),
    };
    let mut items = Vec::new();
    for rule in owner_tools_first(rules) {
        if let Some(item) = scan.inspect(rule) {
            on_item(&item);
            items.push(item);
        }
    }
    Survey {
        items,
        unrecognized: find_unrecognized(policy, read, &scan.located),
        // Not knowing counts as having them, which promises less.
        has_snapshots: read.space.has_snapshots().unwrap_or(true),
    }
}

/// A tool keeps its folder when a trash rule points at the same place. The user may have
/// moved the cache to where the rules could not foresee it.
fn owner_tools_first(rules: &[Rule]) -> impl Iterator<Item = &Rule> {
    let is_command = |rule: &&Rule| match rule.action {
        Action::Command { .. } => true,
        Action::Trash => false,
    };
    let commands = rules.iter().filter(is_command);
    commands.chain(rules.iter().filter(move |rule| !is_command(rule)))
}

/// A path whose facts were read, approved or not, and the rule that had it first. A tool that
/// cannot be asked claims nothing; that is accepted, as trash rules may not name its default
/// folders.
struct Claim {
    rule: RuleId,
    path: PathBuf,
}

/// What one rule's paths led to.
#[derive(Default)]
struct Found {
    targets: Vec<Target>,
    holds: Vec<Hold>,
}

/// What is carried from one rule to the next.
struct Scan<'a> {
    policy: &'a Policy,
    read: ReadPorts<'a>,
    claims: Vec<Claim>,
    /// Every path any rule found, whatever became of it.
    located: Vec<PathBuf>,
}

impl Scan<'_> {
    /// `None` when the cache is not on this Mac.
    fn inspect(&mut self, rule: &Rule) -> Option<Item> {
        let paths = match self.read.locator.locate(&rule.location) {
            Ok(paths) => paths,
            Err(error) => return Some(unlocated(rule, error)),
        };
        let mut found = Found::default();
        for path in &paths {
            self.examine(rule, path, &mut found);
        }
        self.located.extend(paths);
        if found.targets.is_empty() && found.holds.is_empty() {
            return None;
        }
        found.holds.extend(rule_holds(rule, &self.read));
        Some(Item {
            rule: rule.clone(),
            targets: found.targets,
            hold: found.holds.into_iter().min_by_key(precedence),
        })
    }

    fn examine(&mut self, rule: &Rule, path: &Path, found: &mut Found) {
        match self.approve_and_measure(rule, path) {
            Ok(Some((target, hold))) => {
                found.targets.push(target);
                found.holds.extend(hold);
            }
            // It vanished since it was located, as caches can.
            Ok(None) => {}
            Err(hold) => found.holds.push(hold),
        }
    }

    /// The target comes with a hold when what is inside it forbids removing it.
    fn approve_and_measure(
        &mut self,
        rule: &Rule,
        path: &Path,
    ) -> Result<Option<(Target, Option<Hold>)>, Hold> {
        let facts = match self.read.paths.facts(path) {
            Ok(facts) => facts,
            Err(PortError::NotFound) => return Ok(None),
            Err(error) => return Err(Hold::Unreadable(error)),
        };
        // Claimed before the guard decides: a folder it refuses still belongs to this rule.
        let owner = self.claim(&rule.id, &facts.path);
        let path = guard::approve(facts, self.policy).map_err(Hold::Refused)?;
        if let Some(owner) = owner {
            return Err(Hold::Overlaps(owner));
        }
        let found = measure(rule, &path, &self.read)?;
        let hold = content_hold(rule, &found);
        let target = Target {
            path,
            usage: found.usage,
            unreadable: found.unreadable,
        };
        Ok(Some((target, hold)))
    }

    /// Records the path for this rule. Returns the rule of an earlier claim on the folder, a
    /// part of it or a folder around it, so that no file is counted twice.
    fn claim(&mut self, rule: &RuleId, path: &Path) -> Option<RuleId> {
        let owner = self.claims.iter().find(|claim| overlaps(path, &claim.path));
        let owner = owner.map(|claim| claim.rule.clone());
        self.claims.push(Claim {
            rule: rule.clone(),
            path: path.to_owned(),
        });
        owner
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
            Hold::Unreadable(error)
        }
    };
    Item {
        rule: rule.clone(),
        targets: Vec::new(),
        hold: Some(hold),
    }
}

fn measure(rule: &Rule, path: &ApprovedPath, read: &ReadPorts<'_>) -> Result<Measurement, Hold> {
    // Cleaning keeps part of the folder, so its size would promise too much.
    if let Action::Command { partial: true, .. } = rule.action {
        return Ok(Measurement::default());
    }
    read.meter.measure(path).map_err(Hold::Unreadable)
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

/// Of several reasons, the one with the smallest number is reported.
fn precedence(hold: &Hold) -> u8 {
    match hold {
        Hold::Refused(_) => 0,
        Hold::Unreadable(_) => 1,
        Hold::Overlaps(_) => 2,
        Hold::ToolMissing(_) => 3,
        Hold::PrecheckFailed => 4,
        Hold::NotVerified => 5,
        Hold::AppRunning => 6,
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
        let size = read.meter.size_for_display(&path).ok()?;
        Some(Unrecognized { path, size })
    });
    let mut large: Vec<_> = sized
        .filter(|folder| folder.size >= UNRECOGNIZED_MINIMUM)
        .collect();
    large.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    large
}
