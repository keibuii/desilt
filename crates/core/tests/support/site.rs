//! A made-up Mac with projects, for the tests about build folders. Nothing here touches the disk.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use desilt_core::guard::{PathFacts, Policy, Refusal};
use desilt_core::ports::{FoundFolders, Measurement, Named, NamedKind, PortError};
use desilt_core::projects::{BuildFolder, ProjectSurvey, RootProblem, survey};
use desilt_core::rule::{ProjectRule, Verified, parse_project};
use desilt_core::survey::Hold;

use crate::support::{Call, Fakes, facts, measurement, policy};

pub const ROOT: &str = "/Users/u/code";

pub fn code(below: &str) -> PathBuf {
    Path::new(ROOT).join(below)
}

pub fn rule(id: &str, folder: &str, again: &str) -> ProjectRule {
    let text = format!(
        r#"
id = "{id}"

[folder]
{folder}

[safety]
running = ["{id}-app"]

[text]
name = "A build folder"
made_by = "A tool"
recreated_by = "It is built again"
cost = "The next build takes longer"
{again}
"#
    );
    parse_project(id, &text).unwrap_or_else(|error| panic!("bad sample rule {id}: {error}"))
}

/// One `[[again]]` table. `needs` are its `file` and its `mark`.
pub fn again(command: &str, needs: &str, verified: &str) -> String {
    format!(
        "\n[[again]]\ncommand = \"{command}\"\n{needs}\nsource = \"https://example.com\"\n\
         verified = \"{verified}\"\n"
    )
}

pub const TRIED: &str = "Tool 1.0, macOS 27, 2026-12-27";

/// `build` beside `tool.toml`, which asks for every kind of evidence. Another tool leaves the same
/// mark, and has a lockfile of its own.
pub fn tool() -> ProjectRule {
    let folder = r#"
names = ["build"]
beside = [["tool.toml"]]
marks = [".tool"]
known = [".tool", "state", "out/", "lib-*/", "share/man/"]
known_folders_with = [".lock"]
"#;
    let way = |command: &str, lockfile: &str| {
        let needs = format!("file = \"{lockfile}\"\nmark = \"state\"");
        again(command, &needs, TRIED)
    };
    let ways = way("tool install", "tool.lock") + &way("other install", "other.lock");
    rule("tool", folder, &ways)
}

pub fn file(name: &str) -> Named {
    Named {
        name: name.into(),
        kind: NamedKind::File,
    }
}

pub fn folder(name: &str) -> Named {
    Named {
        name: name.into(),
        kind: NamedKind::Folder,
    }
}

/// A Mac with projects in the only folder that the user named, and the rules to look with.
pub struct Site {
    pub fakes: Fakes,
    pub rules: Vec<ProjectRule>,
    pub policy: Policy,
}

pub type Surveyed = Result<ProjectSurvey, (PathBuf, RootProblem)>;

impl Site {
    /// Nothing is found, and a question that is not prepared for a folder panics.
    pub fn empty() -> Site {
        let mut fakes = Fakes::new();
        fakes.system.in_use = None;
        let policy = Policy {
            project_roots: vec![PathBuf::from(ROOT)],
            ..policy()
        };
        let nothing = Ok(FoundFolders::default());
        fakes.disk.found.insert(PathBuf::from(ROOT), nothing);
        let listing = Ok(Vec::new());
        fakes.disk.entries.insert(PathBuf::from(ROOT), listing);
        Site {
            fakes,
            rules: vec![tool()],
            policy,
        }
    }

    /// `app/build`, for which all evidence is there.
    pub fn ready() -> Site {
        let mut site = Site::empty();
        site.add("app");
        site
    }

    /// `app/<name>` under this rule, which holds `inside` and has `beside` next to it.
    pub fn of(rule: ProjectRule, name: &str, beside: &[Named], inside: &[Named]) -> Site {
        let mut site = Site::empty();
        site.rules = vec![rule];
        site.put(&app().join(name), beside, inside);
        site
    }

    /// Adds `<project>/build` with all evidence, in a repository of its own.
    pub fn add(&mut self, project: &str) -> PathBuf {
        let build = code(project).join("build");
        let beside = [file("tool.toml"), file("tool.lock"), folder("build")];
        let inside = [file(".tool"), folder("out"), file("state")];
        self.put(&build, &beside, &inside);
        build
    }

    /// Has `path` found. The folder around it is a repository, and nothing speaks against
    /// removing it but what the names say.
    pub fn put(&mut self, path: &Path, beside: &[Named], inside: &[Named]) {
        self.find(path);
        let (path, parent) = (path.to_owned(), path.parent().unwrap().to_owned());
        let disk = &mut self.fakes.disk;
        disk.entries.insert(parent.clone(), Ok(beside.to_vec()));
        disk.entries.insert(path.clone(), Ok(inside.to_vec()));
        disk.facts.insert(path.clone(), Ok(facts(&path)));
        let measured = Ok(measurement(1_000_000));
        disk.measurements.insert(path.clone(), measured);
        let repository = Ok(Some(parent.clone()));
        disk.repositories.insert(path.clone(), repository);
        disk.seen_by_git.insert(path.clone(), Ok(false));
        self.fakes.system.used.insert(path, Ok(false));
        self.fakes.system.working.insert(parent, Ok(false));
    }

    /// Has `folder` lie in this repository, with nothing in the folders between the two but these.
    pub fn move_into(&mut self, repository: &Path, folder: &Path) {
        let disk = &mut self.fakes.disk;
        let around = Ok(Some(repository.to_owned()));
        disk.repositories.insert(folder.to_owned(), around);
        for above in folder.ancestors().skip(2) {
            if above.starts_with(repository) {
                let nothing = Ok(Vec::new());
                disk.entries.entry(above.to_owned()).or_insert(nothing);
            }
        }
        let working = &mut self.fakes.system.working;
        working.insert(repository.to_owned(), Ok(false));
    }

    pub fn find(&mut self, folder: &Path) {
        let found = self.fakes.disk.found.get_mut(Path::new(ROOT)).unwrap();
        found.as_mut().unwrap().folders.push(folder.to_owned());
    }

    pub fn change_facts(&mut self, change: impl FnOnce(&mut PathFacts)) {
        let mut changed = facts(&build());
        change(&mut changed);
        self.fakes.disk.facts.insert(build(), Ok(changed));
    }

    pub fn change_measurement(&mut self, change: impl FnOnce(&mut Measurement)) {
        let measured = self.fakes.disk.measurements.get_mut(&build()).unwrap();
        change(measured.as_mut().unwrap());
    }

    pub fn listing(&mut self, dir: &Path) -> &mut Vec<Named> {
        let listing = self.fakes.disk.entries.get_mut(dir).unwrap();
        listing.as_mut().unwrap()
    }

    pub fn lose(&mut self, dir: &Path, name: &str) {
        let listing = self.listing(dir);
        let before = listing.len();
        listing.retain(|named| named.name != name);
        assert_eq!(listing.len() + 1, before, "{name}");
    }

    pub fn cannot_list(&mut self, dir: &Path, error: PortError) {
        self.fakes.disk.entries.insert(dir.to_owned(), Err(error));
    }

    pub fn survey(&self) -> Surveyed {
        survey(&self.rules, &self.policy, &self.fakes.read())
    }

    pub fn folders(&self) -> Vec<BuildFolder> {
        self.survey().unwrap().folders
    }

    /// The only folder of the survey.
    pub fn only(&self) -> BuildFolder {
        let mut folders = self.folders();
        assert_eq!(folders.len(), 1);
        folders.remove(0)
    }

    /// The hold of each folder, by its project, in the order of their names.
    pub fn holds(&self) -> Vec<(String, Option<Hold>)> {
        let project = |path: &Path| {
            let project = path.parent().unwrap().strip_prefix(ROOT).unwrap();
            project.to_str().unwrap().to_owned()
        };
        let folders = self.folders().into_iter();
        let mut holds: Vec<_> = folders
            .map(|folder| (project(&folder.path), folder.hold))
            .collect();
        holds.sort_by(|one, other| one.0.cmp(&other.0));
        holds
    }
}

pub fn app() -> PathBuf {
    code("app")
}

pub fn build() -> PathBuf {
    code("app/build")
}

pub fn denied() -> Hold {
    Hold::Unreadable(PortError::Denied)
}

pub fn odd() -> PortError {
    PortError::Other("odd".to_owned())
}

/// The questions about a folder, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Approve,
    Measure,
    Evidence,
    Git,
    Use,
    Project,
}

/// One piece of evidence, by how it can be missing.
#[derive(Clone)]
pub struct Piece {
    /// The last question that is asked when it is missing.
    pub step: Step,
    pub lose: fn(&mut Site),
    pub hold: Hold,
}

pub fn piece(step: Step, hold: Hold, lose: fn(&mut Site)) -> Piece {
    Piece { step, lose, hold }
}

pub fn pieces_about_the_path() -> Vec<Piece> {
    let refused = |refusal, lose| piece(Step::Approve, Hold::Refused(refusal), lose);
    vec![
        refused(Refusal::OutsideProjects, |site| {
            site.change_facts(|facts| facts.path = PathBuf::from("/Users/u/elsewhere/build"));
        }),
        refused(Refusal::Symlink, |site| {
            site.change_facts(|facts| facts.crosses_symlink = true);
        }),
        refused(Refusal::OtherVolume, |site| {
            site.change_facts(|facts| facts.identity.device = 2);
        }),
        refused(Refusal::NotOwned, |site| {
            site.change_facts(|facts| facts.owned_by_user = false);
        }),
        piece(Step::Approve, denied(), |site| {
            let denied = Err(PortError::Denied);
            site.fakes.disk.facts.insert(build(), denied);
        }),
        piece(Step::Measure, denied(), |site| {
            let denied = Err(PortError::Denied);
            site.fakes.disk.measurements.insert(build(), denied);
        }),
    ]
}

pub fn pieces_beside_and_inside() -> Vec<Piece> {
    let missing = |hold, lose| piece(Step::Evidence, hold, lose);
    vec![
        missing(denied(), |site| site.cannot_list(&app(), PortError::Denied)),
        missing(denied(), |site| {
            site.cannot_list(&build(), PortError::Denied);
        }),
        missing(Hold::NoMark, |site| site.lose(&build(), ".tool")),
        missing(denied(), |site| {
            site.listing(&build()).push(folder("closed"));
            site.cannot_list(&code("app/build/closed"), PortError::Denied);
        }),
        missing(Hold::Foreign("samples".to_owned()), |site| {
            site.listing(&build()).push(file("samples"));
        }),
        missing(Hold::Foreign("share/notes".to_owned()), |site| {
            site.listing(&build()).push(folder("share"));
            let inside = vec![folder("man"), folder("notes")];
            let entries = &mut site.fakes.disk.entries;
            entries.insert(code("app/build/share"), Ok(inside));
        }),
        // Of the other tool too, which a later piece adds.
        missing(Hold::NoRecord, |site| {
            let is_lockfile = |name: &OsStr| name == "tool.lock" || name == "other.lock";
            site.listing(&app())
                .retain(|named| !is_lockfile(&named.name));
        }),
        missing(Hold::OtherRecord, |site| site.lose(&build(), "state")),
        missing(Hold::SeveralRecords, |site| {
            site.listing(&app()).push(file("other.lock"));
        }),
        missing(Hold::NotVerified, |site| {
            site.rules[0].again[0].evidence.verified = Verified::Pending;
        }),
    ]
}

pub fn pieces_from_git_and_programs() -> Vec<Piece> {
    let git = |hold, lose| piece(Step::Git, hold, lose);
    vec![
        git(Hold::GitUnknown(odd()), |site| {
            site.fakes.disk.repositories.insert(build(), Err(odd()));
        }),
        git(Hold::GitUnknown(odd()), |site| {
            site.fakes.disk.seen_by_git.insert(build(), Err(odd()));
        }),
        git(Hold::SeenByGit, |site| {
            site.fakes.disk.seen_by_git.insert(build(), Ok(true));
        }),
        piece(Step::Use, Hold::InUse, |site| {
            site.fakes.system.used.insert(build(), Ok(true));
        }),
        piece(Step::Use, Hold::UseUnknown(odd()), |site| {
            site.fakes.system.used.insert(build(), Err(odd()));
        }),
        piece(Step::Project, Hold::ProjectInUse, |site| {
            site.fakes.system.working.insert(app(), Ok(true));
        }),
        piece(Step::Project, Hold::UseUnknown(odd()), |site| {
            site.fakes.system.working.insert(app(), Err(odd()));
        }),
        piece(
            Step::Project,
            Hold::Refused(Refusal::ContainsRepository),
            |site| site.change_measurement(|found| found.contains_repository = true),
        ),
        // Git passes over a folder that it cannot open, so its answer is not enough.
        piece(Step::Project, denied(), |site| {
            site.change_measurement(|found| found.unreadable = 1);
        }),
    ]
}

/// Every way in which one piece can be missing, in the order in which the reasons are given.
pub fn pieces() -> Vec<Piece> {
    [
        pieces_about_the_path(),
        pieces_beside_and_inside(),
        pieces_from_git_and_programs(),
    ]
    .concat()
}

/// `app/build` with a folder `custom` of its own, which holds `inside`.
pub fn with_custom(inside: &[Named]) -> Site {
    let mut site = Site::ready();
    site.listing(&build()).push(folder("custom"));
    let custom = code("app/build/custom");
    site.fakes.disk.entries.insert(custom, Ok(inside.to_vec()));
    site
}

/// `folder` under a rule in the shape of the one for sbt, which works in the folder around
/// `project`. It is in no repository, and no `java` works in the folders around it.
pub fn built_by_sbt(folder: &str, beside: &[Named]) -> Site {
    let signs = r#"
names = ["target"]
beside = [["build.sbt", "project/build.properties"]]
marks = ["streams/"]
"#;
    let mut sbt = rule("sbt", signs, &again("sbt compile", "", TRIED));
    sbt.running = vec!["java".to_owned()];
    let mut site = Site::empty();
    site.rules = vec![sbt];
    let target = code(folder);
    site.put(&target, beside, &[self::folder("streams")]);
    site.fakes
        .disk
        .repositories
        .insert(target.clone(), Ok(None));
    site.fakes.disk.seen_by_git.clear();
    for around in target.ancestors().skip(1) {
        let nothing = Ok(false);
        site.fakes.system.working.insert(around.to_owned(), nothing);
    }
    site
}

/// The folders that were listed, in order, without the ones that the user named.
pub fn listed(site: &Site) -> Vec<PathBuf> {
    let listed = |call| match call {
        Call::Entries(dir) if !site.policy.project_roots.contains(&dir) => Some(dir),
        _ => None,
    };
    site.fakes.calls().into_iter().filter_map(listed).collect()
}

/// Three folders in one repository, and a fourth in another.
pub fn monorepo() -> Site {
    let mut site = Site::empty();
    for project in ["mono/a", "mono/b", "mono/c"] {
        let build = site.add(project);
        site.move_into(&code("mono"), &build);
    }
    site.add("solo");
    site
}

pub fn builds(projects: &[&str]) -> Vec<PathBuf> {
    projects
        .iter()
        .map(|project| code(project).join("build"))
        .collect()
}

/// The projects that programs were asked about, with the names of the programs.
pub fn asked_projects(site: &Site) -> Vec<(Vec<String>, PathBuf)> {
    let asked = |call| match call {
        Call::AnyWorkingIn(names, project) => Some((names, project)),
        _ => None,
    };
    site.fakes.calls().into_iter().filter_map(asked).collect()
}
