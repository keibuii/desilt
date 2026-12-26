//! The survey of build folders, and planning and removing them, against fake ports. Nothing here
//! can remove anything.

#[expect(dead_code, reason = "the fakes for caches are not used here")]
mod support;

// Clippy allows `unwrap` in test helpers only inside an item marked like this.
#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use super::support::{Call, Fakes, facts, measurement, policy};
    use desilt_core::clean::{Outcome, Status, execute};
    use desilt_core::guard::{PathFacts, Policy, Refusal};
    use desilt_core::plan::{Operation, Plan, Removal, Subject, build_for_projects};
    use desilt_core::ports::{
        FoundFolders, Git, Measurement, Named, NamedKind, PortError, ReadPorts,
    };
    use desilt_core::projects::{BuildFolder, ProjectSurvey, RootProblem, survey};
    use desilt_core::rule::{ProjectRule, RuleId, Verified, parse_project};
    use desilt_core::survey::Hold;
    use desilt_core::usage::{Bytes, CloneInfo, FileRecord, Usage};

    const ROOT: &str = "/Users/u/code";

    fn code(below: &str) -> PathBuf {
        Path::new(ROOT).join(below)
    }

    fn rule(id: &str, folder: &str, again: &str) -> ProjectRule {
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
    fn again(command: &str, needs: &str, verified: &str) -> String {
        format!(
            "\n[[again]]\ncommand = \"{command}\"\n{needs}\nsource = \"https://example.com\"\n\
             verified = \"{verified}\"\n"
        )
    }

    const TRIED: &str = "Tool 1.0, macOS 27, 2026-12-27";

    /// `build` beside `tool.toml`, which asks for every kind of evidence.
    fn tool() -> ProjectRule {
        let folder = r#"
names = ["build"]
beside = [["tool.toml"]]
marks = [".tool"]
known = [".tool", "state", "out/", "lib-*/"]
known_folders_with = [".lock"]
"#;
        let needs = "file = \"tool.lock\"\nmark = \"state\"";
        rule("tool", folder, &again("tool install", needs, TRIED))
    }

    /// Another tool that calls its folder `build`, beside `other.xml`.
    fn other() -> ProjectRule {
        let folder = r#"
names = ["build"]
beside = [["other.xml"]]
marks = ["classes/"]
known = ["classes/"]
"#;
        rule("other", folder, &again("other compile", "", TRIED))
    }

    /// In the shape of a Python environment: nothing has to be beside it.
    fn environment() -> ProjectRule {
        let folder = r#"
names = [".venv", "venv"]
marks = ["pyvenv.cfg"]
known = ["pyvenv.cfg", "bin/", "lib/"]
"#;
        let needs = "file = \"requirements.txt\"";
        rule("environment", folder, &again("pip install", needs, TRIED))
    }

    /// In the shape of the packages of Node: no mark, and anything may be inside.
    fn packages() -> ProjectRule {
        let folder = "names = [\"node_modules\"]\nbeside = [[\"package.json\"]]";
        let needs = "file = \"package-lock.json\"";
        rule("packages", folder, &again("npm ci", needs, TRIED))
    }

    fn file(name: &str) -> Named {
        Named {
            name: name.into(),
            kind: NamedKind::File,
        }
    }

    fn folder(name: &str) -> Named {
        Named {
            name: name.into(),
            kind: NamedKind::Folder,
        }
    }

    fn link(name: &str) -> Named {
        Named {
            name: name.into(),
            kind: NamedKind::Other,
        }
    }

    /// A Mac with projects in the only folder that the user named, and the rules to look with.
    struct Site {
        fakes: Fakes,
        rules: Vec<ProjectRule>,
        policy: Policy,
    }

    type Surveyed = Result<ProjectSurvey, (PathBuf, RootProblem)>;

    impl Site {
        /// Nothing is found, and a question that is not prepared for a folder panics.
        fn empty() -> Site {
            let mut fakes = Fakes::new();
            fakes.system.in_use = None;
            let policy = Policy {
                project_roots: vec![PathBuf::from(ROOT)],
                ..policy()
            };
            let nothing = Ok(FoundFolders::default());
            fakes.disk.found.insert(PathBuf::from(ROOT), nothing);
            Site {
                fakes,
                rules: vec![tool()],
                policy,
            }
        }

        /// `app/build`, for which all evidence is there.
        fn ready() -> Site {
            let mut site = Site::empty();
            site.add("app");
            site
        }

        /// `app/<name>` under this rule, which holds `inside` and has `beside` next to it.
        fn of(rule: ProjectRule, name: &str, beside: &[Named], inside: &[Named]) -> Site {
            let mut site = Site::empty();
            site.rules = vec![rule];
            site.put(&app().join(name), beside, inside);
            site
        }

        /// Adds `<project>/build` with all evidence, in a repository of its own.
        fn add(&mut self, project: &str) -> PathBuf {
            let build = code(project).join("build");
            let beside = [file("tool.toml"), file("tool.lock"), folder("build")];
            let inside = [file(".tool"), folder("out"), file("state")];
            self.put(&build, &beside, &inside);
            build
        }

        /// Has `path` found. The folder around it is a repository, and nothing speaks against
        /// removing it but what the names say.
        fn put(&mut self, path: &Path, beside: &[Named], inside: &[Named]) {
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

        fn find(&mut self, folder: &Path) {
            let found = self.fakes.disk.found.get_mut(Path::new(ROOT)).unwrap();
            found.as_mut().unwrap().folders.push(folder.to_owned());
        }

        fn change_facts(&mut self, change: impl FnOnce(&mut PathFacts)) {
            let mut changed = facts(&build());
            change(&mut changed);
            self.fakes.disk.facts.insert(build(), Ok(changed));
        }

        fn change_measurement(&mut self, change: impl FnOnce(&mut Measurement)) {
            let measured = self.fakes.disk.measurements.get_mut(&build()).unwrap();
            change(measured.as_mut().unwrap());
        }

        fn listing(&mut self, dir: &Path) -> &mut Vec<Named> {
            let listing = self.fakes.disk.entries.get_mut(dir).unwrap();
            listing.as_mut().unwrap()
        }

        fn lose(&mut self, dir: &Path, name: &str) {
            let listing = self.listing(dir);
            let before = listing.len();
            listing.retain(|named| named.name != name);
            assert_eq!(listing.len() + 1, before, "{name}");
        }

        fn cannot_list(&mut self, dir: &Path, error: PortError) {
            self.fakes.disk.entries.insert(dir.to_owned(), Err(error));
        }

        fn survey(&self) -> Surveyed {
            survey(&self.rules, &self.policy, &self.fakes.read())
        }

        fn folders(&self) -> Vec<BuildFolder> {
            self.survey().unwrap().folders
        }

        /// The only folder of the survey.
        fn only(&self) -> BuildFolder {
            let mut folders = self.folders();
            assert_eq!(folders.len(), 1);
            folders.remove(0)
        }

        /// The hold of each folder, by its project, in the order of their names.
        fn holds(&self) -> Vec<(String, Option<Hold>)> {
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

    fn app() -> PathBuf {
        code("app")
    }

    fn build() -> PathBuf {
        code("app/build")
    }

    fn denied() -> Hold {
        Hold::Unreadable(PortError::Denied)
    }

    fn odd() -> PortError {
        PortError::Other("odd".to_owned())
    }

    /// The questions about a folder, in their order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Step {
        Approve,
        Measure,
        Evidence,
        Git,
        Use,
        Project,
    }

    /// One piece of evidence, by how it can be missing.
    #[derive(Clone)]
    struct Piece {
        /// The last question that is asked when it is missing.
        step: Step,
        lose: fn(&mut Site),
        hold: Hold,
    }

    fn piece(step: Step, hold: Hold, lose: fn(&mut Site)) -> Piece {
        Piece { step, lose, hold }
    }

    fn pieces_about_the_path() -> Vec<Piece> {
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

    fn pieces_beside_and_inside() -> Vec<Piece> {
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
            missing(Hold::NoRecord, |site| site.lose(&app(), "tool.lock")),
            missing(Hold::NotVerified, |site| site.lose(&build(), "state")),
            missing(Hold::NotVerified, |site| {
                site.rules[0].again[0].evidence.verified = Verified::Pending;
            }),
        ]
    }

    fn pieces_from_git_and_programs() -> Vec<Piece> {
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
            piece(Step::Use, Hold::InUse, |site| {
                site.fakes.system.used.insert(build(), Err(odd()));
            }),
            piece(Step::Project, Hold::ProjectInUse, |site| {
                site.fakes.system.working.insert(app(), Ok(true));
            }),
            piece(Step::Project, Hold::ProjectInUse, |site| {
                site.fakes.system.working.insert(app(), Err(odd()));
            }),
            piece(
                Step::Project,
                Hold::Refused(Refusal::ContainsRepository),
                |site| site.change_measurement(|found| found.contains_git = true),
            ),
            // Git passes over a folder that it cannot open, so its answer is not enough.
            piece(Step::Project, denied(), |site| {
                site.change_measurement(|found| found.unreadable = 1);
            }),
        ]
    }

    /// Every way in which one piece can be missing, in the order in which the reasons are given.
    fn pieces() -> Vec<Piece> {
        [
            pieces_about_the_path(),
            pieces_beside_and_inside(),
            pieces_from_git_and_programs(),
        ]
        .concat()
    }

    #[test]
    fn offers_a_build_folder_with_all_evidence() {
        let mut site = Site::ready();
        let changed = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        site.change_measurement(|found| found.last_changed = Some(changed));

        let found = site.only();

        assert_eq!(found.hold, None);
        assert_eq!(found.rule, tool());
        assert_eq!(found.path, build());
        assert_eq!(found.recipe.unwrap().command, "tool install");
        assert_eq!(found.repository, Some(app()));
        assert_eq!(found.last_changed, Some(changed));
        let target = found.target.unwrap();
        assert_eq!(target.path.as_path(), build());
        assert_eq!(target.usage.reclaimable().at_least, Bytes(1_000_000));
    }

    #[test]
    fn one_missing_piece_is_enough_to_hold() {
        assert_eq!(Site::ready().only().hold, None);
        for (number, piece) in pieces().into_iter().enumerate() {
            let mut site = Site::ready();

            (piece.lose)(&mut site);

            assert_eq!(site.only().hold, Some(piece.hold), "piece {number}");
        }
    }

    // Losing the later pieces first leaves the earlier fault in place where two share an answer.
    #[test]
    fn reports_the_first_missing_piece() {
        let pieces = pieces();
        for (number, first) in pieces.iter().enumerate() {
            let mut site = Site::ready();

            for piece in pieces[number..].iter().rev() {
                (piece.lose)(&mut site);
            }

            let hold = site.only().hold;
            assert_eq!(hold, Some(first.hold.clone()), "piece {number}");
        }
    }

    /// Makes every question after `step` one that panics.
    fn forget_after(step: Step, site: &mut Site) {
        let Fakes { disk, system, .. } = &mut site.fakes;
        if step < Step::Measure {
            disk.measurements.clear();
        }
        if step < Step::Evidence {
            disk.entries.remove(&build());
        }
        if step < Step::Git {
            disk.repositories.clear();
            disk.seen_by_git.clear();
        }
        if step < Step::Use {
            system.used.clear();
        }
        if step < Step::Project {
            system.working.clear();
        }
    }

    #[test]
    fn asks_nothing_more_about_a_folder_that_is_held() {
        for (number, piece) in pieces().into_iter().enumerate() {
            let mut site = Site::ready();
            (piece.lose)(&mut site);

            forget_after(piece.step, &mut site);

            assert_eq!(site.only().hold, Some(piece.hold), "piece {number}");
        }
    }

    #[test]
    fn does_not_ask_git_about_a_folder_whose_repository_is_unknown() {
        let mut site = Site::ready();
        site.fakes.disk.repositories.insert(build(), Err(odd()));
        site.fakes.disk.seen_by_git.clear();

        assert_eq!(site.only().hold, Some(Hold::GitUnknown(odd())));
    }

    #[test]
    fn shows_the_size_of_every_folder_that_the_guard_approved() {
        for (number, piece) in pieces().into_iter().enumerate() {
            let mut site = Site::ready();
            (piece.lose)(&mut site);

            let is_measured = site.only().target.is_some();

            assert_eq!(is_measured, piece.step >= Step::Evidence, "piece {number}");
        }
    }

    // As when the disk spells the folder otherwise than the search did. Nothing else is
    // prepared for the path that was found, so a question about it would panic.
    #[test]
    fn goes_by_the_path_that_was_approved_and_not_the_one_found() {
        let mut site = Site::empty();
        let approved = site.add("real");
        let found = FoundFolders {
            folders: vec![build()],
            unreadable: 0,
        };
        site.fakes.disk.found.insert(ROOT.into(), Ok(found));
        let facts = site.fakes.disk.facts.remove(&approved).unwrap();
        site.fakes.disk.facts.insert(build(), facts);

        let only = site.only();

        assert_eq!((&only.path, only.hold), (&approved, None));
        assert_eq!(only.target.unwrap().path.as_path(), approved);
        let (project, just_it) = (code("real"), vec![approved.clone()]);
        let expected = [
            Call::Find(ROOT.into()),
            Call::Facts(build()),
            Call::Measure(approved.clone()),
            Call::Entries(project.clone()),
            Call::Entries(approved.clone()),
            Call::RepositoryOf(approved),
            Call::SeesAny(project.clone(), just_it.clone()),
            Call::AnyRunningFrom(just_it),
            Call::AnyWorkingIn(vec!["tool-app".to_owned()], project),
        ];
        assert_eq!(site.fakes.calls(), expected);
    }

    #[test]
    fn judges_an_environment_that_needs_nothing_beside_it() {
        let inside = [file("pyvenv.cfg"), folder("bin"), folder("lib")];
        let ready = || Site::of(environment(), "venv", &[file("requirements.txt")], &inside);
        let venv = app().join("venv");
        assert_eq!(ready().only().hold, None);
        assert_eq!(ready().only().rule, environment());

        let mut unmarked = ready();
        unmarked.lose(&venv, "pyvenv.cfg");
        assert_eq!(unmarked.only().hold, Some(Hold::NoMark));

        let mut mixed = ready();
        mixed.listing(&venv).push(folder("samples"));
        assert_eq!(mixed.only().hold, foreign("samples"));

        let mut unrecorded = ready();
        unrecorded.lose(&app(), "requirements.txt");
        assert_eq!(unrecorded.only().hold, Some(Hold::NoRecord));
    }

    #[test]
    fn judges_packages_by_what_is_beside_them_alone() {
        let beside = [file("package.json"), file("package-lock.json")];
        let ready = |inside: &[Named]| Site::of(packages(), "node_modules", &beside, inside);
        for inside in [
            vec![],
            vec![folder("left-pad"), file("notes.txt"), link("x")],
        ] {
            let found = ready(&inside).only();
            assert_eq!((found.rule, found.hold), (packages(), None), "{inside:?}");
        }

        let mut unrecorded = ready(&[]);
        unrecorded.lose(&app(), "package-lock.json");
        assert_eq!(unrecorded.only().hold, Some(Hold::NoRecord));

        let mut of_nobody = ready(&[]);
        of_nobody.lose(&app(), "package.json");
        assert!(of_nobody.folders().is_empty());
    }

    #[test]
    fn leaves_out_a_folder_that_no_rule_is_about_any_more() {
        let mut site = Site::ready();
        site.lose(&app(), "tool.toml");

        assert!(site.folders().is_empty());

        // Also when the guard refuses it.
        site.change_facts(|facts| facts.owned_by_user = false);
        assert!(site.folders().is_empty());
    }

    #[test]
    fn leaves_out_a_folder_that_is_gone() {
        let mut before = Site::ready();
        let gone = Err(PortError::NotFound);
        before.fakes.disk.facts.insert(build(), gone);
        assert!(before.folders().is_empty());

        let mut meanwhile = Site::ready();
        let gone = Err(PortError::NotFound);
        meanwhile.fakes.disk.measurements.insert(build(), gone);
        assert!(meanwhile.folders().is_empty());
    }

    #[test]
    fn holds_a_folder_that_vanishes_while_its_names_are_listed() {
        for dir in [app(), build()] {
            let mut site = Site::ready();
            site.cannot_list(&dir, PortError::NotFound);

            let expected = Hold::Unreadable(PortError::NotFound);
            assert_eq!(site.only().hold, Some(expected), "{dir:?}");
        }
    }

    /// `app/build` beside the files of both tools, holding `inside`.
    fn shared(inside: &[Named]) -> BuildFolder {
        let mut site = Site::ready();
        site.rules = vec![other(), tool()];
        site.listing(&app()).push(file("other.xml"));
        *site.listing(&build()) = inside.to_vec();
        site.only()
    }

    #[test]
    fn takes_the_first_rule_that_has_its_mark_inside() {
        let of_tool = shared(&[file(".tool"), file("state")]);
        assert_eq!((of_tool.rule, of_tool.hold), (tool(), None));

        let of_other = shared(&[folder("classes")]);
        assert_eq!((of_other.rule, of_other.hold), (other(), None));

        let of_nobody = shared(&[file("notes.txt")]);
        assert_eq!(of_nobody.rule, other());
        assert_eq!(of_nobody.hold, Some(Hold::NoMark));
    }

    #[test]
    fn holds_a_folder_that_two_tools_share() {
        let both = shared(&[file(".tool"), file("state"), folder("classes")]);

        assert_eq!(both.rule, other());
        assert_eq!(both.hold, Some(Hold::Foreign(".tool".to_owned())));
    }

    /// The hold of `app/build` with these entries added.
    fn hold_with(entries: &[Named]) -> Option<Hold> {
        let mut site = Site::ready();
        site.listing(&build()).extend_from_slice(entries);
        site.only().hold
    }

    fn foreign(name: &str) -> Option<Hold> {
        Some(Hold::Foreign(name.to_owned()))
    }

    #[test]
    fn names_the_first_foreign_entry_in_the_order_of_their_names() {
        let entries = [file("notes.txt"), file("data.db"), link("zoo")];
        assert_eq!(hold_with(&entries), foreign("data.db"));
    }

    #[test]
    fn passes_over_the_file_that_finder_leaves() {
        assert_eq!(hold_with(&[file(".DS_Store")]), None);
        assert_eq!(hold_with(&[file(".DS_Store"), file("x")]), foreign("x"));
        assert_eq!(hold_with(&[link(".DS_Store")]), foreign(".DS_Store"));
    }

    #[test]
    fn takes_a_known_name_only_for_the_kind_it_should_be() {
        assert_eq!(hold_with(&[folder("lib-1")]), None);
        for entry in [link("lib-1"), file("lib-1"), file("lib-")] {
            let name = entry.name.to_str().unwrap().to_owned();
            assert_eq!(hold_with(&[entry]), foreign(&name));
        }
        // One that is there with the right kind does not vouch for the other.
        let mut site = Site::ready();
        site.lose(&build(), "out");
        site.listing(&build()).push(link("out"));
        assert_eq!(site.only().hold, foreign("out"));
    }

    /// `app/build` with a folder `custom` of its own, which holds `inside`.
    fn with_custom(inside: &[Named]) -> Site {
        let mut site = Site::ready();
        site.listing(&build()).push(folder("custom"));
        let custom = code("app/build/custom");
        site.fakes.disk.entries.insert(custom, Ok(inside.to_vec()));
        site
    }

    #[test]
    fn knows_a_folder_by_what_it_holds() {
        let known = with_custom(&[folder("deps"), file(".lock")]);
        assert_eq!(known.only().hold, None);
        for inside in [vec![], vec![link(".lock")], vec![folder(".lock")]] {
            let unknown = with_custom(&inside);
            assert_eq!(unknown.only().hold, foreign("custom"), "{inside:?}");
        }
    }

    /// The folders that were listed, in order.
    fn listed(site: &Site) -> Vec<PathBuf> {
        let listed = |call| match call {
            Call::Entries(dir) => Some(dir),
            _ => None,
        };
        site.fakes.calls().into_iter().filter_map(listed).collect()
    }

    #[test]
    fn looks_only_into_folders_whose_name_it_does_not_know() {
        let mut site = with_custom(&[file(".lock")]);
        site.listing(&build()).push(folder("lib-1"));

        site.only();

        assert_eq!(listed(&site), [app(), build(), code("app/build/custom")]);
    }

    #[test]
    fn looks_into_no_folder_when_the_rule_knows_none_by_what_it_holds() {
        let mut site = Site::ready();
        site.rules[0].folder.known.as_mut().unwrap().folders_with = Vec::new();
        site.listing(&build()).push(folder("custom"));

        assert_eq!(site.only().hold, foreign("custom"));
        assert_eq!(listed(&site), [app(), build()]);
    }

    #[test]
    fn takes_anything_inside_when_the_rule_names_nothing() {
        let mut site = Site::ready();
        site.rules[0].folder.known = None;
        let odd = [file("notes.txt"), folder("samples"), link("odd")];
        site.listing(&build()).extend(odd);

        assert_eq!(site.only().hold, None);
    }

    /// `app/build` under a rule with these ways to make it again, beside `files`. It holds
    /// `.tool`, `state` and `out`.
    fn made_again(ways: &[String], files: &[Named]) -> (Option<String>, Option<Hold>) {
        let folder = "names = [\"build\"]\nbeside = [[\"tool.toml\"]]\nmarks = [\".tool\"]";
        let mut site = Site::ready();
        site.rules = vec![rule("ways", folder, &ways.concat())];
        let mut beside = files.to_vec();
        beside.push(file("tool.toml"));
        *site.listing(&app()) = beside;
        let found = site.only();
        (found.recipe.map(|recipe| recipe.command), found.hold)
    }

    #[test]
    fn prefers_a_way_that_was_tried() {
        let ways = [
            again("pending", "file = \"a.lock\"", "pending"),
            again("tried", "file = \"b.lock\"", TRIED),
            again("tried too", "file = \"c.lock\"", TRIED),
        ];
        let (a, b, c) = (file("a.lock"), file("b.lock"), file("c.lock"));

        let tried = |name: &str| (Some(name.to_owned()), None);
        assert_eq!(
            made_again(&ways, &[c.clone(), b, a.clone()]),
            tried("tried")
        );
        assert_eq!(made_again(&ways, &[a.clone(), c]), tried("tried too"));
        let pending = (Some("pending".to_owned()), Some(Hold::NotVerified));
        assert_eq!(made_again(&ways, &[a]), pending);
    }

    #[test]
    fn asks_for_the_mark_of_the_way_as_well() {
        let ways = [
            again("one", "file = \"a.lock\"\nmark = \"missing\"", TRIED),
            again("two", "file = \"a.lock\"\nmark = \"out\"", TRIED),
        ];
        let nothing = (None, Some(Hold::NotVerified));
        // `out` is there, but a mark is a file.
        assert_eq!(made_again(&ways, &[file("a.lock")]), nothing);

        let third = again("three", "file = \"a.lock\"\nmark = \"state\"", TRIED);
        let ways = [&ways[..], &[third]].concat();
        let found = (Some("three".to_owned()), None);
        assert_eq!(made_again(&ways, &[file("a.lock")]), found);
    }

    #[test]
    fn takes_only_a_file_beside_for_the_record() {
        let ways = [again("one", "file = \"a.lock\"", TRIED)];
        assert_eq!(made_again(&ways, &[file("a.lock")]).1, None);
        for beside in [
            vec![],
            vec![link("a.lock")],
            vec![folder("a.lock")],
            vec![file("A.lock")],
        ] {
            let nothing = (None, Some(Hold::NoRecord));
            assert_eq!(made_again(&ways, &beside), nothing, "{beside:?}");
        }
    }

    #[test]
    fn a_way_without_a_file_needs_its_mark_alone() {
        let found = |command: &str| (Some(command.to_owned()), None);
        assert_eq!(made_again(&[again("one", "", TRIED)], &[]), found("one"));
        let marked = [again("one", "mark = \"state\"", TRIED)];
        assert_eq!(made_again(&marked, &[]), found("one"));
        let unmarked = [again("one", "mark = \"missing\"", TRIED)];
        let nothing = (None, Some(Hold::NotVerified));
        assert_eq!(made_again(&unmarked, &[]), nothing);
    }

    /// Three folders in one repository, and a fourth in another.
    fn monorepo() -> Site {
        let mut site = Site::empty();
        for project in ["mono/a", "mono/b", "mono/c"] {
            let build = site.add(project);
            let mono = Ok(Some(code("mono")));
            site.fakes.disk.repositories.insert(build, mono);
        }
        site.fakes.system.working.insert(code("mono"), Ok(false));
        site.add("solo");
        site
    }

    /// The questions for Git, in order: the repository, and the folders in it.
    fn asked_git(site: &Site) -> Vec<(PathBuf, Vec<PathBuf>)> {
        let asked = |call| match call {
            Call::SeesAny(repository, folders) => Some((repository, folders)),
            _ => None,
        };
        site.fakes.calls().into_iter().filter_map(asked).collect()
    }

    fn builds(projects: &[&str]) -> Vec<PathBuf> {
        projects
            .iter()
            .map(|project| code(project).join("build"))
            .collect()
    }

    fn held(holds: &[(&str, Option<Hold>)]) -> Vec<(String, Option<Hold>)> {
        let held = holds.iter().cloned();
        held.map(|(name, hold)| (name.to_owned(), hold)).collect()
    }

    #[test]
    fn asks_git_once_for_all_folders_of_a_repository() {
        let site = monorepo();

        let holds = site.holds();

        let free = ["mono/a", "mono/b", "mono/c", "solo"].map(|project| (project, None));
        assert_eq!(holds, held(&free));
        let together = (code("mono"), builds(&["mono/a", "mono/b", "mono/c"]));
        let alone = (code("solo"), builds(&["solo"]));
        assert_eq!(asked_git(&site), [together, alone]);
    }

    #[test]
    fn holds_only_the_folder_that_git_sees_something_in() {
        let answers = [
            (Ok(true), Hold::SeenByGit),
            (Err(odd()), Hold::GitUnknown(odd())),
        ];
        for (answer, hold) in answers {
            let mut site = monorepo();
            let seen = code("mono/b/build");
            site.fakes.disk.seen_by_git.insert(seen, answer);

            let holds = site.holds();

            let expected = [
                ("mono/a", None),
                ("mono/b", Some(hold)),
                ("mono/c", None),
                ("solo", None),
            ];
            assert_eq!(holds, held(&expected));
            assert_eq!(asked_git(&site).len(), 5);
        }
    }

    #[test]
    fn does_not_ask_git_twice_about_the_only_folder_of_a_repository() {
        let mut site = Site::ready();
        site.fakes.disk.seen_by_git.insert(build(), Ok(true));

        assert_eq!(site.only().hold, Some(Hold::SeenByGit));
        assert_eq!(asked_git(&site), [(app(), vec![build()])]);
    }

    #[test]
    fn leaves_a_held_folder_out_of_the_question_for_the_others() {
        let mut site = monorepo();
        site.listing(&code("mono/b/build")).push(file("samples"));

        site.holds();

        let others = builds(&["mono/a", "mono/c"]);
        assert_eq!(asked_git(&site)[0], (code("mono"), others));
    }

    #[test]
    fn offers_a_folder_that_is_in_no_repository() {
        let mut site = Site::ready();
        site.fakes.disk.repositories.insert(build(), Ok(None));
        site.fakes.disk.seen_by_git.clear();

        let found = site.only();

        assert_eq!((found.hold, found.repository), (None, None));
    }

    /// The projects that programs were asked about, with the names of the programs.
    fn asked_projects(site: &Site) -> Vec<(Vec<String>, PathBuf)> {
        let asked = |call| match call {
            Call::AnyWorkingIn(names, project) => Some((names, project)),
            _ => None,
        };
        site.fakes.calls().into_iter().filter_map(asked).collect()
    }

    #[test]
    fn takes_the_repository_for_the_project_or_else_the_folder_around() {
        let mut site = Site::empty();
        let inside = site.add("mono/apps/shop");
        let mono = Ok(Some(code("mono")));
        site.fakes.disk.repositories.insert(inside, mono);
        let alone = site.add("alone");
        site.fakes.disk.repositories.insert(alone, Ok(None));
        site.fakes.system.working.clear();
        site.fakes.system.working.insert(code("mono"), Ok(true));
        site.fakes.system.working.insert(code("alone"), Ok(false));

        let holds = site.holds();

        let expected = [
            ("alone", None),
            ("mono/apps/shop", Some(Hold::ProjectInUse)),
        ];
        assert_eq!(holds, held(&expected));
        let mut asked = asked_projects(&site);
        asked.sort();
        let names = || vec!["tool-app".to_owned()];
        assert_eq!(asked, [(names(), code("alone")), (names(), code("mono"))]);
    }

    /// The folders that programs were asked about, one list for each time.
    fn asked_use(site: &Site) -> Vec<Vec<PathBuf>> {
        let asked = |call| match call {
            Call::AnyRunningFrom(folders) => Some(folders),
            _ => None,
        };
        site.fakes.calls().into_iter().filter_map(asked).collect()
    }

    #[test]
    fn asks_once_whether_programs_run_from_the_folders() {
        let site = monorepo();

        site.holds();

        let all = builds(&["mono/a", "mono/b", "mono/c", "solo"]);
        assert_eq!(asked_use(&site), [all]);
    }

    #[test]
    fn holds_only_the_folder_that_a_program_runs_from() {
        for answer in [Ok(true), Err(odd())] {
            let mut site = monorepo();
            let used = code("mono/b/build");
            site.fakes.system.used.insert(used, answer);

            let expected = [
                ("mono/a", None),
                ("mono/b", Some(Hold::InUse)),
                ("mono/c", None),
                ("solo", None),
            ];
            assert_eq!(site.holds(), held(&expected));
        }
    }

    #[test]
    fn gives_the_folder_that_frees_most_first() {
        let mut site = Site::empty();
        let sizes = [("a", 5), ("b", 7), ("c", 7), ("d", 9)];
        for (project, size) in sizes {
            let build = site.add(project);
            let measured = Ok(measurement(size));
            site.fakes.disk.measurements.insert(build, measured);
        }
        // Refused, so nothing says how much it would free.
        let mut foreign = facts(&code("d/build"));
        foreign.owned_by_user = false;
        let foreign = Ok(foreign);
        site.fakes.disk.facts.insert(code("d/build"), foreign);

        let paths = site.folders().into_iter().map(|folder| folder.path);

        let expected = builds(&["b", "c", "a", "d"]);
        assert_eq!(paths.collect::<Vec<_>>(), expected);
    }

    /// Names these folders for the projects. Nothing is found in them.
    fn name_roots(site: &mut Site, roots: &[&str]) {
        site.policy.project_roots = roots.iter().map(PathBuf::from).collect();
        for root in &site.policy.project_roots {
            let nothing = Ok(FoundFolders::default());
            site.fakes.disk.found.insert(root.clone(), nothing);
        }
    }

    /// The folders that were searched, in order.
    fn searched(site: &Site) -> Vec<PathBuf> {
        let searched = |call| match call {
            Call::Find(root) => Some(root),
            _ => None,
        };
        site.fakes
            .calls()
            .into_iter()
            .filter_map(searched)
            .collect()
    }

    #[test]
    fn searches_no_place_twice() {
        let mut site = Site::empty();
        let roots = [
            "/Users/u/code/deep/er",
            "/Users/u/work",
            "/Users/u/code",
            "/Users/u/work",
            "/Users/u/code/deep",
            "/Users/u/code2",
        ];
        name_roots(&mut site, &roots);

        site.survey().unwrap();

        let expected = ["/Users/u/work", "/Users/u/code", "/Users/u/code2"];
        assert_eq!(searched(&site), expected.map(PathBuf::from));
    }

    #[test]
    fn finds_nothing_when_no_folder_is_named() {
        let mut site = Site::empty();
        site.policy.project_roots = Vec::new();

        assert!(site.folders().is_empty());
        assert!(site.fakes.calls().is_empty());
    }

    #[test]
    fn puts_what_every_root_holds_together() {
        let mut site = Site::ready();
        let elsewhere = site.add("/Users/u/work/app");
        name_roots(&mut site, &["/Users/u/code", "/Users/u/work"]);
        for (root, folder, unreadable) in [
            ("/Users/u/code", build(), 2),
            ("/Users/u/work", elsewhere, 3),
        ] {
            let found = FoundFolders {
                folders: vec![folder],
                unreadable,
            };
            site.fakes.disk.found.insert(root.into(), Ok(found));
        }

        let survey = site.survey().unwrap();

        assert_eq!(survey.unreadable, 5);
        assert_eq!(survey.folders.len(), 2);
    }

    /// What is wrong with the only named folder, which is `root`.
    fn problem(site: &mut Site, root: &str) -> Option<RootProblem> {
        name_roots(site, &[root]);
        let (named, problem) = site.survey().err()?;
        assert_eq!(named, Path::new(root));
        Some(problem)
    }

    #[test]
    fn does_not_search_in_a_build_folder() {
        let mut site = Site::ready();
        for root in ["app/build", "app/build/out", "app/build/out/deep"] {
            let root = code(root);
            let found = problem(&mut site, root.to_str().unwrap());
            assert_eq!(found, Some(RootProblem::InBuildFolder), "{root:?}");
        }
        assert!(searched(&site).is_empty());
    }

    // One rule asks for nothing beside its folder, and the other for no mark in it.
    #[test]
    fn does_not_search_in_an_environment_or_in_packages() {
        let marked = [file("pyvenv.cfg"), folder("lib")];
        let mut environment = Site::of(environment(), "venv", &[], &marked);
        let of_node = [file("package.json")];
        let mut packages = Site::of(packages(), "node_modules", &of_node, &[]);
        let in_it = |folder: &str| {
            let roots = ["", "/lib", "/lib/deep"];
            roots.map(|below| format!("{ROOT}/app/{folder}{below}"))
        };
        let in_build_folder = Some(RootProblem::InBuildFolder);
        for root in in_it("venv") {
            assert_eq!(problem(&mut environment, &root), in_build_folder, "{root}");
        }
        for root in in_it("node_modules") {
            assert_eq!(problem(&mut packages, &root), in_build_folder, "{root}");
        }

        environment.lose(&app().join("venv"), "pyvenv.cfg");
        assert_eq!(problem(&mut environment, "/Users/u/code/app/venv"), None);
        packages.lose(&app(), "package.json");
        let root = "/Users/u/code/app/node_modules";
        assert_eq!(problem(&mut packages, root), None);
    }

    #[test]
    fn searches_in_a_folder_that_is_only_called_like_a_build_folder() {
        let inside = "/Users/u/code/app/build/out";
        let mut unmarked = Site::ready();
        unmarked.lose(&build(), ".tool");
        assert_eq!(problem(&mut unmarked, inside), None);
        assert_eq!(searched(&unmarked), [PathBuf::from(inside)]);

        // Nobody lists it without a rule for its name and what is beside it.
        let mut other = Site::ready();
        other.lose(&app(), "tool.toml");
        other.fakes.disk.entries.remove(&build());
        assert_eq!(problem(&mut other, inside), None);
    }

    #[test]
    fn refuses_a_root_when_it_cannot_tell_whether_it_is_in_a_build_folder() {
        for dir in [app(), build()] {
            let mut site = Site::ready();
            site.cannot_list(&dir, PortError::Denied);

            let found = problem(&mut site, "/Users/u/code/app/build/out");

            let expected = RootProblem::Unreadable(PortError::Denied);
            assert_eq!(found, Some(expected), "{dir:?}");
        }
    }

    #[test]
    fn says_which_root_cannot_be_searched() {
        let mut site = Site::empty();
        name_roots(&mut site, &["/Users/u/code", "/Users/u/work"]);
        let gone = Err(PortError::NotFound);
        site.fakes.disk.found.insert("/Users/u/work".into(), gone);

        let (root, problem) = site.survey().unwrap_err();

        assert_eq!(root, Path::new("/Users/u/work"));
        assert_eq!(problem, RootProblem::Unreadable(PortError::NotFound));
    }

    // Nothing is prepared for the folder around home, so a look there would panic.
    #[test]
    fn does_not_look_at_home_or_above_for_a_build_folder() {
        let mut site = Site::empty();
        site.policy.home = PathBuf::from("/Users/build");

        assert_eq!(problem(&mut site, "/Users/build/code"), None);
        assert!(listed(&site).is_empty());
    }

    /// What a test about removing has to hold for, whichever way the user chose.
    const BOTH: [Removal; 2] = [Removal::Trash, Removal::Permanent];

    /// The plan for all of these folders.
    fn planned(folders: &[BuildFolder], removal: Removal) -> Plan {
        build_for_projects(&folders.iter().collect::<Vec<_>>(), removal)
    }

    fn planned_paths(plan: &Plan) -> Vec<PathBuf> {
        let steps = plan.steps().iter();
        steps.map(|step| step.target.as_path().to_owned()).collect()
    }

    /// The folders of these projects, in this order.
    fn chosen<'f>(folders: &'f [BuildFolder], projects: &[&str]) -> Vec<&'f BuildFolder> {
        let of = |path: PathBuf| folders.iter().find(|folder| folder.path == path).unwrap();
        builds(projects).into_iter().map(of).collect()
    }

    #[test]
    fn plans_only_the_chosen_folders_each_once_in_their_order() {
        let site = monorepo();
        let folders = site.folders();
        site.fakes.forget_calls();
        let some = chosen(&folders, &["mono/c", "mono/a", "mono/c"]);

        let plan = build_for_projects(&some, Removal::Trash);

        assert_eq!(planned_paths(&plan), builds(&["mono/c", "mono/a"]));
        for step in plan.steps() {
            assert!(matches!(&step.subject, Subject::Build(rule) if *rule == tool()));
            assert_eq!(step.rule_id(), &RuleId("tool".to_owned()));
            assert_eq!(step.expected.unwrap().at_least, Bytes(1_000_000));
        }
        assert_eq!(plan.expected.at_least, Bytes(2_000_000));
        assert!(plan.covered().is_empty());
        assert!(site.fakes.calls().is_empty());
    }

    #[test]
    fn plans_nothing_when_no_folder_is_chosen() {
        let plan = build_for_projects(&[], Removal::Permanent);

        assert!(plan.steps().is_empty());
        assert_eq!(plan.expected.likely, Bytes(0));
    }

    #[test]
    fn a_held_folder_never_enters_a_plan() {
        for (number, piece) in pieces().into_iter().enumerate() {
            let mut site = Site::ready();
            (piece.lose)(&mut site);
            let folders = site.folders();
            assert_eq!(folders.len(), 1);

            let plan = planned(&folders, Removal::Permanent);

            assert!(plan.steps().is_empty(), "piece {number}");
            assert_eq!(plan.expected.at_least, Bytes(0), "piece {number}");
        }
    }

    #[test]
    fn plans_the_way_that_the_user_chose() {
        let folders = Site::ready().folders();
        for (removal, operation) in [
            (Removal::Trash, Operation::Trash),
            (Removal::Permanent, Operation::Delete),
        ] {
            assert_eq!(planned(&folders, removal).steps()[0].operation, operation);
        }
    }

    /// One of two clones of 100 bytes, which only removing both frees.
    fn half_of_a_clone_group(inode: u64) -> Measurement {
        let mut usage = Usage::default();
        usage.add(&FileRecord {
            inode,
            links: 1,
            allocated: Bytes(100),
            private: Some(Bytes(0)),
            clone: Some(CloneInfo { id: 7, copies: 2 }),
        });
        Measurement {
            usage,
            ..Measurement::default()
        }
    }

    #[test]
    fn the_total_counts_a_clone_group_shared_by_two_folders() {
        let mut site = Site::empty();
        for (project, inode) in [("a", 1), ("b", 2)] {
            let build = site.add(project);
            let half = Ok(half_of_a_clone_group(inode));
            site.fakes.disk.measurements.insert(build, half);
        }
        let folders = site.folders();

        let both = planned(&folders, Removal::Trash);
        let one = planned(&folders[..1], Removal::Trash);

        let alone = both
            .steps()
            .iter()
            .map(|step| step.expected.unwrap().likely);
        assert_eq!(alone.collect::<Vec<_>>(), [Bytes(0), Bytes(0)]);
        assert_eq!(both.expected.likely, Bytes(100));
        assert_eq!(one.expected.likely, Bytes(0));
    }

    /// Carries out the plan. The calls made before are forgotten.
    fn carry_out(site: &Site, plan: Plan) -> Vec<Outcome> {
        assert!(!plan.steps().is_empty(), "nothing was planned");
        site.fakes.forget_calls();
        execute(plan, &site.policy, &site.fakes.read(), &site.fakes.write())
    }

    fn statuses(outcomes: Vec<Outcome>) -> Vec<Status> {
        outcomes.into_iter().map(|outcome| outcome.status).collect()
    }

    /// The call that removes a folder.
    fn taken(removal: Removal, path: PathBuf) -> Call {
        match removal {
            Removal::Trash => Call::TrashFolder(path),
            Removal::Permanent => Call::DeleteFolder(path),
        }
    }

    /// The calls that removed something, or would have.
    fn removals(site: &Site) -> Vec<Call> {
        let removes = |call: &Call| {
            let of_a_cache = matches!(call, Call::Trash(_) | Call::Delete(_) | Call::Run(..));
            of_a_cache || matches!(call, Call::TrashFolder(_) | Call::DeleteFolder(_))
        };
        site.fakes.calls().into_iter().filter(removes).collect()
    }

    fn logged(site: &Site) -> Vec<Call> {
        let logs = |call: &Call| matches!(call, Call::Started(_) | Call::Finished(..));
        site.fakes.calls().into_iter().filter(logs).collect()
    }

    #[test]
    fn removes_the_chosen_folder_and_no_other_of_its_rule() {
        for removal in BOTH {
            let site = monorepo();
            let folders = site.folders();
            let plan = build_for_projects(&chosen(&folders, &["mono/b"]), removal);

            let outcomes = carry_out(&site, plan);

            let build = code("mono/b/build");
            assert_eq!(removals(&site), [taken(removal, build.clone())]);
            let [outcome] = &outcomes[..] else {
                panic!("{} outcomes", outcomes.len());
            };
            assert_eq!(outcome.rule, RuleId("tool".to_owned()));
            assert_eq!(outcome.target.as_path(), build);
            assert_eq!(outcome.status, Status::Done);
        }
    }

    /// Every call for removing `<project>/build`, which lies in `repository`, in order.
    fn calls_for(project: &str, repository: &Path, removal: Removal) -> Vec<Call> {
        let (parent, build) = (code(project), code(project).join("build"));
        let (names, just_it) = (vec!["tool-app".to_owned()], vec![build.clone()]);
        vec![
            Call::Measure(build.clone()),
            Call::RepositoryOf(build.clone()),
            Call::AnyRunningFrom(just_it.clone()),
            Call::AnyWorkingIn(names, repository.to_owned()),
            Call::Entries(parent),
            Call::Entries(build.clone()),
            Call::RepositoryOf(build.clone()),
            Call::SeesAny(repository.to_owned(), just_it),
            Call::Started(build.clone()),
            Call::Facts(build.clone()),
            taken(removal, build.clone()),
            Call::Finished(build, Status::Done),
        ]
    }

    // Git answered for all of them together at the scan, and is asked about each alone now.
    #[test]
    fn asks_everything_again_right_before_each_removal() {
        for removal in BOTH {
            let site = monorepo();
            let folders = site.folders();
            let some = chosen(&folders, &["mono/a", "mono/c"]);

            carry_out(&site, build_for_projects(&some, removal));

            let of = |project| calls_for(project, &code("mono"), removal);
            assert_eq!(site.fakes.calls(), [of("mono/a"), of("mono/c")].concat());
        }
    }

    #[test]
    fn asks_again_what_an_unknown_folder_holds() {
        let site = with_custom(&[file(".lock")]);

        let plan = planned(&site.folders(), Removal::Trash);
        assert_eq!(statuses(carry_out(&site, plan)), [Status::Done]);

        assert_eq!(listed(&site), [app(), build(), code("app/build/custom")]);
    }

    // The folder around it is then the project, and Git is not asked.
    #[test]
    fn removes_a_folder_that_is_in_no_repository() {
        let mut site = Site::ready();
        site.fakes.disk.repositories.insert(build(), Ok(None));
        site.fakes.disk.seen_by_git.clear();

        let plan = planned(&site.folders(), Removal::Trash);
        assert_eq!(statuses(carry_out(&site, plan)), [Status::Done]);

        let names = vec!["tool-app".to_owned()];
        assert_eq!(asked_projects(&site), [(names, app())]);
    }

    /// Removes `app/build` after `change` has altered the Mac since the scan. The step has the
    /// first rule as `change` leaves it, as nothing else could change the rule of a scan.
    fn after_scan(removal: Removal, change: impl FnOnce(&mut Site)) -> (Status, Site) {
        let mut site = Site::ready();
        let mut found = site.only();
        assert_eq!(found.hold, None);
        change(&mut site);
        found.rule = site.rules[0].clone();
        let mut ended = statuses(carry_out(&site, planned(&[found], removal)));
        assert_eq!(ended.len(), 1);
        (ended.remove(0), site)
    }

    /// The folder was left alone for this reason. The step was logged only when nothing but the
    /// last look at the path was left.
    fn assert_skipped(hold: &Hold, is_logged: bool, change: impl Fn(&mut Site)) {
        for removal in BOTH {
            let (status, site) = after_scan(removal, &change);

            let expected = Status::Skipped(hold.clone());
            assert_eq!(status, expected);
            assert!(removals(&site).is_empty(), "{hold:?}");
            let log = [Call::Started(build()), Call::Finished(build(), expected)];
            let log = if is_logged { &log[..] } else { &[] };
            assert_eq!(logged(&site), log);
        }
    }

    #[test]
    fn one_piece_lost_since_the_scan_is_enough_to_leave_a_folder_alone() {
        for removal in BOTH {
            assert_eq!(after_scan(removal, |_| {}).0, Status::Done);
        }
        for piece in pieces() {
            assert_skipped(&piece.hold, piece.step == Step::Approve, piece.lose);
        }
    }

    const CHANGED: Hold = Hold::Refused(Refusal::ChangedSinceScan);

    #[test]
    fn leaves_a_folder_alone_that_was_replaced_since_the_scan() {
        assert_skipped(&CHANGED, true, |site| {
            site.change_facts(|facts| facts.identity.inode = 11);
        });
        assert_skipped(&CHANGED, true, |site| {
            site.change_facts(|facts| facts.path = code("other/build"));
        });
    }

    #[test]
    fn leaves_a_folder_alone_that_is_gone_since_the_scan() {
        assert_skipped(&CHANGED, false, |site| {
            let gone = Err(PortError::NotFound);
            site.fakes.disk.measurements.insert(build(), gone);
        });
        assert_skipped(&CHANGED, true, |site| {
            let gone = Err(PortError::NotFound);
            site.fakes.disk.facts.insert(build(), gone);
        });
    }

    /// Git that cannot say once which repository a folder is in, after `good` right answers.
    struct FailsOnce<'a> {
        git: &'a dyn Git,
        good: Cell<usize>,
    }

    impl Git for FailsOnce<'_> {
        fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError> {
            let left = self.good.get().checked_sub(1);
            self.good.set(left.unwrap_or(usize::MAX));
            left.map_or(Err(PortError::Denied), |_| self.git.repository_of(folder))
        }

        fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError> {
            self.git.sees_any(repository, folders)
        }
    }

    // It is asked for the project first and for the proof later. Neither answer stands for the
    // other.
    #[test]
    fn leaves_a_folder_alone_when_git_fails_at_either_question() {
        for good in [0, 1] {
            let site = Site::ready();
            let plan = planned(&site.folders(), Removal::Permanent);
            let read = site.fakes.read();
            let git = FailsOnce {
                git: read.git,
                good: Cell::new(good),
            };
            let read = ReadPorts { git: &git, ..read };

            let outcomes = execute(plan, &site.policy, &read, &site.fakes.write());

            let expected = Status::Skipped(Hold::GitUnknown(PortError::Denied));
            assert_eq!(statuses(outcomes), [expected], "{good}");
            assert!(removals(&site).is_empty());
            assert!(logged(&site).is_empty());
        }
    }

    #[test]
    fn leaves_a_folder_alone_that_its_rule_is_no_longer_about() {
        assert_skipped(&CHANGED, false, |site| site.lose(&app(), "tool.toml"));
    }

    // The other tool calls its folder the same.
    #[test]
    fn leaves_a_folder_alone_that_another_tool_took_over() {
        assert_skipped(&Hold::NoMark, false, |site| {
            site.listing(&app()).push(file("other.xml"));
            *site.listing(&build()) = vec![folder("classes")];
        });
        let shared = Hold::Foreign("classes".to_owned());
        assert_skipped(&shared, false, |site| {
            site.listing(&app()).push(file("other.xml"));
            site.listing(&build()).push(folder("classes"));
            let inside = Ok(vec![file("Main.class")]);
            let classes = code("app/build/classes");
            site.fakes.disk.entries.insert(classes, inside);
        });
    }

    #[test]
    fn leaves_every_folder_alone_when_the_policy_no_longer_names_its_place() {
        assert_skipped(&Hold::Refused(Refusal::OutsideProjects), true, |site| {
            site.policy.project_roots.clear();
        });
    }

    #[test]
    fn removes_no_folder_when_the_log_cannot_be_written() {
        let full = PortError::Other("disk full".to_owned());
        for removal in BOTH {
            let cannot_log = |site: &mut Site| site.fakes.system.log = Err(full.clone());

            let (status, site) = after_scan(removal, cannot_log);

            assert_eq!(status, Status::Failed(full.clone()));
            assert!(removals(&site).is_empty());
            assert_eq!(site.fakes.calls().last(), Some(&Call::Started(build())));
        }
    }

    #[test]
    fn one_folder_that_cannot_be_removed_does_not_stop_the_rest() {
        let mut site = monorepo();
        let folders = site.folders();
        let stuck = code("mono/a/build");
        site.fakes.system.stuck.insert(stuck, PortError::Denied);
        let some = chosen(&folders, &["mono/a", "mono/b"]);

        let outcomes = carry_out(&site, build_for_projects(&some, Removal::Permanent));

        let expected = [Status::Failed(PortError::Denied), Status::Done];
        assert_eq!(statuses(outcomes), expected);
        let tried = builds(&["mono/a", "mono/b"]).into_iter();
        let tried: Vec<Call> = tried.map(Call::DeleteFolder).collect();
        assert_eq!(removals(&site), tried);
        let ended = |call: &&Call| matches!(call, Call::Finished(..));
        assert_eq!(logged(&site).iter().filter(ended).count(), 2);
    }
}
