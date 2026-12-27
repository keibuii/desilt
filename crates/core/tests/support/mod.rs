//! Fake ports and ready-made rules. Nothing here touches the disk.
//!
//! Every call is recorded, so that a test can show that something was not measured, and a call
//! that was not prepared panics. [`Fakes::new`] and [`Fakes::locates`] prepare the answers of an
//! idle Mac. The ports that write are fakes too, and record into the same list, so that the
//! order of all calls can be compared.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use desilt_core::clean::{Outcome, Status};
use desilt_core::guard::{
    ApprovedPath, ClearedFolder, ClearedPath, FileIdentity, PathFacts, Policy,
};
use desilt_core::plan::Step;
use desilt_core::ports::{
    CacheLocator, DiskSpace, DisplaySize, FoundFolders, Git, Journal, Measurement, Measuring,
    Named, PathInspector, PortError, Prechecks, ProjectFinder, ReadPorts, Remover, RunningApps,
    ToolRunner, UsageMeter, WritePorts,
};
use desilt_core::rule::{self, FolderSigns, Location, OwnerCommand, Precheck, Rule, Verified};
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
        project_roots: Vec::new(),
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

/// The second rule of uv, which asks for the same folder and keeps what is still in use.
pub fn uv_unused_rule() -> Rule {
    let action =
        "action.command = { program = \"uv\", args = [\"cache\", \"prune\"], partial = true }";
    let location = "location.ask = { program = \"uv\", args = [\"cache\", \"dir\"] }";
    let precheck = "precheck = \"uv-link-mode-not-symlink\"";
    parse("uv-cache-unused", action, location, precheck)
}

/// A command that keeps part of its cache.
pub fn pnpm_rule() -> Rule {
    let action =
        "action.command = { program = \"pnpm\", args = [\"store\", \"prune\"], partial = true }";
    let location = "location.ask = { program = \"pnpm\", args = [\"store\", \"path\"] }";
    let precheck = "precheck = \"pnpm-12.23-or-later\"";
    parse("pnpm-store", action, location, precheck)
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
        contains_repository: false,
        last_changed: None,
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
    Find(PathBuf),
    Entries(PathBuf),
    RepositoryOf(PathBuf),
    SeesAny(PathBuf, Vec<PathBuf>),
    AnyRunning(Vec<String>),
    AnyRunningFrom(Vec<PathBuf>),
    AnyWorkingIn(Vec<String>, PathBuf),
    Passes(Precheck),
    HasSnapshots,
    Available,
    Started(PathBuf),
    Trash(PathBuf),
    Delete(PathBuf),
    TrashFolder(PathBuf),
    DeleteFolder(PathBuf),
    Run(OwnerCommand, PathBuf),
    Finished(PathBuf, Status),
}

type Answers<T> = HashMap<PathBuf, Result<T, PortError>>;

/// What the fake disk says, by path.
#[derive(Default)]
pub struct Disk {
    pub facts: Answers<PathFacts>,
    pub measurements: Answers<Measurement>,
    pub children: Answers<Vec<PathBuf>>,
    pub sizes: Answers<DisplaySize>,
    /// What a search below a root finds.
    pub found: Answers<FoundFolders>,
    pub entries: Answers<Vec<Named>>,
    /// The repository around a folder, by the folder.
    pub repositories: Answers<Option<PathBuf>>,
    /// Whether Git sees a file in a folder, by the folder. An error about one folder is the
    /// answer about all that are asked together.
    pub seen_by_git: Answers<bool>,
}

/// What the fake system says.
pub struct System {
    /// Whether any of these names is running, by the names asked about.
    pub running: HashMap<Vec<String>, Result<bool, PortError>>,
    /// Whether a program runs from inside a folder that `used` does not name. `None`, here and
    /// below, makes the call unexpected.
    pub in_use: Option<Result<bool, PortError>>,
    /// Whether a program runs from inside a folder, by the folder.
    pub used: Answers<bool>,
    /// Whether a program works in a project, by the project.
    pub working: Answers<bool>,
    pub precheck: Option<Result<bool, PortError>>,
    pub snapshots: Option<Result<bool, PortError>>,
    pub available: Option<Result<Bytes, PortError>>,
    /// Whether the start of a step can be written to the log.
    pub log: Result<(), PortError>,
    /// The folders whose removal fails, by path.
    pub stuck: HashMap<PathBuf, PortError>,
    /// Where a build folder lies in the Trash afterwards, by the folder.
    pub trashed: HashMap<PathBuf, PathBuf>,
}

pub struct Fakes {
    pub disk: Disk,
    pub system: System,
    locations: Vec<(Location, Result<Vec<PathBuf>, PortError>)>,
    calls: RefCell<Vec<Call>>,
    begun: RefCell<Vec<Vec<PathBuf>>>,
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
                in_use: Some(Ok(false)),
                used: HashMap::new(),
                working: HashMap::new(),
                precheck: None,
                snapshots: Some(Ok(false)),
                available: None,
                log: Ok(()),
                stuck: HashMap::new(),
                trashed: HashMap::new(),
            },
            locations: Vec::new(),
            calls: RefCell::default(),
            begun: RefCell::default(),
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

    /// Replaces the answer for the cache of this rule.
    pub fn relocates(&mut self, rule: &Rule, answer: Result<Vec<PathBuf>, PortError>) {
        self.locations.retain(|(known, _)| known != &rule.location);
        self.locates(rule, answer);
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
            projects: self,
            meter: self,
            apps: self,
            space: self,
            prechecks: self,
            git: self,
        }
    }

    pub fn write(&self) -> WritePorts<'_> {
        WritePorts {
            remover: self,
            tools: self,
            journal: self,
        }
    }

    /// Forgets the calls made so far, such as those of the survey.
    pub fn forget_calls(&self) {
        self.calls.borrow_mut().clear();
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

    /// What was begun to be measured together, each time.
    pub fn begun(&self) -> Vec<Vec<PathBuf>> {
        self.begun.borrow().clone()
    }

    fn record(&self, call: Call) {
        self.calls.borrow_mut().push(call);
    }

    fn remove(&self, call: Call, path: &Path) -> Result<(), PortError> {
        self.record(call);
        self.system.stuck.get(path).cloned().map_or(Ok(()), Err)
    }
}

fn answer<T: Clone>(answers: &Answers<T>, path: &Path, call: &str) -> Result<T, PortError> {
    let Some(answer) = answers.get(path) else {
        panic!("unexpected {call} of {path:?}");
    };
    answer.clone()
}

/// Whether one of the folders is, unless nobody can tell about one of them.
fn any(
    folders: &[PathBuf],
    is: impl Fn(&Path) -> Result<bool, PortError>,
) -> Result<bool, PortError> {
    let answers = folders.iter().map(|folder| is(folder));
    answers
        .collect::<Result<Vec<_>, _>>()
        .map(|all| all.contains(&true))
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

impl ProjectFinder for Fakes {
    fn find(&self, root: &Path, _: &[FolderSigns]) -> Result<FoundFolders, PortError> {
        self.record(Call::Find(root.to_owned()));
        answer(&self.disk.found, root, "find")
    }

    fn entries(&self, dir: &Path) -> Result<Vec<Named>, PortError> {
        self.record(Call::Entries(dir.to_owned()));
        answer(&self.disk.entries, dir, "entries")
    }
}

impl Git for Fakes {
    fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError> {
        self.record(Call::RepositoryOf(folder.to_owned()));
        answer(&self.disk.repositories, folder, "repository_of")
    }

    fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError> {
        self.record(Call::SeesAny(repository.to_owned(), folders.to_vec()));
        any(folders, |folder| {
            answer(&self.disk.seen_by_git, folder, "sees_any")
        })
    }
}

impl UsageMeter for Fakes {
    fn measure(&self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        let path = target.as_path();
        self.record(Call::Measure(path.to_owned()));
        answer(&self.disk.measurements, path, "measure")
    }

    fn measure_together<'a>(&'a self, targets: Vec<ApprovedPath>) -> Box<dyn Measuring + 'a> {
        let path = |target: &ApprovedPath| target.as_path().to_owned();
        let left: Vec<_> = targets.iter().map(path).collect();
        self.begun.borrow_mut().push(left.clone());
        Box::new(Begun { fakes: self, left })
    }

    fn size_for_display(&self, dir: &Path) -> Result<DisplaySize, PortError> {
        self.record(Call::SizeForDisplay(dir.to_owned()));
        answer(&self.disk.sizes, dir, "size_for_display")
    }
}

/// Measurements that a survey began, without the folders it has asked for since.
struct Begun<'a> {
    fakes: &'a Fakes,
    left: Vec<PathBuf>,
}

impl Measuring for Begun<'_> {
    fn finish(&mut self, target: &ApprovedPath) -> Result<Measurement, PortError> {
        let begun = self.left.iter().position(|path| path == target.as_path());
        let Some(begun) = begun else {
            panic!("{target:?} was not begun, or was asked for before");
        };
        self.left.remove(begun);
        self.fakes.measure(target)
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
        any(folders, |folder| match &self.system.in_use {
            Some(others) if !self.system.used.contains_key(folder) => others.clone(),
            _ => answer(&self.system.used, folder, "any_running_from"),
        })
    }

    fn any_working_in(&self, names: &[String], project: &Path) -> Result<bool, PortError> {
        self.record(Call::AnyWorkingIn(names.to_vec(), project.to_owned()));
        answer(&self.system.working, project, "any_working_in")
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

impl Remover for Fakes {
    fn trash_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        let path = target.as_path();
        self.remove(Call::Trash(path.to_owned()), path)
    }

    fn delete_contents(&self, target: ClearedPath) -> Result<(), PortError> {
        let path = target.as_path();
        self.remove(Call::Delete(path.to_owned()), path)
    }

    fn trash_folder(&self, target: ClearedFolder) -> Result<Option<PathBuf>, PortError> {
        let path = target.as_path();
        self.remove(Call::TrashFolder(path.to_owned()), path)?;
        Ok(self.system.trashed.get(path).cloned())
    }

    fn delete_folder(&self, target: ClearedFolder) -> Result<(), PortError> {
        let path = target.as_path();
        self.remove(Call::DeleteFolder(path.to_owned()), path)
    }
}

impl ToolRunner for Fakes {
    fn run(&self, command: &OwnerCommand, target: ClearedPath) -> Result<(), PortError> {
        let path = target.as_path();
        self.remove(Call::Run(command.clone(), path.to_owned()), path)
    }
}

impl Journal for Fakes {
    fn started(&self, step: &Step) -> Result<(), PortError> {
        self.record(Call::Started(step.target.as_path().to_owned()));
        self.system.log.clone()
    }

    fn finished(&self, outcome: &Outcome) {
        let path = outcome.target.as_path().to_owned();
        self.record(Call::Finished(path, outcome.status.clone()));
    }
}
