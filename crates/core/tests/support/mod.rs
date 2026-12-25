//! Fake ports and ready-made rules. Nothing here touches the disk.
//!
//! Every call is recorded, so that a test can show that something was not measured, and a call
//! that was not prepared panics. [`Fakes::new`] and [`Fakes::locates`] prepare the answers of an
//! idle Mac.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use desilt_core::guard::{ApprovedPath, FileIdentity, PathFacts, Policy};
use desilt_core::ports::{
    CacheLocator, DiskSpace, DisplaySize, Measurement, PathInspector, PortError, Prechecks,
    ReadPorts, RunningApps, UsageMeter,
};
use desilt_core::rule::{self, Location, Precheck, Rule, Verified};
use desilt_core::usage::{Bytes, FileRecord, Usage};

const HOME: &str = "/Users/u";

/// The folder of this name in the only cache root.
pub fn cache(name: &str) -> PathBuf {
    Path::new(HOME).join("Library/Caches").join(name)
}

pub fn policy() -> Policy {
    Policy {
        home: PathBuf::from(HOME),
        home_device: 1,
        protected: vec![Path::new(HOME).join("Documents")],
        cache_roots: vec![Path::new(HOME).join("Library/Caches")],
        cache_folders: Vec::new(),
    }
}

/// A rule that moves `{user_caches}/<id>` to the Trash, verified so that it may be selected.
pub fn trash_rule(id: &str) -> Rule {
    let location = format!("location.paths = [\"{{user_caches}}/{id}\"]");
    parse(id, "action = \"trash\"", &location, "")
}

pub fn npm_rule() -> Rule {
    let action = "action.command = { program = \"npm\", args = [\"cache\", \"clean\", \"--force\"], \
                  partial = false }";
    let location = "location.ask = { program = \"npm\", args = [\"config\", \"get\", \"cache\"], \
                    subdir = \"_cacache\" }";
    parse("npm-cache", action, location, "")
}

pub fn uv_rule() -> Rule {
    let action =
        "action.command = { program = \"uv\", args = [\"cache\", \"clean\"], partial = false }";
    let location = "location.ask = { program = \"uv\", args = [\"cache\", \"dir\"] }";
    let precheck = "precheck = \"uv-link-mode-not-symlink\"";
    parse("uv-cache", action, location, precheck)
}

/// A command that keeps part of its cache.
pub fn pnpm_rule() -> Rule {
    let action =
        "action.command = { program = \"pnpm\", args = [\"store\", \"prune\"], partial = true }";
    let location = "location.ask = { program = \"pnpm\", args = [\"store\", \"path\"] }";
    parse("pnpm-store", action, location, "")
}

fn parse(id: &str, action: &str, location: &str, safety: &str) -> Rule {
    let text = format!(
        r#"
id = "{id}"
os = "macos"
tier = "safe"
{action}
{location}

[safety]
running = ["{id}-app"]
{safety}

[text]
name = "A cache"
recreated_by = "It is filled again"
cost = "Slower the first time"

[evidence]
source = "https://example.com"
verified = "Tool 1.0, macOS 27, 2026-12-26"
"#
    );
    rule::parse(id, &text).unwrap_or_else(|error| panic!("bad sample rule {id}: {error}"))
}

pub fn unverified(mut rule: Rule) -> Rule {
    rule.evidence.verified = Verified::Pending;
    rule
}

/// A measured folder holding one file of this many bytes.
pub fn measurement(bytes: u64) -> Measurement {
    let mut usage = Usage::default();
    usage.add(&FileRecord {
        inode: bytes,
        links: 1,
        allocated: Bytes(bytes),
        private: Some(Bytes(bytes)),
        clone: None,
    });
    Measurement {
        usage,
        unreadable: 0,
        contains_git: false,
    }
}

/// Facts that pass the guard for any path inside a cache root.
pub fn facts(path: &Path) -> PathFacts {
    PathFacts {
        path: path.to_owned(),
        identity: FileIdentity {
            device: 1,
            inode: 10,
        },
        crosses_symlink: false,
        owned_by_user: true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    LocateAll(Vec<Location>),
    Locate(Location),
    Facts(PathBuf),
    Children(PathBuf),
    Measure(PathBuf),
    SizeForDisplay(PathBuf),
    AnyRunning(Vec<String>),
    AnyRunningFrom(Vec<PathBuf>),
    Passes(Precheck),
    HasSnapshots,
    Available,
}

type Answers<T> = HashMap<PathBuf, Result<T, PortError>>;

/// What the fake disk says, by path.
#[derive(Default)]
pub struct Disk {
    pub facts: Answers<PathFacts>,
    pub measurements: Answers<Measurement>,
    pub children: Answers<Vec<PathBuf>>,
    pub sizes: Answers<DisplaySize>,
}

/// What the fake system says.
pub struct System {
    /// Whether any of these names is running, by the names asked about.
    pub running: HashMap<Vec<String>, Result<bool, PortError>>,
    /// Whether a program runs from inside any folder asked about.
    pub in_use: Result<bool, PortError>,
    /// `None`, here and below, makes the call unexpected.
    pub precheck: Option<Result<bool, PortError>>,
    pub snapshots: Option<Result<bool, PortError>>,
    pub available: Option<Result<Bytes, PortError>>,
}

pub struct Fakes {
    pub disk: Disk,
    pub system: System,
    locations: Vec<(Location, Result<Vec<PathBuf>, PortError>)>,
    calls: RefCell<Vec<Call>>,
}

impl Fakes {
    /// An idle Mac with an empty cache root.
    pub fn new() -> Fakes {
        let mut disk = Disk::default();
        for root in policy().cache_roots {
            disk.children.insert(root, Ok(Vec::new()));
        }
        Fakes {
            disk,
            system: System {
                running: HashMap::new(),
                in_use: Ok(false),
                precheck: None,
                snapshots: Some(Ok(false)),
                available: None,
            },
            locations: Vec::new(),
            calls: RefCell::default(),
        }
    }

    /// Prepares the answer for the cache of this rule, and that its application is not
    /// running unless [`Fakes::answers_running`] says otherwise.
    pub fn locates(&mut self, rule: &Rule, answer: Result<Vec<PathBuf>, PortError>) {
        let is_known = |(known, _): &(Location, _)| *known == rule.location;
        assert!(
            !self.locations.iter().any(is_known),
            "a second answer for {:?}",
            rule.location
        );
        self.locations.push((rule.location.clone(), answer));
        let names = rule.safety.running.clone();
        self.system.running.entry(names).or_insert(Ok(false));
    }

    pub fn answers_running(&mut self, rule: &Rule, answer: Result<bool, PortError>) {
        let names = rule.safety.running.clone();
        self.system.running.insert(names, answer);
    }

    /// The rule finds these folders, each approvable and holding 1 MB.
    pub fn finds(&mut self, rule: &Rule, paths: &[PathBuf]) {
        self.locates(rule, Ok(paths.to_vec()));
        for path in paths {
            self.disk.facts.insert(path.clone(), Ok(facts(path)));
            let measured = Ok(measurement(1_000_000));
            self.disk.measurements.insert(path.clone(), measured);
        }
    }

    pub fn read(&self) -> ReadPorts<'_> {
        ReadPorts {
            paths: self,
            locator: self,
            meter: self,
            apps: self,
            space: self,
            prechecks: self,
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    /// The paths that were measured, in order.
    pub fn measured(&self) -> Vec<PathBuf> {
        let measured = |call| match call {
            Call::Measure(path) => Some(path),
            _ => None,
        };
        self.calls().into_iter().filter_map(measured).collect()
    }

    fn record(&self, call: Call) {
        self.calls.borrow_mut().push(call);
    }
}

fn answer<T: Clone>(answers: &Answers<T>, path: &Path, call: &str) -> Result<T, PortError> {
    let Some(answer) = answers.get(path) else {
        panic!("unexpected {call} of {path:?}");
    };
    answer.clone()
}

impl PathInspector for Fakes {
    fn facts(&self, path: &Path) -> Result<PathFacts, PortError> {
        self.record(Call::Facts(path.to_owned()));
        answer(&self.disk.facts, path, "facts")
    }

    fn children(&self, dir: &Path) -> Result<Vec<PathBuf>, PortError> {
        self.record(Call::Children(dir.to_owned()));
        answer(&self.disk.children, dir, "children")
    }
}

impl CacheLocator for Fakes {
    fn locate(&self, location: &Location) -> Result<Vec<PathBuf>, PortError> {
        self.record(Call::Locate(location.clone()));
        let Some((_, answer)) = self.locations.iter().find(|(known, _)| known == location) else {
            panic!("unexpected locate of {location:?}");
        };
        answer.clone()
    }

    fn locate_all(&self, locations: &[&Location]) -> Vec<Result<Vec<PathBuf>, PortError>> {
        let asked = locations.iter().map(|&location| location.clone());
        self.record(Call::LocateAll(asked.collect()));
        locations
            .iter()
            .map(|location| self.locate(location))
            .collect()
    }
}

impl UsageMeter for Fakes {
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        let path = target.as_path();
        self.record(Call::Measure(path.to_owned()));
        answer(&self.disk.measurements, path, "measure")
    }

    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError> {
        self.record(Call::SizeForDisplay(dir.to_owned()));
        answer(&self.disk.sizes, dir, "size_for_display")
    }
}

impl RunningApps for Fakes {
    fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
        self.record(Call::AnyRunning(names.to_vec()));
        let Some(answer) = self.system.running.get(names) else {
            panic!("unexpected any_running of {names:?}");
        };
        answer.clone()
    }

    fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError> {
        self.record(Call::AnyRunningFrom(folders.to_vec()));
        self.system.in_use.clone()
    }
}

impl DiskSpace for Fakes {
    fn available(&self) -> Result<Bytes, PortError> {
        self.record(Call::Available);
        let Some(answer) = &self.system.available else {
            panic!("unexpected call of available");
        };
        answer.clone()
    }

    fn has_snapshots(&self) -> Result<bool, PortError> {
        self.record(Call::HasSnapshots);
        let Some(answer) = &self.system.snapshots else {
            panic!("unexpected call of has_snapshots");
        };
        answer.clone()
    }
}

impl Prechecks for Fakes {
    fn passes(&self, precheck: Precheck) -> Result<bool, PortError> {
        self.record(Call::Passes(precheck));
        let Some(answer) = &self.system.precheck else {
            panic!("unexpected precheck {precheck:?}");
        };
        answer.clone()
    }
}
