//! Fake ports and ready-made rules. Nothing here touches the disk.
//!
//! A call that a test did not prepare panics, and every call is recorded, so that a test can
//! show that something was not measured.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use desilt_core::guard::{ApprovedPath, FileIdentity, PathFacts, Policy};
use desilt_core::ports::{
    CacheLocator, DiskSpace, Measurement, PathInspector, PortError, Prechecks, ReadPorts,
    RunningApps, UsageMeter,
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
    Locate(Location),
    Facts(PathBuf),
    Children(PathBuf),
    Measure(PathBuf),
    SizeForDisplay(PathBuf),
    AnyRunning(Vec<String>),
    Passes(Precheck),
    HasSnapshots,
}

type Answers<T> = HashMap<PathBuf, Result<T, PortError>>;

/// What the fake disk says, by path.
#[derive(Default)]
pub struct Disk {
    pub facts: Answers<PathFacts>,
    pub measurements: Answers<Measurement>,
    pub children: Answers<Vec<PathBuf>>,
    pub sizes: Answers<Bytes>,
}

/// What the fake system says.
pub struct System {
    /// The names of running applications.
    pub running: Vec<String>,
    pub running_error: Option<PortError>,
    /// `None` makes a precheck an unexpected call.
    pub precheck: Option<Result<bool, PortError>>,
    pub snapshots: Result<bool, PortError>,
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
                running: Vec::new(),
                running_error: None,
                precheck: None,
                snapshots: Ok(false),
            },
            locations: Vec::new(),
            calls: RefCell::default(),
        }
    }

    pub fn locates(&mut self, rule: &Rule, answer: Result<Vec<PathBuf>, PortError>) {
        self.locations.push((rule.location.clone(), answer));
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
}

impl UsageMeter for Fakes {
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        let path = target.as_path();
        self.record(Call::Measure(path.to_owned()));
        answer(&self.disk.measurements, path, "measure")
    }

    fn size_for_display(&self, dir: &Path) -> Result<Bytes, PortError> {
        self.record(Call::SizeForDisplay(dir.to_owned()));
        answer(&self.disk.sizes, dir, "size_for_display")
    }
}

impl RunningApps for Fakes {
    fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
        self.record(Call::AnyRunning(names.to_vec()));
        match &self.system.running_error {
            Some(error) => Err(error.clone()),
            None => Ok(names.iter().any(|name| self.system.running.contains(name))),
        }
    }
}

impl DiskSpace for Fakes {
    fn available(&self) -> Result<Bytes, PortError> {
        panic!("unexpected call of available");
    }

    fn has_snapshots(&self) -> Result<bool, PortError> {
        self.record(Call::HasSnapshots);
        self.system.snapshots.clone()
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
