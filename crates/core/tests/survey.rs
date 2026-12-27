//! The survey against fake ports.

#[expect(dead_code, reason = "the fakes for cleaning are not used here")]
mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use desilt_core::guard::{PathFacts, Refusal};
use desilt_core::plan::{Covered, Operation, Plan, Removal, Step, build};
use desilt_core::ports::{DisplaySize, Measurement, PortError};
use desilt_core::rule::{Location, Precheck, Rule, RuleId, Tier};
use desilt_core::survey::{Hold, Item, Survey, Unrecognized, has_snapshots, survey};
use desilt_core::usage::{Bytes, CloneInfo, FileRecord, Usage};
use support::{
    Call, Fakes, cache, facts, measurement, npm_rule, pnpm_rule, policy, trash_rule, unverified,
    uv_rule, uv_unused_rule,
};

/// Runs the survey, and also returns the ids `on_item` was called with.
fn run(fakes: &Fakes, rules: &[Rule]) -> (Survey, Vec<String>) {
    let mut seen = Vec::new();
    let mut on_item = |item: &Item| seen.push(item.rule.id.0.clone());
    let survey = survey(rules, &policy(), &fakes.read(), &mut on_item);
    (survey, seen)
}

fn holds(survey: &Survey) -> Vec<Option<Hold>> {
    survey.items.iter().map(|item| item.hold.clone()).collect()
}

fn targets(item: &Item) -> Vec<PathBuf> {
    let path = |target: &desilt_core::survey::Target| target.path.as_path().to_owned();
    item.targets.iter().map(path).collect()
}

/// The survey of one rule that finds one folder, after `change` has altered the fakes.
fn one(rule: Rule, change: impl FnOnce(&mut Fakes)) -> (Item, Fakes) {
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("x")]);
    change(&mut fakes);
    let (mut survey, _) = run(&fakes, &[rule]);
    assert_eq!(survey.items.len(), 1);
    (survey.items.remove(0), fakes)
}

fn passes_its_precheck(fakes: &mut Fakes) {
    fakes.system.precheck = Some(Ok(true));
}

fn overlaps(id: &str) -> Option<Hold> {
    Some(Hold::Overlaps(RuleId(id.to_owned())))
}

fn refused(refusal: Refusal) -> Option<Hold> {
    Some(Hold::Refused(refusal))
}

#[test]
fn reports_a_ready_item() {
    let rules = [trash_rule("a"), trash_rule("b")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a")]);
    fakes.finds(&rules[1], &[cache("b")]);

    let (survey, seen) = run(&fakes, &rules);

    assert_eq!(seen, ["a", "b"]);
    assert_eq!(holds(&survey), [None, None]);
    assert_eq!(targets(&survey.items[0]), [cache("a")]);
    let usage = &survey.items[0].targets[0].usage;
    assert_eq!(usage.reclaimable().at_least, Bytes(1_000_000));
}

#[test]
fn leaves_out_a_cache_that_is_not_on_this_mac() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.locates(&rule, Ok(Vec::new()));

    let (survey, seen) = run(&fakes, &[rule]);

    assert!(survey.items.is_empty());
    assert!(seen.is_empty());
}

#[test]
fn holds_but_still_measures_when_the_app_is_running() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.answers_running(&trash_rule("a"), Ok(true));
    });

    assert_eq!(item.hold, Some(Hold::AppRunning));
    assert_eq!(targets(&item), [cache("x")]);
}

#[test]
fn holds_when_it_cannot_tell_whether_the_app_is_running() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.answers_running(&trash_rule("a"), Err(PortError::Denied));
    });

    assert_eq!(item.hold, Some(Hold::UseUnknown(PortError::Denied)));
}

/// The folders that the survey asked about, one list for each time it asked.
fn asked_about(fakes: &Fakes) -> Vec<Vec<PathBuf>> {
    let folders = |call| match call {
        Call::AnyRunningFrom(folders) => Some(folders),
        _ => None,
    };
    fakes.calls().into_iter().filter_map(folders).collect()
}

#[test]
fn holds_a_cache_that_a_program_runs_from() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("x"), cache("y")]);
    fakes.system.in_use = Some(Ok(true));

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [Some(Hold::InUse)]);
    assert_eq!(targets(&survey.items[0]), [cache("x"), cache("y")]);
    assert_eq!(fakes.measured(), [cache("x"), cache("y")]);
    assert_eq!(asked_about(&fakes), [[cache("x"), cache("y")]]);
}

#[test]
fn holds_when_it_cannot_tell_whether_a_program_runs_from_it() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.system.in_use = Some(Err(PortError::Denied));
    });

    assert_eq!(item.hold, Some(Hold::UseUnknown(PortError::Denied)));
}

// What is known says more than that something is not.
#[test]
fn a_program_that_was_seen_is_reported_before_one_that_was_not() {
    for (app, from_it, hold) in [
        (Ok(true), Err(PortError::Denied), Hold::AppRunning),
        (Err(PortError::Denied), Ok(true), Hold::InUse),
    ] {
        let (item, _) = one(trash_rule("a"), |fakes| {
            fakes.answers_running(&trash_rule("a"), app);
            fakes.system.in_use = Some(from_it);
        });

        assert_eq!(item.hold, Some(hold));
    }
}

#[test]
fn does_not_ask_without_targets() {
    let (item, fakes) = one(trash_rule("a"), |fakes| {
        fakes.system.in_use = Some(Ok(true));
        let denied = Err(PortError::Denied);
        fakes.disk.facts.insert(cache("x"), denied);
    });

    assert_eq!(item.hold, Some(Hold::Unreadable(PortError::Denied)));
    assert!(asked_about(&fakes).is_empty());
}

#[test]
fn running_app_is_reported_before_in_use() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.answers_running(&trash_rule("a"), Ok(true));
        fakes.system.in_use = Some(Ok(true));
    });

    assert_eq!(item.hold, Some(Hold::AppRunning));
}

#[test]
fn holds_an_unverified_rule() {
    let (item, _) = one(unverified(trash_rule("a")), |_| {});

    assert_eq!(item.hold, Some(Hold::NotVerified));
    assert_eq!(targets(&item), [cache("x")]);
}

#[test]
fn holds_a_missing_tool() {
    let rule = npm_rule();
    let mut fakes = Fakes::new();
    fakes.locates(&rule, Err(PortError::ToolMissing("npm".to_owned())));

    let (survey, seen) = run(&fakes, &[rule]);

    assert_eq!(seen, ["npm-cache"]);
    assert_eq!(holds(&survey), [Some(Hold::ToolMissing("npm".to_owned()))]);
    assert!(survey.items[0].targets.is_empty());
}

#[test]
fn holds_a_tool_that_could_not_say_where_its_cache_is() {
    let errors = [
        PortError::TimedOut("npm".to_owned()),
        PortError::Other("`npm` failed: exit status: 3".to_owned()),
    ];
    for error in errors {
        let rule = npm_rule();
        let mut fakes = Fakes::new();
        fakes.locates(&rule, Err(error.clone()));

        let (survey, _) = run(&fakes, &[rule]);

        let failed = Hold::ToolFailed("npm".to_owned(), error);
        assert_eq!(holds(&survey), [Some(failed)]);
        assert!(survey.items[0].targets.is_empty());
        assert_eq!(survey.items[0].unreadable(), None);
    }
}

#[test]
fn holds_fixed_paths_that_cannot_be_looked_for() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.locates(&rule, Err(PortError::Denied));

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [Some(Hold::Unreadable(PortError::Denied))]);
}

fn partly_unread() -> Measurement {
    Measurement {
        unreadable: 2,
        ..measurement(5)
    }
}

#[test]
fn counts_the_unread_entries_of_an_item_that_was_measured_whole() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        let found = Ok(partly_unread());
        fakes.disk.measurements.insert(cache("x"), found);
    });

    assert_eq!(item.unreadable(), Some(2));
}

#[test]
fn gives_no_count_when_a_path_was_left_unmeasured() {
    let denied: Result<PathFacts, _> = Err(PortError::Denied);
    let mut link = facts(&cache("y"));
    link.crosses_symlink = true;
    for other in [denied, Ok(link)] {
        let rule = trash_rule("a");
        let mut fakes = Fakes::new();
        fakes.finds(&rule, &[cache("x"), cache("y")]);
        fakes.disk.facts.insert(cache("y"), other);
        let found = Ok(partly_unread());
        fakes.disk.measurements.insert(cache("x"), found);

        let (survey, _) = run(&fakes, &[rule]);

        assert_eq!(survey.items[0].targets.len(), 1);
        assert_eq!(survey.items[0].unreadable(), None);
    }
}

#[test]
fn gives_no_count_for_a_folder_that_is_not_measured() {
    let (item, _) = one(pnpm_rule(), passes_its_precheck);

    assert_eq!(item.unreadable(), None);
}

#[test]
fn adds_up_what_the_targets_of_an_item_hold() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("x"), cache("y")]);
    for (name, bytes) in [("x", 5), ("y", 7)] {
        let found = Ok(measurement(bytes));
        fakes.disk.measurements.insert(cache(name), found);
    }

    let (survey, _) = run(&fakes, &[rule]);

    let usage = survey.items[0].usage();
    assert_eq!(usage.reclaimable().at_least, Bytes(12));
}

#[test]
fn holds_a_failed_precheck() {
    for answer in [Ok(false), Err(PortError::Denied)] {
        let (item, fakes) = one(uv_rule(), |fakes| fakes.system.precheck = Some(answer));

        let check = Precheck::UvLinkModeNotSymlink;
        assert_eq!(item.hold, Some(Hold::PrecheckFailed(check)));
        let asked = Call::Passes(check);
        assert!(fakes.calls().contains(&asked));
    }
}

#[test]
fn offers_a_rule_whose_precheck_passes() {
    let (item, _) = one(uv_rule(), passes_its_precheck);

    assert_eq!(item.hold, None);
}

fn with_repository(fakes: &mut Fakes) {
    let mut found = measurement(1_000_000);
    found.contains_repository = true;
    fakes.disk.measurements.insert(cache("x"), Ok(found));
}

#[test]
fn holds_a_folder_that_contains_a_repository() {
    let (item, _) = one(trash_rule("a"), with_repository);
    assert_eq!(item.hold, refused(Refusal::ContainsRepository));
    assert_eq!(targets(&item), [cache("x")]);

    let mut allowed = trash_rule("a");
    allowed.safety.allow_git = Some("It clones dependencies here".to_owned());
    assert_eq!(one(allowed, with_repository).0.hold, None);

    assert_eq!(one(npm_rule(), with_repository).0.hold, None);
}

fn partly_read(fakes: &mut Fakes) {
    let mut found = measurement(1_000_000);
    found.unreadable = 2;
    fakes.disk.measurements.insert(cache("x"), Ok(found));
}

#[test]
fn holds_a_trash_folder_that_was_not_fully_read() {
    let (item, _) = one(trash_rule("a"), partly_read);

    assert_eq!(item.hold, Some(Hold::Unreadable(PortError::Denied)));
    assert_eq!(targets(&item), [cache("x")]);
    assert_eq!(item.targets[0].unreadable, 2);
    let usage = &item.targets[0].usage;
    assert_eq!(usage.reclaimable().at_least, Bytes(1_000_000));
}

#[test]
fn offers_a_partly_read_folder_of_a_command_rule() {
    let (item, _) = one(npm_rule(), partly_read);

    assert_eq!(item.hold, None);
    assert_eq!(item.targets[0].unreadable, 2);
}

#[test]
fn offers_a_partly_read_folder_that_may_hold_repositories() {
    let mut allowed = trash_rule("a");
    allowed.safety.allow_git = Some("It clones dependencies here".to_owned());

    let (item, _) = one(allowed, partly_read);

    assert_eq!(item.hold, None);
    assert_eq!(item.targets[0].unreadable, 2);
}

#[test]
fn reports_a_seen_repository_before_unread_entries() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        let mut found = measurement(1_000_000);
        found.unreadable = 2;
        found.contains_repository = true;
        fakes.disk.measurements.insert(cache("x"), Ok(found));
    });

    assert_eq!(item.hold, refused(Refusal::ContainsRepository));
}

#[test]
fn holds_a_path_the_guard_refuses_and_does_not_measure_it() {
    let (item, fakes) = one(trash_rule("a"), |fakes| {
        let mut link = facts(&cache("x"));
        link.crosses_symlink = true;
        fakes.disk.facts.insert(cache("x"), Ok(link));
    });

    assert_eq!(item.hold, refused(Refusal::Symlink));
    assert!(item.targets.is_empty());
    assert!(fakes.measured().is_empty());
}

// The meter may work on several at the same time, so it is told of all of them at once.
#[test]
fn begins_to_measure_every_folder_it_will_ask_about_and_no_other() {
    let rules = [
        trash_rule("a"),
        trash_rule("refused"),
        trash_rule("b"),
        uv_rule(),
        uv_unused_rule(),
    ];
    let mut fakes = Fakes::new();
    passes_its_precheck(&mut fakes);
    fakes.finds(&rules[0], &[cache("a1"), cache("a2")]);
    fakes.finds(&rules[1], &[PathBuf::from("/Users/u/SourceCode")]);
    fakes.finds(&rules[2], &[cache("b")]);
    fakes.finds(&rules[3], &[cache("uv")]);
    fakes.answers_running(&rules[4], Ok(false));

    let (survey, _) = run(&fakes, &rules);

    assert_eq!(survey.items.len(), 5);
    let measured = ["a1", "a2", "b", "uv"].map(cache);
    assert_eq!(fakes.begun(), std::slice::from_ref(&measured));
    assert_eq!(fakes.measured(), measured);
}

#[test]
fn holds_a_path_whose_facts_or_size_cannot_be_read() {
    let denied = Some(Hold::Unreadable(PortError::Denied));
    let (item, fakes) = one(trash_rule("a"), |fakes| {
        fakes.disk.facts.insert(cache("x"), Err(PortError::Denied));
    });
    assert_eq!(item.hold, denied);
    assert!(item.targets.is_empty());
    assert!(fakes.measured().is_empty());

    let (item, _) = one(trash_rule("a"), |fakes| {
        let failed = Err(PortError::Denied);
        fakes.disk.measurements.insert(cache("x"), failed);
    });
    assert_eq!(item.hold, denied);
    assert!(item.targets.is_empty());
}

#[test]
fn one_refused_rule_does_not_stop_the_others() {
    let rules = [trash_rule("a"), trash_rule("b")];
    let mut fakes = Fakes::new();
    let outside = PathBuf::from("/Users/u/SourceCode");
    fakes.finds(&rules[0], std::slice::from_ref(&outside));
    fakes.finds(&rules[1], &[cache("b")]);

    let (survey, seen) = run(&fakes, &rules);

    assert_eq!(seen, ["a", "b"]);
    assert_eq!(holds(&survey), [refused(Refusal::NotACacheFolder), None]);
}

#[test]
fn skips_a_path_that_vanished_among_several() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("gone"), cache("kept")]);
    let gone = Err(PortError::NotFound);
    fakes.disk.facts.insert(cache("gone"), gone);

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [None]);
    assert_eq!(targets(&survey.items[0]), [cache("kept")]);
    assert_eq!(fakes.measured(), [cache("kept")]);
}

#[test]
fn leaves_out_a_rule_whose_paths_all_vanished() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("gone")]);
    let gone = Err(PortError::NotFound);
    fakes.disk.facts.insert(cache("gone"), gone);

    let (survey, seen) = run(&fakes, &[rule]);

    assert!(survey.items.is_empty());
    assert!(seen.is_empty());
}

/// The folder was there for `facts`, and was gone when it was to be measured.
fn vanishes_before_measuring(fakes: &mut Fakes, name: &str) {
    let gone = Err(PortError::NotFound);
    fakes.disk.measurements.insert(cache(name), gone);
}

#[test]
fn skips_a_path_that_vanished_before_it_was_measured() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("gone"), cache("kept")]);
    vanishes_before_measuring(&mut fakes, "gone");

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [None]);
    assert_eq!(targets(&survey.items[0]), [cache("kept")]);
}

#[test]
fn leaves_out_a_rule_whose_paths_all_vanished_before_measuring() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("gone")]);
    vanishes_before_measuring(&mut fakes, "gone");

    let (survey, seen) = run(&fakes, &[rule]);

    assert!(survey.items.is_empty());
    assert!(seen.is_empty());
}

#[test]
fn keeps_the_size_of_the_approved_path_beside_a_refused_one() {
    let rule = trash_rule("a");
    let outside = PathBuf::from("/Users/u/SourceCode");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[outside, cache("a")]);

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [refused(Refusal::NotACacheFolder)]);
    assert_eq!(targets(&survey.items[0]), [cache("a")]);
}

/// Both rules are held, and neither folder is measured or listed.
fn assert_both_held(rules: &[Rule; 2], paths: [PathBuf; 2]) {
    let mut fakes = Fakes::new();
    fakes.system.precheck = Some(Ok(true));
    for (index, (rule, path)) in rules.iter().zip(&paths).enumerate() {
        if rules[..index]
            .iter()
            .any(|one| one.location == rule.location)
        {
            // One question has one answer.
            assert_eq!(path, &paths[0]);
            fakes.answers_running(rule, Ok(false));
        } else {
            fakes.finds(rule, std::slice::from_ref(path));
        }
    }

    let (survey, seen) = run(&fakes, rules);

    let [first, second] = [&rules[0].id.0, &rules[1].id.0];
    assert_eq!(seen, [first.as_str(), second.as_str()]);
    assert_eq!(holds(&survey), [overlaps(second), overlaps(first)]);
    assert!(survey.items.iter().all(|item| item.targets.is_empty()));
    assert!(fakes.measured().is_empty(), "{paths:?}");
}

#[test]
fn holds_a_folder_already_listed_by_another_rule() {
    for second in [cache("a/b"), cache("a/b/deeper"), cache("a")] {
        let rules = [trash_rule("first"), trash_rule("second")];
        assert_both_held(&rules, [cache("a/b"), second]);
    }
}

#[test]
fn holds_an_outer_folder_with_an_unsafe_rule_inside() {
    for outer in [trash_rule("a-outer"), npm_rule()] {
        let inner = unverified(trash_rule("b-inner"));
        let paths = [cache("Vendor"), cache("Vendor/App")];
        for reversed in [false, true] {
            let mut rules = [outer.clone(), inner.clone()];
            let mut paths = paths.clone();
            if reversed {
                rules.reverse();
                paths.reverse();
            }
            assert_both_held(&rules, paths);
        }
    }
}

#[test]
fn an_owner_tool_and_a_trash_rule_in_the_same_folder_are_both_held() {
    let rules = [trash_rule("a"), npm_rule()];
    assert_both_held(&rules, [cache("moved"), cache("moved")]);
}

// A tool may report a folder that the guard refuses, such as a whole cache root.
#[test]
fn holds_a_folder_inside_one_the_guard_refused() {
    let rules = [trash_rule("a"), npm_rule()];
    let root = policy().cache_roots.remove(0);
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a")]);
    fakes.finds(&rules[1], std::slice::from_ref(&root));

    let (survey, _) = run(&fakes, &rules);

    let refusal = refused(Refusal::NotACacheFolder);
    assert_eq!(holds(&survey), [overlaps("npm-cache"), refusal]);
    assert!(survey.items[0].targets.is_empty());
    assert!(fakes.measured().is_empty());
}

/// The two rules of uv, which find these folders with the one question they both ask.
fn both_uv(paths: &[PathBuf]) -> ([Rule; 2], Fakes) {
    let rules = [uv_rule(), uv_unused_rule()];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], paths);
    fakes.answers_running(&rules[1], Ok(false));
    fakes.system.precheck = Some(Ok(true));
    (rules, fakes)
}

fn renamed(mut rule: Rule, id: &str) -> Rule {
    rule.id = RuleId(id.to_owned());
    rule
}

/// `rule`, asking another question, so that it can be told of another folder.
fn asking_elsewhere(mut rule: Rule) -> Rule {
    let Location::Ask { command, .. } = &mut rule.location else {
        panic!("{} asks no tool", rule.id.0);
    };
    command.args.push("elsewhere".to_owned());
    rule
}

#[test]
fn a_partial_cleaning_shares_the_folder_of_a_full_one() {
    for reversed in [false, true] {
        let (mut rules, fakes) = both_uv(&[cache("uv")]);
        if reversed {
            rules.reverse();
        }

        let (survey, _) = run(&fakes, &rules);

        assert_eq!(holds(&survey), [None, None]);
        for item in &survey.items {
            assert_eq!(targets(item), [cache("uv")]);
        }
        // Only the full cleaning is measured, so no file is counted twice.
        assert_eq!(fakes.measured(), [cache("uv")]);
    }
}

#[test]
fn holding_one_of_two_rules_that_share_a_folder_leaves_the_other() {
    for held in [0, 1] {
        let (rules, mut fakes) = both_uv(&[cache("uv")]);
        fakes.answers_running(&rules[held], Ok(true));
        let mut expected = [None, None];
        expected[held] = Some(Hold::AppRunning);
        assert_eq!(holds(&run(&fakes, &rules).0), expected);

        let (mut rules, fakes) = both_uv(&[cache("uv")]);
        rules[held] = unverified(rules[held].clone());
        let mut expected = [None, None];
        expected[held] = Some(Hold::NotVerified);
        assert_eq!(holds(&run(&fakes, &rules).0), expected);
    }
}

#[test]
fn rules_of_different_programs_do_not_share_a_folder() {
    let pairs = [
        [uv_rule(), pnpm_rule()],
        [npm_rule(), uv_unused_rule()],
        [trash_rule("a"), uv_unused_rule()],
        [trash_rule("a"), pnpm_rule()],
    ];
    for mut rules in pairs {
        assert_both_held(&rules, [cache("x"), cache("x")]);
        rules.reverse();
        assert_both_held(&rules, [cache("x"), cache("x")]);
    }
}

#[test]
fn two_full_or_two_partial_cleanings_do_not_share_a_folder() {
    for rule in [uv_rule(), uv_unused_rule()] {
        let rules = [rule.clone(), renamed(rule, "second")];
        assert_both_held(&rules, [cache("x"), cache("x")]);
    }
}

#[test]
fn a_part_of_a_folder_is_not_shared() {
    let inside_and_around = [
        [cache("uv"), cache("uv/inside")],
        [cache("uv/inside"), cache("uv")],
    ];
    for paths in inside_and_around {
        let rules = [uv_rule(), asking_elsewhere(uv_unused_rule())];
        assert_both_held(&rules, paths);
    }
}

#[test]
fn a_third_rule_holds_both_rules_that_share_a_folder() {
    for third in ["uv", "uv/inside"] {
        let (rules, mut fakes) = both_uv(&[cache("uv")]);
        let trash = trash_rule("t");
        fakes.finds(&trash, &[cache(third)]);
        let [full, partial] = rules;

        let (survey, _) = run(&fakes, &[full, partial, trash]);

        let expected = [overlaps("t"), overlaps("t"), overlaps("uv-cache")];
        assert_eq!(holds(&survey), expected, "{third}");
        assert!(fakes.measured().is_empty());
    }
}

#[test]
fn a_shared_folder_listed_twice_by_one_rule_is_still_held() {
    let (rules, fakes) = both_uv(&[cache("uv"), cache("uv")]);

    let (survey, _) = run(&fakes, &rules);

    let expected = [overlaps("uv-cache"), overlaps("uv-cache-unused")];
    assert_eq!(holds(&survey), expected);
    assert!(fakes.measured().is_empty());
}

#[test]
fn a_folder_inside_a_shared_one_is_held_on_both_sides() {
    let rules = [uv_rule(), asking_elsewhere(uv_unused_rule())];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("uv"), cache("uv/inside")]);
    fakes.finds(&rules[1], &[cache("uv")]);
    fakes.system.precheck = Some(Ok(true));

    let (survey, _) = run(&fakes, &rules);

    let expected = [overlaps("uv-cache"), overlaps("uv-cache")];
    assert_eq!(holds(&survey), expected);
    assert!(fakes.measured().is_empty());
}

/// What the plan for these chosen rules runs, and the plan itself.
fn planned(survey: &Survey, chosen: &[Rule]) -> (Vec<String>, Plan) {
    let chosen: Vec<RuleId> = chosen.iter().map(|rule| rule.id.clone()).collect();
    let plan = build(survey, &chosen, Removal::Trash);
    let command = |step: &Step| match &step.operation {
        Operation::Command(command) => command.args.join(" "),
        other => panic!("{other:?}"),
    };
    (plan.steps().iter().map(command).collect(), plan)
}

#[test]
fn a_plan_with_both_rules_of_a_folder_has_only_the_full_step() {
    for reversed in [false, true] {
        let (mut rules, fakes) = both_uv(&[cache("uv")]);
        if reversed {
            rules.reverse();
        }
        let (survey, _) = run(&fakes, &rules);

        let (commands, plan) = planned(&survey, &rules);

        assert_eq!(commands, ["cache clean"]);
        assert_eq!(plan.expected.likely, Bytes(1_000_000));
        let left_out = Covered {
            rule: RuleId("uv-cache-unused".to_owned()),
            by: RuleId("uv-cache".to_owned()),
        };
        assert_eq!(plan.covered(), [left_out]);
    }
}

#[test]
fn a_partial_cleaning_chosen_alone_keeps_its_step() {
    let (rules, fakes) = both_uv(&[cache("uv")]);
    let (survey, _) = run(&fakes, &rules);

    let (commands, plan) = planned(&survey, &rules[1..]);

    assert_eq!(commands, ["cache prune"]);
    assert_eq!(plan.steps()[0].expected, None);
    assert!(plan.covered().is_empty());
}

#[test]
fn a_held_full_cleaning_covers_nothing() {
    let (rules, mut fakes) = both_uv(&[cache("uv")]);
    fakes.answers_running(&rules[0], Ok(true));
    let (survey, _) = run(&fakes, &rules);

    let (commands, plan) = planned(&survey, &rules);

    assert_eq!(commands, ["cache prune"]);
    assert!(plan.covered().is_empty());
}

#[test]
fn does_not_take_a_longer_name_for_a_folder_inside() {
    let rules = [trash_rule("first"), trash_rule("second")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a/b")]);
    fakes.finds(&rules[1], &[cache("a/bc")]);

    let (survey, _) = run(&fakes, &rules);

    assert_eq!(holds(&survey), [None, None]);
}

#[test]
fn holds_overlapping_paths_of_the_same_rule() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("a/b"), cache("a"), cache("c")]);

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [overlaps("a")]);
    assert_eq!(targets(&survey.items[0]), [cache("c")]);
    assert_eq!(fakes.measured(), [cache("c")]);
}

#[test]
fn names_the_first_other_rule_before_its_own() {
    let rules = [trash_rule("a"), trash_rule("b"), trash_rule("c")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("x/y"), cache("x")]);
    fakes.finds(&rules[1], &[cache("x")]);
    fakes.finds(&rules[2], &[cache("x")]);

    let (survey, _) = run(&fakes, &rules);

    let expected = [overlaps("b"), overlaps("a"), overlaps("a")];
    assert_eq!(holds(&survey), expected);
}

#[test]
fn items_come_in_the_order_given() {
    let rules = [trash_rule("b"), pnpm_rule(), trash_rule("a"), npm_rule()];
    let mut fakes = Fakes::new();
    passes_its_precheck(&mut fakes);
    for rule in &rules {
        fakes.finds(rule, &[cache(&rule.id.0)]);
    }

    let (_, seen) = run(&fakes, &rules);

    assert_eq!(seen, ["b", "pnpm-store", "a", "npm-cache"]);
}

/// The hold of every item, by rule id.
fn holds_by_id(survey: &Survey) -> BTreeMap<String, Option<Hold>> {
    let entry = |item: &Item| (item.rule.id.0.clone(), item.hold.clone());
    survey.items.iter().map(entry).collect()
}

#[test]
fn the_order_of_the_rules_does_not_change_any_hold() {
    let mut rules = [
        trash_rule("outer"),
        unverified(trash_rule("inner")),
        npm_rule(),
        trash_rule("shared"),
        trash_rule("free"),
    ];
    let mut fakes = Fakes::new();
    let paths = ["v", "v/app", "n", "n", "free"];
    for (rule, path) in rules.iter().zip(paths) {
        fakes.finds(rule, &[cache(path)]);
    }
    let forward = holds_by_id(&run(&fakes, &rules).0);

    rules.reverse();

    assert_eq!(holds_by_id(&run(&fakes, &rules).0), forward);
    assert_eq!(forward["free"], None);
    assert_eq!(forward["outer"], overlaps("inner"));
}

#[test]
fn an_overlap_with_a_held_item_is_still_held() {
    let rules = [trash_rule("first"), trash_rule("second")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a")]);
    fakes.finds(&rules[1], &[cache("a")]);
    fakes.answers_running(&rules[0], Ok(true));

    let (survey, _) = run(&fakes, &rules);

    assert_eq!(holds(&survey), [overlaps("second"), overlaps("first")]);
}

#[test]
fn does_not_measure_a_partial_command() {
    let (item, fakes) = one(pnpm_rule(), passes_its_precheck);

    assert_eq!(item.hold, None);
    assert_eq!(targets(&item), [cache("x")]);
    assert_eq!(item.targets[0].usage.allocated(), Bytes(0));
    assert!(fakes.measured().is_empty());
}

/// A uv rule with one fault of every kind, after mending those before `mended`.
fn faulty(mended: usize) -> Option<Hold> {
    let owner = npm_rule();
    let rule = if mended > 4 {
        uv_rule()
    } else {
        unverified(uv_rule())
    };
    // In the reverse order of precedence, so that the order of paths decides nothing.
    let mut paths = vec![cache("taken"), cache("denied"), cache("link")];
    paths.truncate(3 - mended.min(2));
    if mended > 2 {
        paths = vec![cache("free")];
    }
    let mut fakes = Fakes::new();
    fakes.finds(&owner, &[cache("taken")]);
    fakes.finds(&rule, &paths);
    let mut link = facts(&cache("link"));
    link.crosses_symlink = true;
    fakes.disk.facts.insert(cache("link"), Ok(link));
    let denied = Err(PortError::Denied);
    fakes.disk.facts.insert(cache("denied"), denied);
    fakes.system.precheck = Some(Ok(mended > 3));
    fakes.answers_running(&uv_rule(), Ok(true));
    let (mut survey, _) = run(&fakes, &[owner, rule]);
    survey.items.remove(1).hold
}

#[test]
fn reports_the_first_reason_in_order() {
    let expected = [
        refused(Refusal::Symlink),
        Some(Hold::Unreadable(PortError::Denied)),
        overlaps("npm-cache"),
        Some(Hold::PrecheckFailed(Precheck::UvLinkModeNotSymlink)),
        Some(Hold::NotVerified),
        Some(Hold::AppRunning),
    ];
    for (level, hold) in expected.into_iter().enumerate() {
        assert_eq!(faulty(level), hold, "level {level}");
    }
}

#[test]
fn assumes_snapshots_when_it_cannot_ask() {
    let answers = [
        (Ok(false), false),
        (Ok(true), true),
        (Err(PortError::Denied), true),
    ];
    for (answer, expected) in answers {
        let mut fakes = Fakes::new();
        fakes.system.snapshots = Some(answer);

        assert_eq!(has_snapshots(&fakes.read()), expected);
    }
}

#[test]
fn the_survey_does_not_ask_about_snapshots() {
    let mut fakes = Fakes::new();
    fakes.system.snapshots = None;

    run(&fakes, &[]);
}

fn with_children(fakes: &mut Fakes, sizes: &[(&str, u64)]) {
    let children = sizes.iter().map(|(name, _)| cache(name)).collect();
    let root = policy().cache_roots.remove(0);
    fakes.disk.children.insert(root, Ok(children));
    for &(name, size) in sizes {
        fakes.disk.sizes.insert(cache(name), Ok(whole(size)));
    }
}

fn whole(size: u64) -> DisplaySize {
    DisplaySize {
        size: Bytes(size),
        unreadable: 0,
    }
}

fn unknown(name: &str, size: u64) -> Unrecognized {
    Unrecognized {
        path: cache(name),
        size: Bytes(size),
        unreadable: 0,
    }
}

#[test]
fn carries_what_could_not_be_read_of_an_unknown_folder() {
    let mut fakes = Fakes::new();
    with_children(&mut fakes, &[("big", 317_000_000)]);
    let partly = DisplaySize {
        unreadable: 3,
        ..whole(317_000_000)
    };
    fakes.disk.sizes.insert(cache("big"), Ok(partly));

    let (survey, _) = run(&fakes, &[]);

    assert_eq!(survey.unrecognized[0].unreadable, 3);
}

/// The item of `rule` after its folder was measured as holding these `(allocated, private)`.
fn holding(rule: Rule, files: &[(u64, Option<u64>)]) -> Item {
    let mut usage = Usage::default();
    for (inode, &(allocated, private)) in files.iter().enumerate() {
        usage.add(&FileRecord {
            inode: inode as u64,
            links: 1,
            allocated: Bytes(allocated),
            private: private.map(Bytes),
            clone: None,
        });
    }
    let measured = Measurement {
        usage,
        ..Measurement::default()
    };
    let (item, _) = one(rule, |fakes| {
        fakes.disk.measurements.insert(cache("x"), Ok(measured));
    });
    item
}

#[test]
fn preselects_a_safe_item_that_can_free_something() {
    let holding = |files| holding(trash_rule("a"), files).is_preselected();

    assert!(holding(&[(5, Some(5))]));
    // Nobody knows how much of it is shared.
    assert!(holding(&[(5, None)]));
    assert!(!holding(&[]));
    // Everything is shared with files outside.
    assert!(!holding(&[(5, Some(0))]));
}

#[test]
fn preselects_an_item_whose_clones_share_data_only_among_themselves() {
    let mut usage = Usage::default();
    for inode in [1, 2] {
        usage.add(&FileRecord {
            inode,
            links: 1,
            allocated: Bytes(5),
            private: Some(Bytes(0)),
            clone: Some(CloneInfo { id: 1, copies: 2 }),
        });
    }
    let measured = Measurement {
        usage,
        ..Measurement::default()
    };

    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.disk.measurements.insert(cache("x"), Ok(measured));
    });

    assert!(item.is_preselected());
}

#[test]
fn preselects_neither_a_held_item_nor_a_rebuild_one() {
    let held = holding(unverified(trash_rule("a")), &[(5, Some(5))]);
    let mut rebuild = trash_rule("a");
    rebuild.tier = Tier::Rebuild;
    let rebuild = holding(rebuild, &[(5, Some(5))]);

    assert!(!held.is_preselected());
    assert!(!rebuild.is_preselected());
}

#[test]
fn preselects_a_partial_command_though_it_is_not_measured() {
    let (item, _) = one(pnpm_rule(), passes_its_precheck);

    assert!(item.is_preselected(), "{item:?}");
}

#[test]
fn lists_large_unknown_folders_only() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("parent/target")]);
    with_children(
        &mut fakes,
        &[
            ("big", 317_000_000),
            ("small", 40_000_000),
            ("parent", 900_000_000),
        ],
    );

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(survey.unrecognized, [unknown("big", 317_000_000)]);
}

#[test]
fn lists_unknown_folders_from_the_threshold_up_largest_first() {
    let mut fakes = Fakes::new();
    with_children(
        &mut fakes,
        &[
            ("edge", 100_000_000),
            ("under", 99_999_999),
            ("big", 500_000_000),
        ],
    );

    let (survey, _) = run(&fakes, &[]);

    let expected = [unknown("big", 500_000_000), unknown("edge", 100_000_000)];
    assert_eq!(survey.unrecognized, expected);
}

#[test]
fn does_not_list_located_folders_even_when_refused_or_overlapping() {
    let rules = [trash_rule("a"), trash_rule("b")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("taken"), cache("link"), cache("whole")]);
    fakes.finds(&rules[1], &[cache("taken/inside")]);
    let mut link = facts(&cache("link"));
    link.crosses_symlink = true;
    fakes.disk.facts.insert(cache("link"), Ok(link));
    let root = policy().cache_roots.remove(0);
    let children = [cache("taken"), cache("link"), cache("whole")];
    // No sizes are prepared, so sizing any of these would panic.
    fakes.disk.children.insert(root, Ok(children.to_vec()));

    let (survey, _) = run(&fakes, &rules);

    assert!(survey.unrecognized.is_empty());
}

// The disk may spell a path differently from the locator.
#[test]
fn does_not_list_a_folder_under_either_of_its_spellings() {
    let rule = trash_rule("a");
    let mut fakes = Fakes::new();
    fakes.finds(&rule, &[cache("located")]);
    let respelled = facts(&cache("on-disk"));
    fakes.disk.facts.insert(cache("located"), Ok(respelled));
    let measured = Ok(measurement(1_000_000));
    fakes.disk.measurements.insert(cache("on-disk"), measured);
    let root = policy().cache_roots.remove(0);
    let children = vec![cache("located"), cache("on-disk")];
    fakes.disk.children.insert(root, Ok(children));

    let (survey, _) = run(&fakes, &[rule]);

    assert!(survey.unrecognized.is_empty());
}

#[test]
fn skips_what_cannot_be_listed_or_sized_among_unknown_folders() {
    let mut fakes = Fakes::new();
    with_children(&mut fakes, &[("big", 317_000_000), ("locked", 0)]);
    let denied = Err(PortError::Denied);
    fakes.disk.sizes.insert(cache("locked"), denied);
    let (survey, _) = run(&fakes, &[]);
    assert_eq!(survey.unrecognized, [unknown("big", 317_000_000)]);

    let root = policy().cache_roots.remove(0);
    let denied = Err(PortError::Denied);
    fakes.disk.children.insert(root, denied);
    assert!(run(&fakes, &[]).0.unrecognized.is_empty());
}
