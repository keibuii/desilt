//! Planning and removing build folders against fake ports. Nothing here can remove anything.

#[expect(dead_code, reason = "the fakes for caches are not used here")]
mod support;

// Clippy allows `unwrap` in test helpers only inside an item marked like this.
#[cfg(test)]
#[expect(dead_code, reason = "some of it only serves the survey")]
#[path = "support/site.rs"]
mod site;

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::{Path, PathBuf};

    use desilt_core::clean::{Outcome, Status, execute};
    use desilt_core::guard::Refusal;
    use desilt_core::plan::{Operation, Plan, Removal, Subject, build_for_projects};
    use desilt_core::ports::{Git, Measurement, PortError, ReadPorts, RunningApps};
    use desilt_core::projects::BuildFolder;
    use desilt_core::rule::RuleId;
    use desilt_core::survey::Hold;
    use desilt_core::usage::{Bytes, CloneInfo, FileRecord, Usage};

    use crate::site::{
        ROOT, Site, Step, app, asked_projects, build, builds, built_by_sbt, code, file, folder,
        listed, monorepo, pieces, tool, with_custom,
    };
    use crate::support::Call;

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
            let Subject::Build(rule, shown) = &step.subject else {
                panic!("{:?}", step.subject);
            };
            assert_eq!((rule, shown), (&tool(), &tool().again[0]));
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

    // No survey gives one. Should it come about, nobody could say how to have the folder again.
    #[test]
    fn a_folder_that_nothing_makes_again_never_enters_a_plan() {
        let mut found = Site::ready().only();
        assert_eq!(found.hold, None);
        found.recipe = None;

        assert!(planned(&[found], Removal::Trash).steps().is_empty());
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
            Call::AnyWorkingIn(names.clone(), repository.to_owned()),
            Call::Entries(parent),
            Call::Entries(build.clone()),
            Call::RepositoryOf(build.clone()),
            Call::Entries(repository.to_owned()),
            Call::SeesAny(repository.to_owned(), just_it.clone()),
            Call::RepositoryOf(build.clone()),
            Call::AnyRunningFrom(just_it),
            Call::AnyWorkingIn(names, repository.to_owned()),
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

        let asked = || (vec!["tool-app".to_owned()], app());
        assert_eq!(asked_projects(&site), [asked(), asked()]);
    }

    /// Removes what sbt built in `ledger/project`, with `java` at work in `ledger` or not.
    fn remove_the_build_of_a_build(removal: Removal, is_at_work: bool) -> (Status, Site) {
        let mut site = built_by_sbt("ledger/project/target", &[file("build.properties")]);
        let found = site.only();
        assert_eq!(found.hold, None);
        let working = &mut site.fakes.system.working;
        working.insert(code("ledger"), Ok(is_at_work));
        let mut ended = statuses(carry_out(&site, planned(&[found], removal)));
        (ended.remove(0), site)
    }

    #[test]
    fn asks_where_sbt_works_right_before_a_removal() {
        for removal in BOTH {
            let (status, site) = remove_the_build_of_a_build(removal, true);
            assert_eq!(status, Status::Skipped(Hold::ProjectInUse));
            assert!(removals(&site).is_empty());

            let (status, site) = remove_the_build_of_a_build(removal, false);
            assert_eq!(status, Status::Done);
            let asked = || (vec!["java".to_owned()], code("ledger"));
            assert_eq!(asked_projects(&site), [asked(), asked()]);
        }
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

    /// `app` turns out to be a part of a repository around it, which holds `other.lock` or not.
    fn joins_a_workspace(site: &mut Site, with_a_record: bool) {
        site.move_into(Path::new(ROOT), &build());
        if with_a_record {
            site.listing(Path::new(ROOT)).push(file("other.lock"));
        }
    }

    #[test]
    fn leaves_a_folder_alone_when_a_folder_above_has_a_record_of_another_tool_by_now() {
        for removal in BOTH {
            let (status, _) = after_scan(removal, |site| joins_a_workspace(site, false));
            assert_eq!(status, Status::Done);
        }
        assert_skipped(&Hold::SeveralRecords, false, |site| {
            joins_a_workspace(site, true);
        });
        assert_skipped(&Hold::Unreadable(PortError::Denied), false, |site| {
            joins_a_workspace(site, false);
            site.cannot_list(Path::new(ROOT), PortError::Denied);
        });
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

    // It is asked for the project first, then for the proof, and for the project once more. No
    // answer stands for another.
    #[test]
    fn leaves_a_folder_alone_when_git_fails_at_any_question() {
        for good in [0, 1, 2] {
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

    /// Programs that start while Git answers. The first look at them saw none.
    struct Started<'a> {
        apps: &'a dyn RunningApps,
        git: &'a dyn Git,
        has_answered: Cell<bool>,
        /// Whether what starts runs from the folder. Otherwise it works in the project.
        in_the_folder: bool,
    }

    impl Git for Started<'_> {
        fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError> {
            self.git.repository_of(folder)
        }

        fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError> {
            self.has_answered.set(true);
            self.git.sees_any(repository, folders)
        }
    }

    impl RunningApps for Started<'_> {
        fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
            self.apps.any_running(names)
        }

        fn any_running_from(&self, folders: &[PathBuf]) -> Result<bool, PortError> {
            let started = self.has_answered.get() && self.in_the_folder;
            Ok(started || self.apps.any_running_from(folders)?)
        }

        fn any_working_in(&self, names: &[String], project: &Path) -> Result<bool, PortError> {
            let started = self.has_answered.get() && !self.in_the_folder;
            Ok(started || self.apps.any_working_in(names, project)?)
        }
    }

    #[test]
    fn leaves_a_folder_alone_when_a_program_starts_while_git_answers() {
        for (in_the_folder, hold) in [(true, Hold::InUse), (false, Hold::ProjectInUse)] {
            let site = Site::ready();
            let plan = planned(&site.folders(), Removal::Permanent);
            let read = site.fakes.read();
            let started = Started {
                apps: read.apps,
                git: read.git,
                has_answered: Cell::new(false),
                in_the_folder,
            };
            let read = ReadPorts {
                apps: &started,
                git: &started,
                ..read
            };

            let outcomes = execute(plan, &site.policy, &read, &site.fakes.write());

            assert_eq!(statuses(outcomes), [Status::Skipped(hold)]);
            assert!(removals(&site).is_empty());
            assert!(logged(&site).is_empty());
        }
    }

    #[test]
    fn leaves_a_folder_alone_that_its_rule_is_no_longer_about() {
        assert_skipped(&CHANGED, false, |site| site.lose(&app(), "tool.toml"));
    }

    fn takes_the_other_lockfile(site: &mut Site) {
        site.lose(&app(), "tool.lock");
        site.listing(&app()).push(file("other.lock"));
    }

    // The user said yes to `tool install`.
    #[test]
    fn leaves_a_folder_alone_that_another_command_makes_again_by_now() {
        assert_skipped(&Hold::WayBackChanged, false, takes_the_other_lockfile);
    }

    #[test]
    fn another_file_with_the_same_command_changes_nothing() {
        for removal in BOTH {
            let (status, _) = after_scan(removal, |site| {
                takes_the_other_lockfile(site);
                site.rules[0].again[1].command = "tool install".to_owned();
            });
            assert_eq!(status, Status::Done);
        }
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
    fn tells_where_in_the_trash_a_folder_lies_when_the_system_says() {
        let there = PathBuf::from("/Users/u/.Trash/build 18.22.31");
        for known in [Some(there), None] {
            let mut site = Site::ready();
            let trashed = known.iter().map(|there| (build(), there.clone()));
            site.fakes.system.trashed.extend(trashed);

            for (removal, moved_to) in [(Removal::Trash, known), (Removal::Permanent, None)] {
                let outcomes = carry_out(&site, planned(&site.folders(), removal));

                assert_eq!(outcomes[0].status, Status::Done);
                assert_eq!(outcomes[0].moved_to, moved_to);
            }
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
