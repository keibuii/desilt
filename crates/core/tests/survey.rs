//! The survey against fake ports.

mod support;

use std::path::PathBuf;

use desilt_core::guard::Refusal;
use desilt_core::ports::PortError;
use desilt_core::rule::{Precheck, Rule, RuleId};
use desilt_core::survey::{Hold, Item, Survey, Unrecognized, survey};
use desilt_core::usage::Bytes;
use support::{
    Call, Fakes, cache, facts, measurement, npm_rule, pnpm_rule, policy, trash_rule, unverified,
    uv_rule,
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
    assert!(!survey.has_snapshots);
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
        fakes.system.running = vec!["a-app".to_owned()];
    });

    assert_eq!(item.hold, Some(Hold::AppRunning));
    assert_eq!(targets(&item), [cache("x")]);
}

#[test]
fn holds_when_it_cannot_tell_whether_the_app_is_running() {
    let (item, _) = one(trash_rule("a"), |fakes| {
        fakes.system.running_error = Some(PortError::Denied);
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
fn holds_a_cache_that_cannot_be_located() {
    let rule = npm_rule();
    let mut fakes = Fakes::new();
    let error = PortError::TimedOut("npm".to_owned());
    fakes.locates(&rule, Err(error.clone()));

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [Some(Hold::Unreadable(error))]);
    assert!(survey.items[0].targets.is_empty());
}

#[test]
fn holds_a_failed_precheck() {
    for answer in [Ok(false), Err(PortError::Denied)] {
        let (item, fakes) = one(uv_rule(), |fakes| fakes.system.precheck = Some(answer));

        assert_eq!(item.hold, Some(Hold::PrecheckFailed));
        let asked = Call::Passes(Precheck::UvLinkModeNotSymlink);
        assert!(fakes.calls().contains(&asked));
    }
}

#[test]
fn offers_a_rule_whose_precheck_passes() {
    let (item, _) = one(uv_rule(), |fakes| fakes.system.precheck = Some(Ok(true)));

    assert_eq!(item.hold, None);
}

fn with_repository(fakes: &mut Fakes) {
    let mut found = measurement(1_000_000);
    found.contains_git = true;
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
        found.contains_git = true;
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

#[test]
fn holds_a_folder_already_listed_by_another_rule() {
    for second in [cache("a/b"), cache("a/b/deeper"), cache("a")] {
        let rules = [trash_rule("first"), trash_rule("second")];
        let mut fakes = Fakes::new();
        fakes.finds(&rules[0], &[cache("a/b")]);
        fakes.finds(&rules[1], std::slice::from_ref(&second));

        let (survey, _) = run(&fakes, &rules);

        assert_eq!(holds(&survey), [None, overlaps("first")], "{second:?}");
        assert_eq!(targets(&survey.items[0]), [cache("a/b")]);
        assert!(survey.items[1].targets.is_empty());
        assert_eq!(fakes.measured(), [cache("a/b")]);
    }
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
    assert_eq!(holds(&survey), [refusal, overlaps("npm-cache")]);
    assert!(survey.items[1].targets.is_empty());
    assert!(fakes.measured().is_empty());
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
    fakes.finds(&rule, &[cache("a/b"), cache("a")]);

    let (survey, _) = run(&fakes, &[rule]);

    assert_eq!(holds(&survey), [overlaps("a")]);
    assert_eq!(targets(&survey.items[0]), [cache("a/b")]);
    assert_eq!(fakes.measured(), [cache("a/b")]);
}

#[test]
fn the_owner_tool_claims_its_folder_before_a_trash_rule() {
    let rules = [trash_rule("a"), npm_rule()];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("moved")]);
    fakes.finds(&rules[1], &[cache("moved")]);

    let (survey, seen) = run(&fakes, &rules);

    assert_eq!(seen, ["npm-cache", "a"]);
    assert_eq!(holds(&survey), [None, overlaps("npm-cache")]);
}

#[test]
fn surveys_each_group_in_the_order_given() {
    let rules = [trash_rule("b"), pnpm_rule(), trash_rule("a"), npm_rule()];
    let mut fakes = Fakes::new();
    for rule in &rules {
        fakes.finds(rule, &[cache(&rule.id.0)]);
    }

    let (_, seen) = run(&fakes, &rules);

    assert_eq!(seen, ["pnpm-store", "npm-cache", "b", "a"]);
}

#[test]
fn an_overlap_with_a_held_item_is_still_held() {
    let rules = [trash_rule("first"), trash_rule("second")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a")]);
    fakes.finds(&rules[1], &[cache("a")]);
    fakes.system.running = vec!["first-app".to_owned()];

    let (survey, _) = run(&fakes, &rules);

    let running = Some(Hold::AppRunning);
    assert_eq!(holds(&survey), [running, overlaps("first")]);
}

// An approved folder stays claimed even when it could not be measured.
#[test]
fn an_overlap_with_an_unmeasured_folder_is_still_held() {
    let rules = [trash_rule("first"), trash_rule("second")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a")]);
    fakes.finds(&rules[1], &[cache("a")]);
    let failed = Err(PortError::Denied);
    fakes.disk.measurements.insert(cache("a"), failed);

    let (survey, _) = run(&fakes, &rules);

    assert_eq!(holds(&survey)[1], overlaps("first"));
}

#[test]
fn does_not_measure_a_partial_command() {
    let (item, fakes) = one(pnpm_rule(), |_| {});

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
    fakes.system.running = vec!["uv-cache-app".to_owned()];
    let (mut survey, _) = run(&fakes, &[owner, rule]);
    survey.items.remove(1).hold
}

#[test]
fn reports_the_first_reason_in_order() {
    let expected = [
        refused(Refusal::Symlink),
        Some(Hold::Unreadable(PortError::Denied)),
        overlaps("npm-cache"),
        Some(Hold::PrecheckFailed),
        Some(Hold::NotVerified),
        Some(Hold::AppRunning),
    ];
    for (level, hold) in expected.into_iter().enumerate() {
        assert_eq!(faulty(level), hold, "level {level}");
    }
}

#[test]
fn assumes_snapshots_when_it_cannot_ask() {
    for (answer, expected) in [(Ok(true), true), (Err(PortError::Denied), true)] {
        let mut fakes = Fakes::new();
        fakes.system.snapshots = answer;

        assert_eq!(run(&fakes, &[]).0.has_snapshots, expected);
    }
}

fn with_children(fakes: &mut Fakes, sizes: &[(&str, u64)]) {
    let children = sizes.iter().map(|(name, _)| cache(name)).collect();
    let root = policy().cache_roots.remove(0);
    fakes.disk.children.insert(root, Ok(children));
    for &(name, size) in sizes {
        fakes.disk.sizes.insert(cache(name), Ok(Bytes(size)));
    }
}

fn unknown(name: &str, size: u64) -> Unrecognized {
    Unrecognized {
        path: cache(name),
        size: Bytes(size),
    }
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
