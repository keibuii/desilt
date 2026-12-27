//! Every rule in `rules/projects`, against its `fixture.toml`, on a home in a temporary folder.
//!
//! The paths of a fixture all lie in `code`, the folder that is searched. `must_go` is what is in
//! the build folders that may be selected. `must_stay` is the rest, and what is beside a build
//! folder is there too. No home is a Git repository: the questions for Git have tests of their
//! own. As a rule that was never tried selects nothing, most tests take each as if it had been.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::slice;

use desilt_core::projects::{BuildFolder, survey};
use desilt_core::rule::{self, ProjectRule, Recipe, Sign, SignKind, Verified};
use desilt_core::survey::Hold;
use desilt_platform::MacPlatform;
use tempfile::TempDir;

use crate::tests::{Fixture, Idle, parse_fixture};

type Case = (ProjectRule, Fixture);

fn rules_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/projects")
}

/// Every folder of `rules/projects` as it is shipped, so that a new rule is tested without
/// changing this file.
fn shipped() -> Vec<Case> {
    let entries = fs::read_dir(rules_folder()).unwrap();
    let folders = entries.map(|entry| entry.unwrap());
    let mut folders: Vec<_> = folders
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    folders.sort();
    assert!(!folders.is_empty());
    let cases: Vec<Case> = folders.iter().map(|name| read_case(name)).collect();
    check_apart(&cases);
    cases
}

/// On one home the projects of two fixtures would mix, and one could hide what the other shows.
fn check_apart(cases: &[Case]) {
    let mut taken = BTreeMap::new();
    for (rule, fixture) in cases {
        for path in fixture.paths() {
            let project = path.split('/').nth(1).unwrap();
            let first = taken.entry(project).or_insert(&rule.id);
            assert_eq!(*first, &rule.id, "two fixtures have a project {project}");
        }
    }
}

fn read_case(name: &str) -> Case {
    let read = |file: &str| {
        let path = rules_folder().join(name).join(file);
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{name}/{file}: {error}"))
    };
    let rule = rule::parse_project(name, &read("rule.toml")).unwrap();
    let fixture = parse_fixture(name, &read("fixture.toml"));
    assert_eq!(fixture.reports, None, "{name}: `reports`");
    for path in fixture.paths() {
        let mut levels = path.split('/');
        assert_eq!(levels.next(), Some("code"), "{name}: {path}");
        let is_plain = levels.all(|level| !matches!(level, "" | "." | ".." | "~"));
        assert!(is_plain, "{name}: {path}");
    }
    for path in &fixture.must_go {
        assert!(split(&rule, path).is_some(), "{name}: {path}");
    }
    (rule, fixture)
}

/// The shipped rules as if removing had been tried with every one of their recipes.
fn tried() -> Vec<Case> {
    let mut cases = shipped();
    for recipe in cases.iter_mut().flat_map(|(rule, _)| &mut rule.again) {
        recipe.evidence.verified = Verified::On("only in this test".to_owned());
    }
    cases
}

/// The folder with a name of the rule that `below` lies in, and what comes after it.
fn split<'p>(rule: &ProjectRule, below: &'p str) -> Option<(&'p str, &'p str)> {
    rule.folder.names.iter().find_map(|name| {
        let start = below.find(&format!("/{name}/"))?;
        let (folder, inside) = below.split_at(start + 1 + name.len());
        Some((folder, inside.strip_prefix('/')?))
    })
}

/// `below` as it is seen from the folder with a name of the rule that it lies in.
fn inside<'p>(rule: &ProjectRule, below: &'p str) -> Option<&'p str> {
    split(rule, below).map(|(_, inside)| inside)
}

/// Whether a file at `path`, seen from a folder, puts what `sign` asks for into that folder.
fn brings(sign: &Sign, path: &str) -> bool {
    let (name, kind) = match path.split_once('/') {
        Some((name, _)) => (name, SignKind::Folder),
        None => (path, SignKind::File),
    };
    sign.kind == kind && rule::level_matches(&sign.pattern, OsStr::new(name))
}

/// `below` as it is seen from the project of each folder that must go, when it lies in that.
fn beside<'p>((rule, fixture): &Case, below: &'p str) -> Vec<&'p str> {
    let folders = fixture.must_go.iter().filter_map(|path| split(rule, path));
    let projects = folders.filter_map(|(folder, _)| folder.rsplit_once('/'));
    let from = |(project, _)| below.strip_prefix(project)?.strip_prefix('/');
    projects.filter_map(from).collect()
}

/// A home in a temporary folder of its own.
struct Home {
    _temp: TempDir,
    path: PathBuf,
}

impl Home {
    fn of(cases: &[Case]) -> Home {
        let temp = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(temp.path()).unwrap().join("home");
        let home = Home { _temp: temp, path };
        for below in cases.iter().flat_map(|(_, fixture)| fixture.paths()) {
            home.add(below);
        }
        home
    }

    /// The paths of one fixture but for those that `is_lost` names. The folders that must go are
    /// there even when nothing is left in them.
    fn without(case: &Case, is_lost: impl Fn(&str) -> bool) -> Home {
        let (rule, fixture) = case;
        let home = Home::of(&[]);
        let folders = fixture.must_go.iter().filter_map(|path| split(rule, path));
        for (folder, _) in folders {
            fs::create_dir_all(home.path.join(folder)).unwrap();
        }
        let (lost, kept): (Vec<&String>, Vec<_>) = fixture.paths().partition(|path| is_lost(path));
        assert!(!lost.is_empty(), "{}: nothing to lose", rule.id.0);
        for below in kept {
            home.add(below);
        }
        home
    }

    fn add(&self, below: &str) {
        let path = self.path.join(below);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    fn surveyed(&self, rules: &[ProjectRule]) -> Vec<BuildFolder> {
        let platform = MacPlatform::new(&self.path, "".into())
            .unwrap()
            .with_apps(Box::new(Idle));
        let roots = [self.path.join("code")];
        let policy = platform.policy_with_projects(&roots).unwrap();
        let found = survey(rules, &policy, &platform.read_ports()).unwrap();
        assert_eq!(found.unreadable, 0);
        found.folders
    }

    /// The folders that can be selected, from home on, each with the rule that takes it.
    fn selectable(&self, rules: &[ProjectRule]) -> Vec<(String, PathBuf)> {
        let found = self.surveyed(rules).into_iter();
        let free = found.filter(|folder| folder.hold.is_none());
        let named = free.map(|folder| {
            let below = folder.path.strip_prefix(&self.path).unwrap();
            (folder.rule.id.0, below.to_owned())
        });
        named.collect()
    }

    fn offers(&self, rule: &ProjectRule) -> usize {
        self.selectable(slice::from_ref(rule)).len()
    }
}

/// Whether exactly what must go lies in folders that can be selected by the rule it belongs to.
fn check_exactly(cases: &[Case]) {
    let rules: Vec<ProjectRule> = cases.iter().map(|(rule, _)| rule.clone()).collect();
    let selectable = Home::of(cases).selectable(&rules);
    for (rule, fixture) in cases {
        let id = &rule.id.0;
        let holds = |below: &str, by: &str| {
            let mut folders = selectable.iter();
            folders
                .any(|(taker, folder)| taker.contains(by) && Path::new(below).starts_with(folder))
        };
        for below in &fixture.must_go {
            assert!(holds(below, id), "{id} leaves {below}");
        }
        for below in &fixture.must_stay {
            assert!(!holds(below, ""), "{id}: {below} would go");
        }
    }
    // A folder that no `must_go` speaks for is one nobody meant.
    let must_go: Vec<&String> = cases.iter().flat_map(|(_, one)| &one.must_go).collect();
    for (id, folder) in &selectable {
        let is_meant = must_go
            .iter()
            .any(|below| Path::new(below).starts_with(folder));
        assert!(is_meant, "{id}: {folder:?}");
    }
}

#[test]
fn exactly_what_must_go_can_be_selected() {
    let cases = tried();
    for case in &cases {
        check_exactly(slice::from_ref(case));
    }
    check_exactly(&cases);
}

#[test]
fn nothing_can_be_selected_with_the_rules_as_they_are_shipped() {
    let cases = shipped();
    let rules: Vec<ProjectRule> = cases.iter().map(|(rule, _)| rule.clone()).collect();
    let home = Home::of(&cases);

    // Trying a rule on a throwaway machine is what changes this.
    assert_eq!(home.selectable(&rules), []);
    let found = home.surveyed(&rules);
    for (rule, fixture) in &cases {
        for (folder, _) in fixture.must_go.iter().filter_map(|path| split(rule, path)) {
            let mut same = found
                .iter()
                .filter(|one| one.path == home.path.join(folder));
            let hold = same.next().map(|one| one.hold.clone());
            assert_eq!(hold, Some(Some(Hold::NotVerified)), "{folder}");
        }
    }
}

/// The rule with this as the only way to make the folder again.
fn only_by(rule: &ProjectRule, recipe: &Recipe) -> ProjectRule {
    ProjectRule {
        again: vec![recipe.clone()],
        ..rule.clone()
    }
}

#[test]
fn every_recipe_is_met_by_a_fixture_and_needs_its_file_and_its_mark() {
    for case in tried() {
        let (rule, _) = &case;
        let home = Home::of(slice::from_ref(&case));
        for recipe in &rule.again {
            let alone = only_by(rule, recipe);
            let about = format!("{}: {recipe:?}", rule.id.0);
            assert_ne!(home.offers(&alone), 0, "{about}");
            if let Some(file) = &recipe.file {
                let is_file = |below: &str| beside(&case, below).contains(&file.as_str());
                assert_eq!(Home::without(&case, is_file).offers(&alone), 0, "{about}");
            }
            if let Some(mark) = &recipe.mark {
                let is_mark = |below: &str| inside(rule, below) == Some(mark);
                assert_eq!(Home::without(&case, is_mark).offers(&alone), 0, "{about}");
            }
        }
    }
}

/// The rule with one of its signs alone where one of several is enough. Each has to be enough.
fn with_one_sign_each(rule: &ProjectRule) -> Vec<ProjectRule> {
    let mut narrowed = Vec::new();
    let mut narrow = |change: &dyn Fn(&mut ProjectRule)| {
        let mut one = rule.clone();
        change(&mut one);
        narrowed.push(one);
    };
    for name in &rule.folder.names {
        narrow(&|one| one.folder.names = vec![name.clone()]);
    }
    for mark in &rule.folder.marks {
        narrow(&|one| one.folder.marks = vec![mark.clone()]);
    }
    for (group, signs) in rule.folder.beside.iter().enumerate() {
        for sign in signs {
            narrow(&|one| one.folder.beside[group] = vec![sign.clone()]);
        }
    }
    narrowed
}

/// The rule without one of the names it knows. Each has to be missed.
fn with_one_name_less(rule: &ProjectRule) -> Vec<ProjectRule> {
    let Some(known) = &rule.folder.known else {
        return Vec::new();
    };
    let entries = (0..known.entries.len()).map(|at| {
        let mut less = known.clone();
        less.entries.remove(at);
        less
    });
    let folders_with = (0..known.folders_with.len()).map(|at| {
        let mut less = known.clone();
        less.folders_with.remove(at);
        less
    });
    let with = |less| {
        let mut one = rule.clone();
        one.folder.known = Some(less);
        one
    };
    entries.chain(folders_with).map(with).collect()
}

/// A sign that is in no fixture would never be looked at by the other tests, however wide or
/// misspelled it is.
#[test]
fn every_sign_of_a_rule_is_met_by_its_fixture() {
    for case in tried() {
        let (rule, _) = &case;
        let home = Home::of(slice::from_ref(&case));
        for one in with_one_sign_each(rule) {
            assert_ne!(home.offers(&one), 0, "{}: {:?}", rule.id.0, one.folder);
        }
        let all = home.offers(rule);
        for one in with_one_name_less(rule) {
            assert!(home.offers(&one) < all, "{}: {:?}", rule.id.0, one.folder);
        }
    }
}

#[test]
fn nothing_can_be_selected_without_a_mark() {
    for case in tried() {
        let (rule, _) = &case;
        let marks = &rule.folder.marks;
        if marks.is_empty() {
            continue;
        }
        let is_mark = |below: &str| {
            let inside = inside(rule, below);
            inside.is_some_and(|inside| marks.iter().any(|mark| brings(mark, inside)))
        };
        let home = Home::without(&case, is_mark);
        assert_eq!(home.selectable(slice::from_ref(rule)), []);
    }
}

#[test]
fn nothing_can_be_selected_without_what_has_to_be_beside_it() {
    for case in tried() {
        let (rule, _) = &case;
        for group in &rule.folder.beside {
            let is_beside = |below: &str| {
                let mut seen = beside(&case, below).into_iter();
                seen.any(|path| group.iter().any(|sign| brings(sign, path)))
            };
            let home = Home::without(&case, is_beside);
            let left = home.selectable(slice::from_ref(rule));
            assert_eq!(left, [], "without {group:?}");
        }
    }
}

#[test]
fn a_folder_with_something_unknown_in_it_is_held() {
    for case in tried() {
        let (rule, fixture) = &case;
        if rule.folder.known.is_none() {
            continue;
        }
        let home = Home::of(slice::from_ref(&case));
        let built = fixture.must_go.iter().filter_map(|path| split(rule, path));
        let built: Vec<PathBuf> = built.map(|(folder, _)| home.path.join(folder)).collect();
        for (folder, _) in fixture.must_go.iter().filter_map(|path| split(rule, path)) {
            home.add(&format!("{folder}/samples/x"));
        }

        let found = home.surveyed(slice::from_ref(rule));

        let mine = found.iter().filter(|folder| built.contains(&folder.path));
        let holds: Vec<_> = mine.map(|folder| folder.hold.clone()).collect();
        assert!(!holds.is_empty());
        let foreign = Some(Hold::Foreign("samples".to_owned()));
        assert!(holds.iter().all(|hold| *hold == foreign), "{holds:?}");
        assert_eq!(home.selectable(slice::from_ref(rule)), []);
    }
}

/// Every fixture has a folder that is called like the one the tool makes, but is somebody's own.
#[test]
fn a_folder_that_is_only_called_so_is_not_taken_for_the_tool_s() {
    for case in tried() {
        let (rule, fixture) = &case;
        let home = Home::of(slice::from_ref(&case));
        let found = home.surveyed(slice::from_ref(rule));
        let is_the_tool_s = |folder: &str| {
            let mut same = found
                .iter()
                .filter(|one| one.path == home.path.join(folder));
            same.any(|one| one.hold != Some(Hold::NoMark))
        };
        let mut called_so = fixture
            .must_stay
            .iter()
            .filter_map(|path| split(rule, path));
        let has_one = called_so.any(|(folder, _)| !is_the_tool_s(folder));
        assert!(has_one, "{}", rule.id.0);
    }
}
