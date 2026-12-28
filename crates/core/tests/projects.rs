//! The survey of build folders against fake ports.

#[expect(
    dead_code,
    reason = "the fakes for caches and for cleaning are not used here"
)]
mod support;

// Clippy allows `unwrap` in test helpers only inside an item marked like this.
#[cfg(test)]
#[path = "support/site.rs"]
mod site;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use desilt_core::ports::{
        FoundFolders, Git, InRepository, Named, NamedKind, PortError, ReadPorts,
    };
    use desilt_core::projects::{BuildFolder, Repository, RootProblem, survey};
    use desilt_core::rule::{ProjectRule, Verified, embedded_projects, find_project};
    use desilt_core::survey::Hold;
    use desilt_core::usage::Bytes;

    use crate::site::{
        Piece, ROOT, Site, Step, TRIED, again, app, asked_projects, build, builds, built_by_sbt,
        code, denied, file, folder, listed, monorepo, odd, pieces, rule, tool, with_custom,
    };
    use crate::support::{Call, Fakes, facts, measurement};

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
        let needs = "file = \"requirements.txt\"\nfolder = \"venv\"";
        rule("environment", folder, &again("pip install", needs, TRIED))
    }

    /// In the shape of the packages of Node: no mark, and anything may be inside.
    fn packages() -> ProjectRule {
        let folder = "names = [\"node_modules\"]\nbeside = [[\"package.json\"]]";
        let needs = "file = \"package-lock.json\"";
        rule("packages", folder, &again("npm ci", needs, TRIED))
    }

    fn link(name: &str) -> Named {
        Named {
            name: name.into(),
            kind: NamedKind::Other,
        }
    }

    #[test]
    fn offers_a_build_folder_with_all_evidence() {
        let mut site = Site::ready();
        let changed = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        site.change_measurement(|found| found.last_changed = Some(changed));

        let found = site.only();

        assert_eq!(found.hold, None);
        assert_eq!((&found.foreign, found.parts()), (&None, None));
        assert_eq!(found.rule, tool());
        assert_eq!(found.path, build());
        assert_eq!(found.recipe.unwrap().command, "tool install");
        assert_eq!(found.repository, Repository::At(app()));
        assert_eq!(found.last_changed, Some(changed));
        let [target] = &found.targets[..] else {
            panic!("{} targets", found.targets.len());
        };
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

    /// What is known about the repository of `app/build` once `piece` is lost, and `around` is it.
    fn known_repository(piece: &Piece, around: Option<PathBuf>) -> Repository {
        let mut site = Site::ready();
        site.fakes.disk.repositories.insert(build(), Ok(around));
        (piece.lose)(&mut site);
        site.only().repository
    }

    // "Not in Git" may only be said of a folder about which that was found out.
    #[test]
    fn does_not_know_the_repository_of_a_folder_that_was_held_before_it_was_told() {
        for (number, piece) in pieces().into_iter().enumerate() {
            let known = [Some(app()), None].map(|around| known_repository(&piece, around));

            let is_told = known != [Repository::Unknown, Repository::Unknown];
            // The first question for Git is where the repository is.
            let is_first = number == pieces().iter().position(|p| p.step == Step::Git).unwrap();
            assert_eq!(
                is_told,
                piece.step >= Step::Git && !is_first,
                "piece {number}"
            );
            if is_told {
                assert_eq!(known, [Repository::At(app()), Repository::None]);
            }
        }
    }

    #[test]
    fn shows_the_size_of_every_folder_that_the_guard_approved() {
        for (number, piece) in pieces().into_iter().enumerate() {
            let mut site = Site::ready();
            (piece.lose)(&mut site);

            let is_measured = !site.only().targets.is_empty();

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
        assert_eq!(only.targets[0].path.as_path(), approved);
        let (project, just_it) = (code("real"), vec![approved.clone()]);
        let expected = [
            Call::Entries(ROOT.into()),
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

    #[test]
    fn knows_a_folder_by_what_it_holds() {
        let known = with_custom(&[folder("deps"), file(".lock")]);
        assert_eq!(known.only().hold, None);
        for inside in [vec![], vec![link(".lock")], vec![folder(".lock")]] {
            let unknown = with_custom(&inside);
            assert_eq!(unknown.only().hold, foreign("custom"), "{inside:?}");
        }
    }

    /// The hold of `app/build` with this entry, which holds `inside` if it is a folder. The rule
    /// knows a `share` that holds nothing but `man/`.
    fn hold_with_filled(entry: Named, inside: &[Named]) -> Option<Hold> {
        let mut site = Site::ready();
        let path = build().join(&entry.name);
        site.listing(&build()).push(entry);
        let entries = &mut site.fakes.disk.entries;
        entries.insert(path, Ok(inside.to_vec()));
        site.only().hold
    }

    #[test]
    fn knows_a_folder_that_holds_only_what_is_known_in_it() {
        let hold = |inside: &[Named]| hold_with_filled(folder("share"), inside);
        assert_eq!(hold(&[folder("man")]), None);
        assert_eq!(hold(&[folder("man"), file(".DS_Store")]), None);
        // Nothing in it says that a tool made it.
        assert_eq!(hold(&[]), foreign("share"));
        assert_eq!(hold(&[file(".DS_Store")]), foreign("share"));

        let more = [folder("man"), folder("jupyter"), folder("icons")];
        assert_eq!(hold(&more), foreign("share/icons"));
        for entry in [folder("Man"), file("man"), link("man"), link(".DS_Store")] {
            let name = format!("share/{}", entry.name.to_str().unwrap());
            assert_eq!(hold(&[entry]), foreign(&name));
        }
    }

    #[test]
    fn takes_what_is_known_in_a_folder_only_there() {
        for entry in [folder("man"), folder("Share"), link("share"), file("share")] {
            let name = entry.name.to_str().unwrap().to_owned();
            assert_eq!(hold_with_filled(entry, &[folder("man")]), foreign(&name));
        }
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

    /// The command that makes a folder again, and why it is held.
    type Answer = (Option<String>, Option<Hold>);

    /// `app/build` under a rule with these ways to make it again, beside `files`. It holds
    /// `.tool`, `state` and `out`.
    fn made_again(ways: &[String], files: &[Named]) -> Answer {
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
    fn one_tried_way_is_enough_among_those_with_the_same_command() {
        let ways = [
            again("install", "file = \"a.lock\"", "pending"),
            again("install", "file = \"b.lock\"", TRIED),
        ];
        let (a, b) = (file("a.lock"), file("b.lock"));

        let install = |hold| (Some("install".to_owned()), hold);
        assert_eq!(made_again(&ways, &[a.clone(), b]), install(None));
        let pending = install(Some(Hold::NotVerified));
        assert_eq!(made_again(&ways, &[a]), pending);
    }

    #[test]
    fn asks_for_the_mark_of_the_way_as_well() {
        let ways = [
            again("one", "file = \"a.lock\"\nmark = \"missing\"", TRIED),
            again("two", "file = \"a.lock\"\nmark = \"out\"", TRIED),
        ];
        let nothing = (None, Some(Hold::OtherRecord));
        // `out` is there, but a mark is a file.
        assert_eq!(made_again(&ways, &[file("a.lock")]), nothing);

        let third = again("three", "file = \"a.lock\"\nmark = \"state\"", TRIED);
        let [one, two] = ways;
        let found = (Some("three".to_owned()), None);
        let marked = made_again(&[one, third.clone()], &[file("a.lock")]);
        assert_eq!(marked, found);
        // `out` opens nothing, but it may be of the second one.
        let both = made_again(&[two, third], &[file("a.lock")]);
        assert_eq!(both, (None, Some(Hold::SeveralRecords)));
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
        let nothing = (None, Some(Hold::OtherRecord));
        assert_eq!(made_again(&unmarked, &[]), nothing);
    }

    /// The ways to install packages: two tools that leave a mark, and one that leaves none.
    fn installers(npm: &str, yarn: &str, bun: &str) -> [String; 3] {
        let marked = |file: &str, mark: &str| format!("file = \"{file}\"\nmark = \"{mark}\"");
        [
            again("npm", &marked("package-lock.json", ".npm"), npm),
            again("yarn", &marked("yarn.lock", ".yarn"), yarn),
            again("bun", "file = \"bun.lock\"", bun),
        ]
    }

    /// What packages with `inside` are installed again with, beside these lockfiles.
    fn installed_again(ways: &[String], lockfiles: &[&str], inside: &[Named]) -> Answer {
        let folder = "names = [\"node_modules\"]\nbeside = [[\"package.json\"]]";
        let rule = rule("ways", folder, &ways.concat());
        let mut beside: Vec<Named> = lockfiles.iter().map(|name| file(name)).collect();
        beside.push(file("package.json"));
        let found = Site::of(rule, "node_modules", &beside, inside).only();
        (found.recipe.map(|recipe| recipe.command), found.hold)
    }

    #[test]
    fn a_way_without_a_mark_does_not_count_beside_the_mark_of_another() {
        let all = installers(TRIED, TRIED, TRIED);
        let found = |command: &str| (Some(command.to_owned()), None);
        let packages = folder("left-pad");
        let none = std::slice::from_ref(&packages);
        assert_eq!(installed_again(&all, &["bun.lock"], none), found("bun"));

        // Whatever it is on the disk and however it is spelled, it may be of the other tool.
        for mark in [file(".npm"), folder(".npm"), link(".yarn"), file(".Yarn")] {
            let inside = [packages.clone(), mark];
            let nothing = (None, Some(Hold::OtherRecord));
            let held = installed_again(&all, &["bun.lock"], &inside);
            assert_eq!(held, nothing, "{inside:?}");
        }
    }

    #[test]
    fn a_leftover_lockfile_does_not_speak_for_what_another_tool_installed() {
        let inside = [file(".yarn")];
        let both = ["package-lock.json", "yarn.lock"];
        let with_yarn = |hold| (Some("yarn".to_owned()), hold);

        // npm was tried and Yarn was not: that does not make it a folder of npm.
        let only_npm = installers(TRIED, "pending", "pending");
        let held = installed_again(&only_npm, &both, &inside);
        assert_eq!(held, with_yarn(Some(Hold::NotVerified)));

        let all = installers(TRIED, TRIED, TRIED);
        assert_eq!(installed_again(&all, &both, &inside), with_yarn(None));
        let nothing = (None, Some(Hold::OtherRecord));
        for left in [
            &["bun.lock"][..],
            &["package-lock.json"],
            &["bun.lock", "package-lock.json"],
        ] {
            assert_eq!(installed_again(&all, left, &inside), nothing, "{left:?}");
        }
    }

    /// The shipped rule with this id, as if only the ways that `is_tried` picks had been tried.
    fn shipped(id: &str, is_tried: impl Fn(usize) -> bool) -> ProjectRule {
        let mut rule = find_project(&embedded_projects(), id).unwrap().clone();
        for (at, way) in rule.again.iter_mut().enumerate() {
            way.evidence.verified = match is_tried(at) {
                true => Verified::On(TRIED.to_owned()),
                false => Verified::Pending,
            };
        }
        rule
    }

    /// What `node_modules` with these marks is made again with, beside these lockfiles.
    fn packages_made_again(rule: ProjectRule, lockfiles: &[&str], marks: &[Named]) -> Answer {
        let mut beside: Vec<Named> = lockfiles.iter().map(|name| file(name)).collect();
        beside.push(file("package.json"));
        let inside = [&[folder("left-pad")], marks].concat();
        let found = Site::of(rule, "node_modules", &beside, &inside).only();
        (found.recipe.map(|recipe| recipe.command), found.hold)
    }

    /// What is there after a project went from one tool to another and kept the lockfile of the
    /// first: the lockfiles, and the marks inside. pnpm and Bun leave the mark of the tool before
    /// them, and Bun has none of its own. The last one was never seen: each Yarn removes the mark
    /// of the other.
    const SWITCHED: [(&str, &[&str], &[&str]); 5] = [
        (
            "npm to pnpm",
            &["package-lock.json", "pnpm-lock.yaml"],
            &[".package-lock.json", ".modules.yaml"],
        ),
        (
            "npm to Bun",
            &["package-lock.json", "bun.lock"],
            &[".package-lock.json"],
        ),
        (
            "pnpm to Bun",
            &["pnpm-lock.yaml", "bun.lock"],
            &[".modules.yaml"],
        ),
        (
            "Yarn 1 to Bun",
            &["yarn.lock", "bun.lock"],
            &[".yarn-integrity"],
        ),
        (
            "one Yarn to the other",
            &["yarn.lock"],
            &[".yarn-integrity", ".yarn-state.yml"],
        ),
    ];

    fn several() -> Answer {
        (None, Some(Hold::SeveralRecords))
    }

    /// What is said after each switch, with only the ways tried that `is_tried` picks.
    fn after_each_switch(is_tried: impl Fn(usize) -> bool) -> [(&'static str, Answer); 5] {
        SWITCHED.map(|(switch, lockfiles, marks)| {
            let marks: Vec<Named> = marks.iter().map(|name| file(name)).collect();
            let rule = shipped("node-modules", &is_tried);
            (switch, packages_made_again(rule, lockfiles, &marks))
        })
    }

    #[test]
    fn holds_packages_that_more_than_one_tool_could_have_installed() {
        let held = SWITCHED.map(|(switch, ..)| (switch, several()));
        assert_eq!(after_each_switch(|_| true), held);
    }

    // That nobody has tried the way of the other tool does not make it less likely.
    #[test]
    fn a_way_that_was_not_tried_is_a_doubt_as_well() {
        let held = SWITCHED.map(|(switch, ..)| (switch, several()));
        assert_eq!(after_each_switch(|_| false), held);
        for tried in 0..shipped("node-modules", |_| true).again.len() {
            assert_eq!(after_each_switch(|at| at == tried), held, "way {tried}");
        }
    }

    // Nothing is taken for granted from such a mark, but it may be of the other tool.
    #[test]
    fn a_mark_with_another_spelling_or_kind_is_a_doubt_as_well() {
        let lockfiles = ["package-lock.json", "pnpm-lock.yaml"];
        let odd = [
            file(".Package-Lock.json"),
            folder(".package-lock.json"),
            link(".package-lock.json"),
        ];
        let held = odd.map(|mark| {
            let marks = [file(".modules.yaml"), mark];
            let all = shipped("node-modules", |_| true);
            packages_made_again(all, &lockfiles, &marks)
        });
        assert_eq!(held, [several(), several(), several()]);
    }

    #[test]
    fn two_lockfiles_with_the_same_command_are_no_doubt() {
        let npm = ["package-lock.json", "npm-shrinkwrap.json"];
        let bun = ["bun.lock", "bun.lockb"];
        let of_npm = [file(".package-lock.json")];
        for (lockfiles, marks, command) in [
            (npm, &of_npm[..], "npm ci"),
            (bun, &[], "bun install --frozen-lockfile"),
        ] {
            let all = shipped("node-modules", |_| true);
            let offered = (Some(command.to_owned()), None);
            assert_eq!(packages_made_again(all, &lockfiles, marks), offered);
        }
    }

    // Yarn 1 removes the mark of npm, so what is there can only be of Yarn.
    #[test]
    fn a_lockfile_whose_mark_is_gone_is_no_doubt() {
        let lockfiles = ["package-lock.json", "yarn.lock"];
        let marks = [file(".yarn-integrity")];
        let all = shipped("node-modules", |_| true);
        let offered = (Some("yarn install --frozen-lockfile".to_owned()), None);
        assert_eq!(packages_made_again(all, &lockfiles, &marks), offered);
    }

    /// The rule for packages as if each of its ways had been tried.
    fn packages_rule() -> ProjectRule {
        shipped("node-modules", |_| true)
    }

    const PACKAGE: &str = "mono/apps/shop";

    /// `mono/apps/shop`, which npm installed before it became a part of the repository `mono`.
    /// The repository holds `top`.
    fn package_in_a_workspace(rule: ProjectRule, top: &[&str]) -> Site {
        let mut site = Site::empty();
        site.rules = vec![rule];
        let packages = code(PACKAGE).join("node_modules");
        let beside = [file("package.json"), file("package-lock.json")];
        site.put(&packages, &beside, &[file(".package-lock.json")]);
        site.move_into(&code("mono"), &packages);
        let top = top.iter().map(|name| file(name));
        site.listing(&code("mono")).extend(top);
        site
    }

    fn answer(site: &Site) -> Answer {
        let found = site.only();
        (found.recipe.map(|recipe| recipe.command), found.hold)
    }

    fn with_npm() -> Answer {
        (Some("npm ci".to_owned()), None)
    }

    // pnpm puts its mark only at the top, and leaves the one of npm in the package.
    #[test]
    fn holds_a_package_in_a_workspace_of_another_tool() {
        let lockfiles = ["pnpm-lock.yaml", "yarn.lock", "bun.lock", "deno.lock"];
        let at_the_top =
            lockfiles.map(|name| answer(&package_in_a_workspace(packages_rule(), &[name])));
        assert_eq!(at_the_top, lockfiles.map(|_| several()));

        let between = lockfiles.map(|name| {
            let mut site = package_in_a_workspace(packages_rule(), &[]);
            site.listing(&code("mono/apps")).push(file(name));
            answer(&site)
        });
        assert_eq!(between, lockfiles.map(|_| several()));
    }

    #[test]
    fn a_way_above_that_was_not_tried_is_a_doubt_as_well() {
        let only_npm = shipped("node-modules", |at| at == 0);
        let site = package_in_a_workspace(only_npm, &["pnpm-lock.yaml"]);
        assert_eq!(answer(&site), several());
    }

    #[test]
    fn a_workspace_of_the_same_tool_is_no_doubt() {
        for top in [
            &["package.json"][..],
            &["package-lock.json"],
            &["npm-shrinkwrap.json"],
        ] {
            let site = package_in_a_workspace(packages_rule(), top);
            assert_eq!(answer(&site), with_npm(), "{top:?}");
        }
    }

    // Both kinds of Yarn have the same lockfile, so the one above may be of the other kind.
    #[test]
    fn holds_what_yarn_installed_below_another_lockfile_of_yarn() {
        let mut site = package_in_a_workspace(packages_rule(), &["yarn.lock"]);
        let packages = code(PACKAGE).join("node_modules");
        *site.listing(&code(PACKAGE)) = vec![file("package.json"), file("yarn.lock")];
        *site.listing(&packages) = vec![file(".yarn-integrity")];
        assert_eq!(answer(&site), several());
    }

    // What lies around the repository is another project.
    #[test]
    fn looks_no_further_up_than_the_repository() {
        let mut site = Site::empty();
        site.rules = vec![packages_rule()];
        let top = code("mono/node_modules");
        let beside = [file("package.json"), file("pnpm-lock.yaml")];
        site.put(&top, &beside, &[file(".modules.yaml")]);
        site.listing(Path::new(ROOT))
            .push(file("package-lock.json"));
        let with_pnpm = (Some("pnpm install --frozen-lockfile".to_owned()), None);
        assert_eq!(answer(&site), with_pnpm);

        // One that is nested in another ends at its own top.
        let mut nested = package_in_a_workspace(packages_rule(), &["pnpm-lock.yaml"]);
        let packages = code(PACKAGE).join("node_modules");
        let own = Ok(Some(code(PACKAGE)));
        nested.fakes.disk.repositories.insert(packages, own);
        nested.fakes.system.working.insert(code(PACKAGE), Ok(false));
        assert_eq!(answer(&nested), with_npm());
    }

    // Nothing says where a project ends there. A question about a folder above would panic.
    #[test]
    fn looks_at_nothing_above_a_project_outside_of_git() {
        let mut site = package_in_a_workspace(packages_rule(), &["pnpm-lock.yaml"]);
        let packages = code(PACKAGE).join("node_modules");
        site.fakes.disk.repositories.insert(packages, Ok(None));
        for above in ["mono", "mono/apps"] {
            site.fakes.disk.entries.remove(&code(above));
        }
        site.fakes.system.working.insert(code(PACKAGE), Ok(false));
        assert_eq!(answer(&site), with_npm());
    }

    #[test]
    fn holds_a_package_when_a_folder_above_cannot_be_read() {
        for above in ["mono", "mono/apps"] {
            let mut site = package_in_a_workspace(packages_rule(), &[]);
            site.cannot_list(&code(above), PortError::Denied);
            assert_eq!(answer(&site), (None, Some(denied())), "{above}");
        }
    }

    // As for a mark: nothing is taken for granted from it.
    #[test]
    fn a_record_with_another_spelling_or_kind_is_a_doubt_as_well() {
        let odd = || {
            [
                file("PNPM-lock.yaml"),
                folder("pnpm-lock.yaml"),
                link("pnpm-lock.yaml"),
            ]
        };
        let above = odd().map(|record| {
            let mut site = package_in_a_workspace(packages_rule(), &[]);
            site.listing(&code("mono")).push(record);
            answer(&site)
        });
        assert_eq!(above, [several(), several(), several()]);

        let beside = odd().map(|record| {
            let mut site = package_in_a_workspace(packages_rule(), &[]);
            site.listing(&code(PACKAGE)).push(record);
            let packages = code(PACKAGE).join("node_modules");
            site.listing(&packages).push(file(".modules.yaml"));
            answer(&site)
        });
        assert_eq!(beside, [several(), several(), several()]);
    }

    #[test]
    fn a_way_above_counts_only_for_the_folder_that_it_makes() {
        let environment = |name: &str| {
            let mut site = Site::empty();
            site.rules = vec![shipped("python-venv", |_| true)];
            let folder = code("mono/api").join(name);
            site.put(&folder, &[file("requirements.txt")], &[file("pyvenv.cfg")]);
            site.move_into(&code("mono"), &folder);
            site.listing(&code("mono")).push(file("uv.lock"));
            answer(&site)
        };
        assert_eq!(environment(".venv"), several());
        let pip = "python3 -m venv venv && venv/bin/pip install -r requirements.txt";
        assert_eq!(environment("venv"), (Some(pip.to_owned()), None));
    }

    #[test]
    fn asks_git_about_no_folder_that_a_record_above_holds() {
        let mut site = package_in_a_workspace(packages_rule(), &["pnpm-lock.yaml"]);
        site.fakes.disk.seen_by_git.clear();
        let found = site.only();
        assert_eq!(found.hold, Some(Hold::SeveralRecords));
        assert_eq!(found.repository, Repository::At(code("mono")));
    }

    #[test]
    fn lists_a_folder_above_once_for_all_that_lie_below_it() {
        let site = monorepo();
        site.holds();
        let times = listed(&site)
            .iter()
            .filter(|dir| **dir == code("mono"))
            .count();
        assert_eq!(times, 1);
    }

    // npm 6 leaves no mark. So that none is there does not say that it was Bun.
    #[test]
    fn a_way_without_a_mark_needs_to_be_the_only_one() {
        let beside_bun = |lockfile: &str, marks: &[Named]| {
            packages_made_again(packages_rule(), &["bun.lock", lockfile], marks)
        };
        let lockfiles = [
            "package-lock.json",
            "npm-shrinkwrap.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "deno.lock",
        ];
        assert_eq!(
            lockfiles.map(|name| beside_bun(name, &[])),
            lockfiles.map(|_| several())
        );

        let bun = (Some("bun install --frozen-lockfile".to_owned()), None);
        assert_eq!(beside_bun("bun.lockb", &[]), bun);
        // The mark of a third tool speaks against both.
        let nothing = (None, Some(Hold::OtherRecord));
        assert_eq!(beside_bun("yarn.lock", &[file(".modules.yaml")]), nothing);
    }

    #[test]
    fn knows_what_deno_installed_by_the_folder_that_it_keeps_inside() {
        let of_deno = [folder(".deno")];
        let made_again = |lockfiles: &[&str], marks: &[Named]| {
            packages_made_again(packages_rule(), lockfiles, marks)
        };
        let deno = (Some("deno ci".to_owned()), None);
        assert_eq!(made_again(&["deno.lock"], &of_deno), deno);
        let nothing = (None, Some(Hold::OtherRecord));
        assert_eq!(made_again(&["deno.lock"], &[file(".deno")]), nothing);
        assert_eq!(made_again(&["bun.lock"], &of_deno), nothing);
        let both = [file(".package-lock.json"), folder(".deno")];
        assert_eq!(
            made_again(&["package-lock.json", "deno.lock"], &both),
            several()
        );

        let as_shipped = find_project(&embedded_projects(), "node-modules")
            .unwrap()
            .clone();
        let (command, hold) = packages_made_again(as_shipped, &["deno.lock"], &of_deno);
        assert_eq!(
            (command.as_deref(), hold),
            (Some("deno ci"), Some(Hold::NotVerified))
        );
    }

    #[test]
    fn holds_an_environment_that_pip_or_another_tool_could_have_filled() {
        let inside = [file("pyvenv.cfg")];
        let made_again = |name: &str, lockfile: &str| {
            let beside = [file(lockfile), file("requirements.txt")];
            let all = shipped("python-venv", |_| true);
            let found = Site::of(all, name, &beside, &inside).only();
            (found.recipe.map(|recipe| recipe.command), found.hold)
        };
        let lockfiles = ["uv.lock", "poetry.lock", "pdm.lock", "Pipfile.lock"];
        let held = lockfiles.map(|lockfile| made_again(".venv", lockfile));
        assert_eq!(held, lockfiles.map(|_| several()));

        // Only pip fills a `venv`. The others never make a folder of that name.
        let pip = "python3 -m venv venv && venv/bin/pip install -r requirements.txt";
        let offered = || (Some(pip.to_owned()), None);
        let found = lockfiles.map(|lockfile| made_again("venv", lockfile));
        assert_eq!(found, lockfiles.map(|_| offered()));
    }

    /// What an environment called `name` beside `uv.lock` is made again with.
    fn environment_made_again(ways: &[String], name: &str) -> Answer {
        let folder = "names = [\".venv\", \"venv\"]\nmarks = [\"pyvenv.cfg\"]";
        let rule = rule("ways", folder, &ways.concat());
        let found = Site::of(rule, name, &[file("uv.lock")], &[file("pyvenv.cfg")]).only();
        (found.recipe.map(|recipe| recipe.command), found.hold)
    }

    #[test]
    fn a_way_that_makes_another_folder_is_as_if_it_were_not_there() {
        let dotted = again("dotted", "file = \"uv.lock\"\nfolder = \".venv\"", TRIED);
        let found = |command: &str| (Some(command.to_owned()), None);
        let one = [dotted.clone()];
        assert_eq!(environment_made_again(&one, ".venv"), found("dotted"));
        let nothing = (None, Some(Hold::NoRecord));
        assert_eq!(environment_made_again(&one, "venv"), nothing);

        // The one that was tried makes the other folder, so it does not count for this one.
        let plain = again("plain", "file = \"uv.lock\"\nfolder = \"venv\"", "pending");
        let both = [dotted, plain];
        assert_eq!(environment_made_again(&both, ".venv"), found("dotted"));
        let pending = (Some("plain".to_owned()), Some(Hold::NotVerified));
        assert_eq!(environment_made_again(&both, "venv"), pending);
    }

    /// The questions for Git, in order: the repository, and the folders in it.
    fn asked_git(site: &Site) -> Vec<(PathBuf, Vec<PathBuf>)> {
        let asked = |call| match call {
            Call::SeesAny(repository, folders) => Some((repository, folders)),
            _ => None,
        };
        site.fakes.calls().into_iter().filter_map(asked).collect()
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

    // The ports may work on several at the same time, so they are told of all of them at once.
    #[test]
    fn measures_the_approved_folders_together_and_asks_about_all_repositories_first() {
        let mut site = monorepo();
        let mut link = facts(&code("mono/c/build"));
        link.crosses_symlink = true;
        site.fakes.disk.facts.insert(code("mono/c/build"), Ok(link));
        let seen = &mut site.fakes.disk.seen_by_git;
        seen.insert(code("mono/b/build"), Ok(true));

        site.holds();

        let approved = builds(&["mono/a", "mono/b", "solo"]);
        assert_eq!(site.fakes.begun(), std::slice::from_ref(&approved));
        assert_eq!(site.fakes.measured(), approved);
        let expected = [
            (code("mono"), builds(&["mono/a", "mono/b"])),
            (code("solo"), builds(&["solo"])),
            (code("mono"), builds(&["mono/a"])),
            (code("mono"), builds(&["mono/b"])),
        ];
        assert_eq!(asked_git(&site), expected);
    }

    /// Git that forgets some of the questions it is asked together.
    struct Forgets<'a>(&'a dyn Git);

    impl Git for Forgets<'_> {
        fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError> {
            self.0.repository_of(folder)
        }

        fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError> {
            self.0.sees_any(repository, folders)
        }

        fn sees_any_of_each(&self, questions: &[InRepository]) -> Vec<Result<bool, PortError>> {
            questions.iter().skip(1).map(|_| Ok(false)).collect()
        }
    }

    #[test]
    fn holds_a_folder_whose_answer_from_git_is_missing() {
        let site = Site::ready();
        let read = site.fakes.read();
        let git = Forgets(read.git);
        let read = ReadPorts { git: &git, ..read };

        let folders = survey(&site.rules, &site.policy, &read).unwrap().folders;

        assert_eq!(folders.len(), 1);
        let hold = &folders[0].hold;
        assert!(matches!(hold, Some(Hold::GitUnknown(_))), "{hold:?}");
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

    // Each question would be waited for as long again. Another repository may be well.
    #[test]
    fn does_not_ask_again_when_git_did_not_answer_in_time() {
        let mut site = monorepo();
        let slow = PortError::TimedOut("git".to_owned());
        let seen = &mut site.fakes.disk.seen_by_git;
        seen.insert(code("mono/b/build"), Err(slow.clone()));

        let holds = site.holds();

        let unknown = || Some(Hold::GitUnknown(slow.clone()));
        let expected = [
            ("mono/a", unknown()),
            ("mono/b", unknown()),
            ("mono/c", unknown()),
            ("solo", None),
        ];
        assert_eq!(holds, held(&expected));
        let together = (code("mono"), builds(&["mono/a", "mono/b", "mono/c"]));
        let alone = (code("solo"), builds(&["solo"]));
        assert_eq!(asked_git(&site), [together, alone]);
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

        assert_eq!((found.hold, found.repository), (None, Repository::None));
    }

    #[test]
    fn takes_the_repository_for_the_project_or_else_the_folder_around() {
        let mut site = Site::empty();
        let inside = site.add("mono/apps/shop");
        site.move_into(&code("mono"), &inside);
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

    /// The only folder that `java` was asked about.
    fn asked_about(site: &Site) -> PathBuf {
        let mut asked = asked_projects(site);
        assert_eq!(asked.len(), 1, "{asked:?}");
        let (names, project) = asked.remove(0);
        assert_eq!(names, ["java"]);
        project
    }

    // sbt is started beside `project`, and builds the build itself in `project/target`.
    #[test]
    fn a_program_works_above_the_folder_that_the_rule_names() {
        let properties = [file("build.properties")];
        let mut site = built_by_sbt("ledger/project/target", &properties);
        assert_eq!(site.only().hold, None);
        assert_eq!(asked_about(&site), code("ledger"));

        site.fakes.system.working.insert(code("ledger"), Ok(true));
        assert_eq!(site.only().hold, Some(Hold::ProjectInUse));
    }

    #[test]
    fn takes_the_folder_above_only_where_the_rule_names_the_one_around() {
        let build = [file("build.sbt")];
        let properties = [file("build.properties")];
        for (folder, beside, project) in [
            ("ledger/target", &build, "ledger"),
            // Without `build.properties` it is the build of `ledger` all the same.
            ("ledger/project/target", &build, "ledger"),
            // The build of the build, which the same sbt makes.
            ("ledger/project/project/target", &properties, "ledger"),
        ] {
            let site = built_by_sbt(folder, beside);
            assert_eq!(site.only().hold, None, "{folder}");
            assert_eq!(asked_about(&site), code(project), "{folder}");
        }

        let mut other = Site::empty();
        let build = other.add("project");
        other.fakes.disk.repositories.insert(build, Ok(None));
        assert_eq!(other.only().hold, None);
        assert_eq!(asked_projects(&other)[0].1, code("project"));
    }

    #[test]
    fn a_repository_is_the_project_also_of_a_folder_that_the_rule_names() {
        let mut site = built_by_sbt("mono/ledger/project/target", &[file("build.properties")]);
        let target = code("mono/ledger/project/target");
        let disk = &mut site.fakes.disk;
        disk.repositories
            .insert(target.clone(), Ok(Some(code("mono"))));
        disk.seen_by_git.insert(target, Ok(false));

        assert_eq!(site.only().hold, None);
        assert_eq!(asked_about(&site), code("mono"));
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
        for (answer, hold) in [
            (Ok(true), Hold::InUse),
            (Err(odd()), Hold::UseUnknown(odd())),
        ] {
            let mut site = monorepo();
            let used = code("mono/b/build");
            site.fakes.system.used.insert(used, answer);

            let expected = [
                ("mono/a", None),
                ("mono/b", Some(hold)),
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
            let listing = site.fakes.disk.entries.entry(root.clone());
            listing.or_insert(Ok(Vec::new()));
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

    #[test]
    fn searches_nothing_when_a_later_root_cannot_be_searched() {
        for (root, problem) in [
            ("/Users/u/code/app/build", RootProblem::InBuildFolder),
            ("/Users/u/work", RootProblem::Unreadable(PortError::Denied)),
        ] {
            let mut site = Site::ready();
            name_roots(&mut site, &["/Users/u/code/other", root]);
            site.cannot_list(Path::new("/Users/u/work"), PortError::Denied);

            let error = site.survey().unwrap_err();

            assert_eq!(error, (PathBuf::from(root), problem));
            assert!(searched(&site).is_empty(), "{root}");
        }
    }

    // Only the outer one is searched, and the other was named all the same.
    #[test]
    fn looks_at_a_named_folder_that_lies_in_another_named_one() {
        for (inner, problem) in [
            ("/Users/u/code/app/build", RootProblem::InBuildFolder),
            (
                "/Users/u/code/closed",
                RootProblem::Unreadable(PortError::Denied),
            ),
        ] {
            for roots in [[inner, ROOT], [ROOT, inner]] {
                let mut site = Site::ready();
                name_roots(&mut site, &roots);
                site.cannot_list(Path::new("/Users/u/code/closed"), PortError::Denied);

                let error = site.survey().unwrap_err();

                assert_eq!(error, (PathBuf::from(inner), problem.clone()), "{roots:?}");
                assert!(searched(&site).is_empty(), "{roots:?}");
            }
        }
    }

    // Nothing is prepared for the folder around home, so a look there would panic.
    #[test]
    fn does_not_look_at_home_or_above_for_a_build_folder() {
        let mut site = Site::empty();
        site.policy.home = PathBuf::from("/Users/build");

        assert_eq!(problem(&mut site, "/Users/build/code"), None);
        assert!(listed(&site).is_empty());
    }
}
