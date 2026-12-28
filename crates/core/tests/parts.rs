//! Build folders that also hold something foreign, against fake ports. Only the parts that the
//! tool surely made may go. Nothing here can remove anything.

#[expect(dead_code, reason = "the fakes for caches are not used here")]
mod support;

// Clippy allows `unwrap` in test helpers only inside an item marked like this.
#[cfg(test)]
#[expect(
    dead_code,
    reason = "some of it only serves the survey of whole folders"
)]
#[path = "support/site.rs"]
mod site;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use desilt_core::clean::{Outcome, Status, execute};
    use desilt_core::guard::Refusal;
    use desilt_core::plan::{Operation, Plan, Removal, Subject, build_for_projects};
    use desilt_core::ports::{Measurement, Named, NamedKind, PortError};
    use desilt_core::projects::BuildFolder;
    use desilt_core::rule::{ProjectRule, Verified};
    use desilt_core::survey::Hold;
    use desilt_core::usage::Bytes;

    use crate::site::{Site, TRIED, again, app, build, code, denied, file, folder, odd, rule};
    use crate::support::{Call, facts, measurement};

    /// `build` beside `tool.toml`, of which each folder with a `.lock` can go alone.
    fn tool_with_parts(verified: &str) -> ProjectRule {
        let signs = r#"
names = ["build"]
beside = [["tool.toml"]]
marks = [".tool"]
known = [".tool", "debug/", "release/", "doc/"]
known_folders_with = [".lock"]
"#;
        let parts = format!(
            "\n[parts]\nwith = [\".lock\"]\nsource = \"https://example.com\"\n\
             verified = \"{verified}\"\n"
        );
        rule("tool", signs, &(again("tool build", "", TRIED) + &parts))
    }

    fn part(name: &str) -> PathBuf {
        build().join(name)
    }

    /// Has `app/build` hold a folder `name` with these names in it, which measures 1 MB.
    fn add(site: &mut Site, name: &str, inside: &[Named]) {
        site.listing(&build()).push(folder(name));
        let disk = &mut site.fakes.disk;
        disk.entries.insert(part(name), Ok(inside.to_vec()));
        disk.facts.insert(part(name), Ok(facts(&part(name))));
        disk.measurements
            .insert(part(name), Ok(measurement(1_000_000)));
    }

    /// `app/build` with `release` and `debug`, which can go alone, and `doc`, whose name says
    /// nothing. All of it measures 1 GB.
    fn clean() -> Site {
        let beside = [file("tool.toml"), folder("build")];
        let mut site = Site::of(tool_with_parts(TRIED), "build", &beside, &[file(".tool")]);
        for name in ["release", "debug"] {
            add(&mut site, name, &[file(".lock"), folder("deps")]);
        }
        add(&mut site, "doc", &[file("index.html")]);
        site.change_measurement(|all| *all = measurement(1_000_000_000));
        site
    }

    /// The same, and somebody put `samples` there too.
    fn mixed() -> Site {
        let mut site = clean();
        add(&mut site, "samples", &[file("one.txt")]);
        site
    }

    fn foreign() -> Option<Hold> {
        Some(Hold::Foreign("samples".to_owned()))
    }

    fn targets(found: &BuildFolder) -> Vec<PathBuf> {
        let targets = found.targets.iter();
        targets.map(|one| one.path.as_path().to_owned()).collect()
    }

    /// That the folder is held as a whole, with nothing said about parts.
    fn assert_whole_and_held(site: &Site) {
        let found = site.only();
        assert_eq!(found.hold, foreign());
        assert_eq!((targets(&found), &found.foreign), (vec![build()], &None));
        assert_eq!((found.parts(), &found.recipe), (None, &None));
    }

    #[test]
    fn offers_only_the_parts_beside_something_foreign() {
        let found = mixed().only();

        assert_eq!(found.hold, None);
        assert_eq!(found.path, build());
        assert_eq!(found.foreign.as_deref(), Some("samples"));
        assert_eq!(targets(&found), [part("debug"), part("release")]);
        let parts = [part("debug"), part("release")];
        assert_eq!(found.parts().unwrap(), parts.each_ref());
        assert_eq!(found.usage().reclaimable().at_least, Bytes(2_000_000));
        assert_eq!(found.recipe.unwrap().command, "tool build");
    }

    #[test]
    fn offers_the_whole_folder_when_nothing_foreign_is_in_it() {
        let found = clean().only();

        assert_eq!(found.hold, None);
        assert_eq!((targets(&found), found.foreign), (vec![build()], None));
    }

    #[test]
    fn takes_a_part_by_what_it_holds_and_not_by_its_name() {
        let mut site = mixed();
        add(&mut site, "bench", &[file(".lock")]);

        let expected = [part("bench"), part("debug"), part("release")];
        assert_eq!(targets(&site.only()), expected);
    }

    #[test]
    fn holds_the_whole_folder_when_nothing_in_it_is_surely_the_tool_s() {
        let unlike: [Vec<Named>; 5] = [
            Vec::new(),
            vec![file("app")],
            vec![folder(".lock")],
            vec![Named {
                name: ".lock".into(),
                kind: NamedKind::Other,
            }],
            vec![file(".LOCK")],
        ];
        for inside in unlike {
            let mut site = mixed();
            for name in ["debug", "release"] {
                *site.listing(&part(name)) = inside.clone();
            }
            assert_whole_and_held(&site);
        }
    }

    #[test]
    fn does_not_follow_a_link_to_a_part() {
        let mut site = mixed();
        for named in site.listing(&build()) {
            if named.name == "debug" {
                named.kind = NamedKind::Other;
            }
        }
        // The link itself is foreign now, and the first by its name.
        let found = site.only();
        assert_eq!(found.foreign.as_deref(), Some("debug"));
        assert_eq!(targets(&found), [part("release")]);
    }

    #[test]
    fn holds_the_whole_folder_when_the_rule_says_nothing_about_parts() {
        let mut site = mixed();
        site.rules[0].parts = None;

        assert_whole_and_held(&site);
        assert_eq!(site.fakes.measured(), [build()]);
    }

    #[test]
    fn shows_parts_that_nobody_has_tried_to_remove_without_offering_them() {
        let mut site = mixed();
        site.rules = vec![tool_with_parts("pending")];

        let found = site.only();

        assert_eq!(found.hold, Some(Hold::NotVerified));
        assert_eq!(found.foreign.as_deref(), Some("samples"));
        assert_eq!(targets(&found), [part("debug"), part("release")]);
        site.rules = vec![tool_with_parts(TRIED)];
        site.rules[0].again[0].evidence.verified = Verified::Pending;
        assert_eq!(site.only().hold, Some(Hold::NotVerified));
    }

    type Fault = fn(&mut Site);

    fn change(site: &mut Site, change: impl FnOnce(&mut Measurement)) {
        let measured = site.fakes.disk.measurements.get_mut(&part("debug"));
        change(measured.unwrap().as_mut().unwrap());
    }

    /// What keeps `debug` where it is, and nothing else.
    const FAULTS: [Fault; 7] = [
        |site| {
            let facts = site.fakes.disk.facts.get_mut(&part("debug")).unwrap();
            facts.as_mut().unwrap().owned_by_user = false;
        },
        |site| {
            let facts = site.fakes.disk.facts.get_mut(&part("debug")).unwrap();
            facts.as_mut().unwrap().identity.device = 2;
        },
        |site| {
            let gone = Err(PortError::NotFound);
            site.fakes.disk.facts.insert(part("debug"), gone);
        },
        |site| {
            let denied = Err(PortError::Denied);
            site.fakes.disk.measurements.insert(part("debug"), denied);
        },
        |site| {
            let gone = Err(PortError::NotFound);
            site.fakes.disk.measurements.insert(part("debug"), gone);
        },
        |site| change(site, |found| found.contains_repository = true),
        |site| change(site, |found| found.unreadable = 1),
    ];

    #[test]
    fn leaves_out_only_the_part_that_has_a_fault() {
        for (number, spoil) in FAULTS.into_iter().enumerate() {
            let mut site = mixed();
            spoil(&mut site);

            let found = site.only();

            assert_eq!(found.hold, None, "fault {number}");
            assert_eq!(targets(&found), [part("release")], "fault {number}");
            site.lose(&build(), "release");
            assert_whole_and_held(&site);
        }
    }

    // It stays, so what is in it does not matter.
    #[test]
    fn a_repository_in_what_is_foreign_does_not_hold_the_parts() {
        let mut site = mixed();
        site.change_measurement(|all| {
            all.contains_repository = true;
            all.unreadable = 3;
        });

        let found = site.only();

        assert_eq!(found.hold, None);
        assert!(found.targets.iter().all(|target| target.unreadable == 0));
    }

    #[test]
    fn git_and_the_programs_are_asked_about_the_whole_folder() {
        let site = mixed();
        assert_eq!(site.only().hold, None);

        let calls = site.fakes.calls();
        assert!(calls.contains(&Call::SeesAny(app(), vec![build()])));
        assert!(calls.contains(&Call::AnyRunningFrom(vec![build()])));
        let names = vec!["tool-app".to_owned()];
        assert!(calls.contains(&Call::AnyWorkingIn(names, app())));
    }

    /// What holds the parts too, as it is about the folder around them.
    fn about_the_whole() -> Vec<(Hold, Fault)> {
        vec![
            (Hold::SeenByGit, |site| {
                site.fakes.disk.seen_by_git.insert(build(), Ok(true));
            }),
            (Hold::GitUnknown(odd()), |site| {
                site.fakes.disk.repositories.insert(build(), Err(odd()));
            }),
            (Hold::InUse, |site| {
                site.fakes.system.used.insert(build(), Ok(true));
            }),
            (Hold::ProjectInUse, |site| {
                site.fakes.system.working.insert(app(), Ok(true));
            }),
        ]
    }

    #[test]
    fn what_is_wrong_with_the_whole_folder_holds_its_parts() {
        for (hold, spoil) in about_the_whole() {
            let mut site = mixed();
            spoil(&mut site);

            let found = site.only();

            assert_eq!(found.hold, Some(hold));
            assert_eq!(targets(&found), [part("debug"), part("release")]);
        }
    }

    // It may be somebody's own, and what could be a part may be among what nobody saw.
    #[test]
    fn holds_everything_when_a_folder_in_it_cannot_be_looked_into() {
        let mut site = mixed();
        site.cannot_list(&part("samples"), PortError::Denied);
        assert_eq!(site.only().hold, Some(denied()));

        let mut site = mixed();
        site.cannot_list(&part("debug"), PortError::Denied);
        assert_whole_and_held(&site);
    }

    #[test]
    fn a_folder_that_the_guard_refuses_has_no_parts() {
        let mut site = mixed();
        site.change_facts(|facts| facts.crosses_symlink = true);

        let found = site.only();

        assert_eq!(found.hold, Some(Hold::Refused(Refusal::Symlink)));
        assert!(found.targets.is_empty());
        assert_eq!(found.parts(), None);
    }

    #[test]
    fn a_part_was_changed_when_the_last_of_them_was() {
        let day = |day: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400);
        let mut site = mixed();
        for (name, time) in [("debug", day(3)), ("release", day(2)), ("samples", day(9))] {
            let measured = site.fakes.disk.measurements.get_mut(&part(name));
            measured.unwrap().as_mut().unwrap().last_changed = Some(time);
        }
        site.change_measurement(|all| all.last_changed = Some(day(9)));

        assert_eq!(site.only().last_changed, Some(day(3)));
    }

    // The slow walks go side by side only when they are begun together.
    #[test]
    fn measures_the_parts_of_all_folders_together() {
        let mut site = mixed();
        let other = code("other/build");
        let inside = [file(".tool"), folder("fast"), folder("notes")];
        site.put(&other, &[file("tool.toml")], &inside);
        let disk = &mut site.fakes.disk;
        let locked = Ok(vec![file(".lock")]);
        disk.entries.insert(other.join("fast"), locked);
        disk.entries.insert(other.join("notes"), Ok(Vec::new()));
        let fast = other.join("fast");
        disk.facts.insert(fast.clone(), Ok(facts(&fast)));
        disk.measurements
            .insert(fast.clone(), Ok(measurement(5_000_000)));

        let folders = site.folders();

        let sizes = folders.iter().map(|one| one.usage().reclaimable().at_least);
        let sizes: Vec<Bytes> = sizes.collect();
        assert_eq!(sizes, [Bytes(5_000_000), Bytes(2_000_000)]);
        assert_eq!(site.fakes.begun(), [[part("debug"), part("release"), fast]]);
    }

    // A build folder can be so large that walking through it twice is felt.
    #[test]
    fn measures_the_whole_folder_only_when_no_part_of_it_can_go() {
        let site = mixed();
        site.only();
        assert_eq!(site.fakes.measured(), [part("debug"), part("release")]);

        let site = clean();
        site.only();
        assert_eq!(site.fakes.measured(), [build()]);

        let mut site = mixed();
        site.lose(&build(), "release");
        change(&mut site, |found| found.unreadable = 1);
        assert_whole_and_held(&site);
        assert_eq!(site.fakes.measured(), [part("debug"), build()]);
    }

    /// What a test about removing has to hold for, whichever way the user chose.
    const BOTH: [Removal; 2] = [Removal::Trash, Removal::Permanent];

    fn planned(found: &BuildFolder, removal: Removal) -> Plan {
        build_for_projects(&[found], removal)
    }

    #[test]
    fn plans_a_step_for_each_part_and_none_for_the_folder() {
        let site = mixed();
        let found = site.only();

        for (removal, operation) in [
            (Removal::Trash, Operation::Trash),
            (Removal::Permanent, Operation::Delete),
        ] {
            let plan = planned(&found, removal);

            let steps = plan.steps().iter();
            let paths: Vec<&Path> = steps.map(|step| step.target.as_path()).collect();
            assert_eq!(paths, [part("debug"), part("release")]);
            for step in plan.steps() {
                assert_eq!(step.operation, operation);
                assert!(matches!(&step.subject, Subject::Part(..)));
                assert_eq!(step.expected.unwrap().at_least, Bytes(1_000_000));
            }
            assert_eq!(plan.expected.at_least, Bytes(2_000_000));
        }
    }

    #[test]
    fn plans_nothing_for_parts_that_are_held() {
        let mut site = mixed();
        site.rules = vec![tool_with_parts("pending")];

        assert!(planned(&site.only(), Removal::Trash).steps().is_empty());
    }

    /// Carries out the plan. The calls made before are forgotten.
    fn carry_out(site: &Site, plan: Plan) -> Vec<Outcome> {
        assert!(!plan.steps().is_empty(), "nothing was planned");
        site.fakes.forget_calls();
        execute(plan, &site.policy, &site.fakes.read(), &site.fakes.write())
    }

    /// Removes the parts of `app/build` after `change` has altered the Mac since the scan.
    fn after_scan(removal: Removal, change: impl FnOnce(&mut Site)) -> (Vec<Status>, Site) {
        let mut site = mixed();
        let mut found = site.only();
        change(&mut site);
        found.rule = site.rules[0].clone();
        let outcomes = carry_out(&site, planned(&found, removal)).into_iter();
        (outcomes.map(|outcome| outcome.status).collect(), site)
    }

    /// The calls that removed something, or would have.
    fn removals(site: &Site) -> Vec<Call> {
        let removes = |call: &Call| {
            let of_a_cache = matches!(call, Call::Trash(_) | Call::Delete(_) | Call::Run(..));
            of_a_cache || matches!(call, Call::TrashFolder(_) | Call::DeleteFolder(_))
        };
        site.fakes.calls().into_iter().filter(removes).collect()
    }

    fn taken(removal: Removal, name: &str) -> Call {
        match removal {
            Removal::Trash => Call::TrashFolder(part(name)),
            Removal::Permanent => Call::DeleteFolder(part(name)),
        }
    }

    #[test]
    fn removes_each_part_and_nothing_else() {
        for removal in BOTH {
            let (statuses, site) = after_scan(removal, |_| {});

            assert_eq!(statuses, [Status::Done, Status::Done]);
            let expected = ["debug", "release"].map(|name| taken(removal, name));
            assert_eq!(removals(&site), expected);
        }
    }

    /// Every call for removing the part `name`, in order. All but its size and its path is asked
    /// about the folder around it.
    fn calls_for(name: &str, removal: Removal) -> Vec<Call> {
        let (names, whole) = (vec!["tool-app".to_owned()], vec![build()]);
        let in_use = || {
            vec![
                Call::RepositoryOf(build()),
                Call::AnyRunningFrom(whole.clone()),
                Call::AnyWorkingIn(names.clone(), app()),
            ]
        };
        let listed = ["release", "debug", "doc", "samples"].map(|name| Call::Entries(part(name)));
        [
            vec![Call::Measure(part(name))],
            in_use(),
            vec![Call::Entries(app()), Call::Entries(build())],
            listed.to_vec(),
            vec![
                Call::RepositoryOf(build()),
                Call::SeesAny(app(), whole.clone()),
            ],
            in_use(),
            vec![
                Call::Started(part(name)),
                Call::Facts(part(name)),
                taken(removal, name),
                Call::Finished(part(name), Status::Done),
            ],
        ]
        .concat()
    }

    #[test]
    fn asks_everything_again_right_before_each_part_goes() {
        for removal in BOTH {
            let (_, site) = after_scan(removal, |_| {});

            let expected = [calls_for("debug", removal), calls_for("release", removal)];
            assert_eq!(site.fakes.calls(), expected.concat());
        }
    }

    const CHANGED: Hold = Hold::Refused(Refusal::ChangedSinceScan);

    /// That both parts are left alone for this reason once `change` was made.
    fn assert_both_stay(hold: &Hold, change: impl Fn(&mut Site)) {
        for removal in BOTH {
            let (statuses, site) = after_scan(removal, &change);

            let skipped = Status::Skipped(hold.clone());
            assert_eq!(statuses, [skipped.clone(), skipped]);
            assert_eq!(removals(&site), []);
        }
    }

    #[test]
    fn leaves_every_part_when_something_is_wrong_with_the_folder_by_now() {
        for (hold, spoil) in about_the_whole() {
            assert_both_stay(&hold, spoil);
        }
        assert_both_stay(&CHANGED, |site| site.lose(&build(), ".tool"));
        assert_both_stay(&CHANGED, |site| site.lose(&app(), "tool.toml"));
        assert_both_stay(&CHANGED, |site| site.rules[0].parts = None);
        assert_both_stay(&Hold::NotVerified, |site| {
            site.rules = vec![tool_with_parts("pending")];
        });
        assert_both_stay(&Hold::WayBackChanged, |site| {
            site.rules[0].again[0].command = "tool make".to_owned();
        });
        assert_both_stay(&denied(), |site| {
            site.cannot_list(&build(), PortError::Denied);
        });
    }

    /// That `debug` is left alone for this reason, and `release` goes all the same.
    fn assert_only_debug_stays(hold: &Hold, change: impl Fn(&mut Site)) {
        for removal in BOTH {
            let (statuses, site) = after_scan(removal, &change);

            assert_eq!(statuses, [Status::Skipped(hold.clone()), Status::Done]);
            assert_eq!(removals(&site), [taken(removal, "release")]);
        }
    }

    #[test]
    fn leaves_only_the_part_that_changed_since_the_scan() {
        assert_only_debug_stays(&CHANGED, |site| site.lose(&part("debug"), ".lock"));
        assert_only_debug_stays(&CHANGED, |site| site.lose(&build(), "debug"));
        assert_only_debug_stays(&CHANGED, |site| {
            let facts = site.fakes.disk.facts.get_mut(&part("debug")).unwrap();
            facts.as_mut().unwrap().identity.inode = 11;
        });
        assert_only_debug_stays(&CHANGED, |site| {
            let gone = Err(PortError::NotFound);
            site.fakes.disk.measurements.insert(part("debug"), gone);
        });
        assert_only_debug_stays(&Hold::Refused(Refusal::Symlink), |site| {
            let facts = site.fakes.disk.facts.get_mut(&part("debug")).unwrap();
            facts.as_mut().unwrap().crosses_symlink = true;
        });
        assert_only_debug_stays(&Hold::Refused(Refusal::ContainsRepository), |site| {
            change(site, |found| found.contains_repository = true);
        });
        assert_only_debug_stays(&denied(), |site| {
            change(site, |found| found.unreadable = 1);
        });
    }

    #[test]
    fn does_not_touch_a_part_that_is_new_since_the_scan() {
        for removal in BOTH {
            let (statuses, site) = after_scan(removal, |site| {
                add(site, "bench", &[file(".lock")]);
            });

            assert_eq!(statuses, [Status::Done, Status::Done]);
            let expected = ["debug", "release"].map(|name| taken(removal, name));
            assert_eq!(removals(&site), expected);
        }
    }

    // The parts are as they were, and the user said yes to them.
    #[test]
    fn removes_the_parts_also_when_what_was_foreign_is_gone_by_now() {
        let (statuses, _) = after_scan(Removal::Trash, |site| site.lose(&build(), "samples"));

        assert_eq!(statuses, [Status::Done, Status::Done]);
    }

    // The user said yes to the whole folder, and not to a part of it.
    #[test]
    fn a_folder_that_got_something_foreign_since_the_scan_is_left_alone_as_a_whole() {
        for removal in BOTH {
            let mut site = clean();
            let found = site.only();
            add(&mut site, "samples", &[file("one.txt")]);

            let outcomes = carry_out(&site, planned(&found, removal));

            let statuses: Vec<_> = outcomes.into_iter().map(|one| one.status).collect();
            assert_eq!(statuses, [Status::Skipped(foreign().unwrap())]);
            assert_eq!(removals(&site), []);
        }
    }

    #[test]
    fn a_part_that_cannot_be_removed_does_not_stop_the_other() {
        let (statuses, site) = after_scan(Removal::Permanent, |site| {
            let stuck = &mut site.fakes.system.stuck;
            stuck.insert(part("debug"), PortError::Denied);
        });

        let expected = [Status::Failed(PortError::Denied), Status::Done];
        assert_eq!(statuses, expected);
        assert_eq!(removals(&site).len(), 2);
    }
}
