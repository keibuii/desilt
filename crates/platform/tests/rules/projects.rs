//! Every rule in `rules/projects`, against its `fixture.toml`, on a home in a temporary folder.
//!
//! The paths of a fixture all lie in `code`, the folder that is searched. `must_go` is what is in
//! the build folders that may be selected. `must_stay` is the rest, and what is beside a build
//! folder is there too. `commands` is what makes the build folders of each project again. No home
//! is a Git repository: the questions for Git have tests of their own. As a rule that was never
//! tried selects nothing, most tests take each as if it had been.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::slice;

use desilt_core::projects::{BuildFolder, survey};
use desilt_core::rule::{self, Evidence, PartSigns, ProjectRule, Recipe, Sign, SignKind, Verified};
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
            let project = project(path);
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
    let mut projects: Vec<&str> = fixture.must_go.iter().map(|path| project(path)).collect();
    projects.sort_unstable();
    projects.dedup();
    assert!(
        projects.iter().eq(fixture.commands.keys()),
        "{name}: `commands`"
    );
    (rule, fixture)
}

/// The project that a path of a fixture lies in.
fn project(below: &str) -> &str {
    below.split('/').nth(1).unwrap()
}

/// The shipped rules as if removing had been tried with every one of their recipes, and with
/// parts alone.
fn tried() -> Vec<Case> {
    let mut cases = shipped();
    for (rule, _) in &mut cases {
        rule.again
            .iter_mut()
            .for_each(|way| try_it(&mut way.evidence));
        rule.parts
            .iter_mut()
            .for_each(|parts| try_it(&mut parts.evidence));
    }
    cases
}

fn try_it(evidence: &mut Evidence) {
    evidence.verified = Verified::On("only in this test".to_owned());
}

/// The ways to make a folder again that removing was tried with on a throwaway machine, and that
/// are therefore unlocked as shipped. Each is a rule and what its `rule.toml` says of the way: its
/// `file`, `folder` and `mark`, empty where it has none. Whoever unlocks a way, or locks one again,
/// has to say so here as well.
const UNLOCKED: &[[&str; 4]] = &[
    ["cargo-target", "", "", ""],
    ["maven-target", "", "", ""],
    ["next-build", "", "", ""],
    ["node-modules", "bun.lock", "", ""],
    [
        "node-modules",
        "npm-shrinkwrap.json",
        "",
        ".package-lock.json",
    ],
    [
        "node-modules",
        "package-lock.json",
        "",
        ".package-lock.json",
    ],
    ["node-modules", "pnpm-lock.yaml", "", ".modules.yaml"],
    ["node-modules", "yarn.lock", "", ".yarn-integrity"],
    ["node-modules", "yarn.lock", "", ".yarn-state.yml"],
    ["python-venv", "requirements.txt", ".venv", ""],
    ["python-venv", "requirements.txt", "venv", ""],
    ["python-venv", "uv.lock", ".venv", ""],
    ["sbt-target", "", "", ""],
];

/// The rules of which parts alone were removed on a throwaway machine, and that are therefore
/// unlocked for that as well. As with [`UNLOCKED`], a change has to be made here too.
const UNLOCKED_PARTS: &[&str] = &["cargo-target"];

fn may_go_in_part(rule: &ProjectRule) -> bool {
    UNLOCKED_PARTS.contains(&rule.id.0.as_str())
}

/// `recipe` as [`UNLOCKED`] names it.
fn way<'r>(rule: &'r ProjectRule, recipe: &'r Recipe) -> [String; 4] {
    let text = |text: &'r Option<String>| text.clone().unwrap_or_default();
    let mark = recipe.mark.as_ref().map(|mark| match mark.kind {
        SignKind::File => mark.pattern.clone(),
        SignKind::Folder => format!("{}/", mark.pattern),
    });
    let mark = mark.unwrap_or_default();
    [
        rule.id.0.clone(),
        text(&recipe.file),
        text(&recipe.folder),
        mark,
    ]
}

fn is_unlocked(way: &[String; 4]) -> bool {
    UNLOCKED.iter().any(|known| way == known)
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

    fn selectable(&self, rules: &[ProjectRule]) -> Vec<Offer> {
        let found = self.surveyed(rules).into_iter();
        let free = found.filter(|folder| folder.hold.is_none());
        let offers = free.map(|folder| Offer {
            rule: folder.rule.id.0,
            folder: self.below(&folder.path),
            targets: folder
                .targets
                .iter()
                .map(|target| self.below(target.path.as_path()))
                .collect(),
            command: folder.recipe.unwrap().command,
        });
        offers.collect()
    }

    fn below(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.path).unwrap().to_owned()
    }

    fn offers(&self, rule: &ProjectRule) -> usize {
        self.selectable(slice::from_ref(rule)).len()
    }
}

/// A folder that can be selected.
#[derive(Debug, PartialEq)]
struct Offer {
    /// The one that takes it.
    rule: String,
    /// From home on.
    folder: PathBuf,
    /// What would go: the folder, or parts of it.
    targets: Vec<PathBuf>,
    command: String,
}

impl Offer {
    /// Whether `below` would go.
    fn holds(&self, below: &str) -> bool {
        let mut targets = self.targets.iter();
        targets.any(|target| Path::new(below).starts_with(target))
    }

    /// What the fixture says makes it again.
    fn expected<'f>(&self, fixture: &'f Fixture) -> Option<&'f String> {
        let project = project(self.folder.to_str().unwrap());
        fixture.commands.get(project)
    }
}

/// Whether exactly what must go lies in folders that can be selected by the rule it belongs to,
/// and is made again by the right command.
fn check_exactly(cases: &[Case]) {
    let rules: Vec<ProjectRule> = cases.iter().map(|(rule, _)| rule.clone()).collect();
    let offers = Home::of(cases).selectable(&rules);
    for (rule, fixture) in cases {
        let id = &rule.id.0;
        for below in &fixture.must_go {
            let offer = offers.iter().find(|offer| offer.holds(below));
            let offer = offer.unwrap_or_else(|| panic!("{id} leaves {below}"));
            assert_eq!(&offer.rule, id, "{below}");
            assert_eq!(Some(&offer.command), offer.expected(fixture), "{below}");
        }
        for below in &fixture.must_stay {
            let offer = offers.iter().find(|offer| offer.holds(below));
            assert_eq!(offer, None, "{id}: {below} would go");
        }
    }
    // A folder that no `must_go` speaks for is one nobody meant.
    let must_go: Vec<&String> = cases.iter().flat_map(|(_, one)| &one.must_go).collect();
    for target in offers.iter().flat_map(|offer| &offer.targets) {
        let mut must_go = must_go.iter();
        assert!(
            must_go.any(|below| Path::new(below).starts_with(target)),
            "{target:?}"
        );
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
fn exactly_the_ways_that_were_tried_are_unlocked_as_shipped() {
    let cases = shipped();
    let ways = cases
        .iter()
        .flat_map(|(rule, _)| rule.again.iter().map(move |recipe| (rule, recipe)));
    let tried = ways.filter(|(_, recipe)| recipe.evidence.verified != Verified::Pending);
    let mut tried: Vec<_> = tried.map(|(rule, recipe)| way(rule, recipe)).collect();
    let mut expected: Vec<_> = UNLOCKED.iter().map(|way| way.map(str::to_owned)).collect();
    tried.sort();
    expected.sort();

    assert_eq!(tried, expected);
    for (rule, _) in &cases {
        let verified = rule.parts.as_ref().map(|parts| &parts.evidence.verified);
        let was_tried = verified.is_some_and(|verified| *verified != Verified::Pending);
        assert_eq!(was_tried, may_go_in_part(rule), "{}", rule.id.0);
    }
}

#[test]
fn only_what_an_unlocked_way_makes_can_be_selected_as_shipped() {
    let cases = shipped();
    let rules: Vec<ProjectRule> = cases.iter().map(|(rule, _)| rule.clone()).collect();
    let home = Home::of(&cases);
    let found = home.surveyed(&rules);
    for (rule, fixture) in &cases {
        for (folder, _) in fixture.must_go.iter().filter_map(|path| split(rule, path)) {
            let mut same = found
                .iter()
                .filter(|one| one.path == home.path.join(folder));
            let one = same.next().unwrap_or_else(|| panic!("{folder}"));
            // Also of a folder that is held because nobody tried it, this is the way it would be.
            let way = way(rule, one.recipe.as_ref().unwrap());
            let is_unlocked = is_unlocked(&way) && (one.foreign.is_none() || may_go_in_part(rule));
            let hold = (!is_unlocked).then_some(Hold::NotVerified);
            assert_eq!(one.hold, hold, "{folder}: {way:?}");
        }
    }
    let free = found.iter().filter(|one| one.hold.is_none());
    for one in free {
        let way = way(&one.rule, one.recipe.as_ref().unwrap());
        assert!(is_unlocked(&way), "{}: {way:?}", one.path.display());
    }
}

/// The rule as if removing had been tried with this one of its recipes and no other.
fn with_one_tried(rule: &ProjectRule, at: usize) -> ProjectRule {
    let mut rule = rule.clone();
    for recipe in &mut rule.again {
        recipe.evidence.verified = Verified::Pending;
    }
    try_it(&mut rule.again[at].evidence);
    rule
}

/// A recipe that was tried opens the folders that it makes, and none that another one makes. For
/// each it needs its file and its mark.
#[test]
fn every_recipe_is_met_by_a_fixture_and_speaks_only_for_what_it_makes() {
    for case in shipped() {
        let (rule, fixture) = &case;
        let home = Home::of(slice::from_ref(&case));
        for (at, recipe) in rule.again.iter().enumerate() {
            let tried = with_one_tried(rule, at);
            let about = format!("{}: {recipe:?}", rule.id.0);
            let offers = home.selectable(slice::from_ref(&tried));
            assert!(!offers.is_empty(), "{about}");
            for offer in &offers {
                assert_eq!(offer.expected(fixture), Some(&recipe.command), "{about}");
            }
            if let Some(file) = &recipe.file {
                let is_file = |below: &str| beside(&case, below).contains(&file.as_str());
                assert_eq!(Home::without(&case, is_file).offers(&tried), 0, "{about}");
            }
            if let Some(mark) = &recipe.mark {
                let is_mark =
                    |below: &str| inside(rule, below).is_some_and(|path| brings(mark, path));
                assert_eq!(Home::without(&case, is_mark).offers(&tried), 0, "{about}");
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

/// The rule without one of the names it knows, and as if its folder went whole or not at all.
/// Each has to be missed.
fn with_one_name_less(rule: &ProjectRule) -> Vec<ProjectRule> {
    let Some(known) = &rule.folder.known else {
        return Vec::new();
    };
    let entries = (0..known.entries.len()).map(|at| {
        let mut less = known.clone();
        less.entries.remove(at);
        less
    });
    let parts = (0..known.parts.len()).map(|at| {
        let mut less = known.clone();
        less.parts.remove(at);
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
        one.parts = None;
        one
    };
    entries.chain(parts).chain(folders_with).map(with).collect()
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
        let mut whole = rule.clone();
        whole.parts = None;
        let all = home.offers(&whole);
        for one in with_one_name_less(rule) {
            assert!(home.offers(&one) < all, "{}: {:?}", rule.id.0, one.folder);
        }
    }
}

/// Each has to be enough to open the folder that something foreign keeps from going whole, and
/// without any of them that folder is held.
#[test]
fn every_sign_of_a_part_is_met_by_its_fixture() {
    for case in tried() {
        let (rule, _) = &case;
        let Some(parts) = &rule.parts else {
            continue;
        };
        let home = Home::of(slice::from_ref(&case));
        let mut one = rule.clone();
        one.parts = None;
        let whole = home.offers(&one);
        for sign in &parts.with {
            one.parts = Some(PartSigns {
                with: vec![sign.clone()],
                evidence: parts.evidence.clone(),
            });
            assert!(home.offers(&one) > whole, "{}: {sign:?}", rule.id.0);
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
        let mine: Vec<&BuildFolder> = mine.collect();
        assert!(!mine.is_empty());
        for folder in mine {
            // What goes in part names what is foreign, and that stays.
            let is_whole = folder
                .targets
                .iter()
                .any(|one| one.path.as_path() == folder.path);
            let foreign = match (&folder.hold, &folder.foreign) {
                (Some(Hold::Foreign(name)), None) => name,
                (None, Some(name)) if rule.parts.is_some() && !is_whole => name,
                other => panic!("{}: {other:?}", folder.path.display()),
            };
            assert_eq!(foreign, "samples");
        }
        for offer in home.selectable(slice::from_ref(rule)) {
            let samples = offer.folder.join("samples/x");
            assert!(!offer.holds(samples.to_str().unwrap()), "{offer:?}");
        }
    }
}

/// What Cargo, Maven and sbt make in a `target`. The rules are asked in this order.
const MADE: [(&str, &str, [&str; 2]); 3] = [
    ("cargo-target", "cargo build", ["CACHEDIR.TAG", "debug/app"]),
    (
        "maven-target",
        "mvn compile",
        ["classes/App.class", "maven-status/compile/created.lst"],
    ),
    (
        "sbt-target",
        "sbt compile",
        ["streams/out", "scala-3.7.4/zinc/inc_compile_3.zip"],
    ),
];

/// The only folder of a home with this in one `target`, beside the files of all three tools.
fn shared_target(inside: &[&str]) -> BuildFolder {
    let rules: Vec<ProjectRule> = tried().into_iter().map(|(rule, _)| rule).collect();
    let home = Home::of(&[]);
    for beside in ["Cargo.toml", "pom.xml", "build.sbt"] {
        home.add(&format!("code/app/{beside}"));
    }
    for made in inside {
        home.add(&format!("code/app/target/{made}"));
    }
    let mut found = home.surveyed(&rules);
    assert_eq!(found.len(), 1, "{inside:?}");
    found.remove(0)
}

#[test]
fn a_target_beside_the_files_of_three_tools_goes_by_what_is_in_it() {
    for (rule, command, made) in MADE {
        let found = shared_target(&made);
        assert_eq!(found.rule.id.0, rule);
        assert_eq!(found.hold, None, "{rule}");
        assert_eq!(found.recipe.unwrap().command, command);
    }
}

#[test]
fn a_target_that_two_tools_wrote_into_is_held() {
    for (first, second) in [(0, 1), (0, 2), (1, 2)] {
        let [(rule, _, one), (_, _, other)] = [MADE[first], MADE[second]];
        let found = shared_target(&[one, other].concat());
        assert_eq!(found.rule.id.0, rule);
        let is_foreign = matches!(&found.hold, Some(Hold::Foreign(_)));
        assert!(is_foreign, "{rule}: {:?}", found.hold);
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
