//! Planning and cleaning against fake ports. Nothing here can remove anything.

#[expect(dead_code, reason = "some fakes only serve the survey")]
mod support;

use std::path::PathBuf;

use desilt_core::clean::{Status, execute};
use desilt_core::guard::Refusal;
use desilt_core::plan::{Operation, Plan, Removal, build, preselected};
use desilt_core::ports::{Measurement, PortError};
use desilt_core::rule::{Action, OwnerCommand, Precheck, Rule, RuleId, Tier, Verified};
use desilt_core::survey::{Hold, Survey, survey};
use desilt_core::usage::{Bytes, CloneInfo, FileRecord, Reclaimable, Usage};
use support::{
    Call, Fakes, cache, facts, measurement, npm_rule, pnpm_rule, policy, trash_rule, unverified,
    uv_rule, uv_unused_rule,
};

/// What a test about cleaning has to hold for, whichever way the user chose.
const BOTH: [Removal; 2] = [Removal::Trash, Removal::Permanent];

fn command_of(rule: &Rule) -> OwnerCommand {
    let Action::Command { command, .. } = &rule.action else {
        panic!("{} does not clean with a command", rule.id.0);
    };
    command.clone()
}

/// The call that removes this folder of a trash rule.
fn taken(removal: Removal, path: PathBuf) -> Call {
    match removal {
        Removal::Trash => Call::Trash(path),
        Removal::Permanent => Call::Delete(path),
    }
}

fn scanned(fakes: &Fakes, rules: &[Rule]) -> Survey {
    survey(rules, &policy(), &fakes.read(), &mut |_| {})
}

fn ids(rules: &[Rule]) -> Vec<RuleId> {
    rules.iter().map(|rule| rule.id.clone()).collect()
}

/// Fakes in which each rule finds the folder of its id, and the uv precheck passes.
fn found(rules: &[Rule]) -> Fakes {
    let mut fakes = Fakes::new();
    for rule in rules {
        fakes.finds(rule, &[cache(&rule.id.0)]);
    }
    fakes.system.precheck = Some(Ok(true));
    fakes
}

/// The plan for all the rules. The calls of the survey are forgotten.
fn planned(fakes: &Fakes, rules: &[Rule], removal: Removal) -> Plan {
    let plan = build(&scanned(fakes, rules), &ids(rules), removal);
    assert!(!plan.steps().is_empty(), "nothing was planned");
    fakes.forget_calls();
    plan
}

fn run(fakes: &Fakes, plan: Plan) -> Vec<Status> {
    let outcomes = execute(plan, &policy(), &fakes.read(), &fakes.write());
    outcomes.into_iter().map(|outcome| outcome.status).collect()
}

/// The calls that removed something, or would have.
fn removals(fakes: &Fakes) -> Vec<Call> {
    let removes = |call: &Call| matches!(call, Call::Trash(_) | Call::Delete(_) | Call::Run(..));
    fakes.calls().into_iter().filter(removes).collect()
}

fn logged(fakes: &Fakes) -> Vec<Call> {
    let logs = |call: &Call| matches!(call, Call::Started(_) | Call::Finished(..));
    fakes.calls().into_iter().filter(logs).collect()
}

fn skipped(hold: Hold) -> Status {
    Status::Skipped(hold)
}

fn refused(refusal: Refusal) -> Status {
    skipped(Hold::Refused(refusal))
}

/// Cleans one rule after `change` has altered the Mac since the scan.
fn after_scan(rule: &Rule, removal: Removal, change: impl FnOnce(&mut Fakes)) -> (Status, Fakes) {
    let rules = [rule.clone()];
    let mut fakes = found(&rules);
    let plan = planned(&fakes, &rules, removal);
    change(&mut fakes);
    let mut statuses = run(&fakes, plan);
    assert_eq!(statuses.len(), 1);
    (statuses.remove(0), fakes)
}

/// The step was skipped before it was logged, and nothing was removed.
fn assert_skipped_early(rule: Rule, change: impl Fn(&mut Fakes), expected: Status) {
    for removal in BOTH {
        let (status, fakes) = after_scan(&rule, removal, &change);
        assert_eq!(status, expected);
        assert!(removals(&fakes).is_empty());
        assert!(logged(&fakes).is_empty());
    }
}

/// The step was logged, refused right before removal, and logged as ended.
fn assert_refused_late(rule: Rule, change: impl Fn(&mut Fakes), expected: Status) {
    let path = cache(&rule.id.0);
    for removal in BOTH {
        let (status, fakes) = after_scan(&rule, removal, &change);
        assert_eq!(status, expected);
        assert!(removals(&fakes).is_empty());
        let ended = Call::Finished(path.clone(), expected.clone());
        assert_eq!(logged(&fakes), [Call::Started(path.clone()), ended]);
    }
}

fn planned_paths(plan: &Plan) -> Vec<PathBuf> {
    let path = |step: &desilt_core::plan::Step| step.target.as_path().to_owned();
    plan.steps().iter().map(path).collect()
}

fn frees(bytes: u64) -> Reclaimable {
    Reclaimable {
        at_least: Bytes(bytes),
        likely: Bytes(bytes),
        unmeasured: Bytes(0),
    }
}

#[test]
fn building_a_plan_removes_nothing() {
    let rules = [trash_rule("a"), npm_rule()];
    let fakes = found(&rules);
    let survey = scanned(&fakes, &rules);
    fakes.forget_calls();

    let plan = build(&survey, &ids(&rules), Removal::Permanent);

    assert_eq!(plan.steps().len(), 2);
    assert!(fakes.calls().is_empty());
}

#[test]
fn plans_each_folder_of_the_chosen_items_once_in_survey_order() {
    let rules = [trash_rule("a"), trash_rule("b"), trash_rule("c")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("a1"), cache("a2")]);
    fakes.finds(&rules[1], &[cache("b")]);
    fakes.finds(&rules[2], &[cache("c")]);
    let unknown = RuleId("gone".to_owned());
    let [a, c] = [rules[0].id.clone(), rules[2].id.clone()];
    let chosen = [c.clone(), unknown, a, c];

    let plan = build(&scanned(&fakes, &rules), &chosen, Removal::Trash);

    assert_eq!(planned_paths(&plan), [cache("a1"), cache("a2"), cache("c")]);
    assert_eq!(plan.steps()[0].expected, Some(frees(1_000_000)));
}

#[test]
fn plans_nothing_that_was_not_chosen() {
    let rules = [trash_rule("a"), npm_rule()];
    let fakes = found(&rules);

    let plan = build(&scanned(&fakes, &rules), &[], Removal::Permanent);

    assert!(plan.steps().is_empty());
    assert_eq!(plan.expected, frees(0));
}

#[test]
fn plans_a_chosen_item_that_has_nothing_to_gain() {
    let rules = [trash_rule("a")];
    let mut fakes = found(&rules);
    let empty = Ok(Measurement::default());
    fakes.disk.measurements.insert(cache("a"), empty);
    let survey = scanned(&fakes, &rules);
    assert!(preselected(&survey).is_empty());

    let plan = build(&survey, &ids(&rules), Removal::Trash);

    assert_eq!(planned_paths(&plan), [cache("a")]);
}

#[test]
fn preselects_the_ids_of_the_preselected_items() {
    let mut rebuild = trash_rule("b");
    rebuild.tier = Tier::Rebuild;
    let rules = [
        trash_rule("a"),
        rebuild,
        unverified(trash_rule("c")),
        npm_rule(),
    ];
    let fakes = found(&rules);

    let chosen = preselected(&scanned(&fakes, &rules));

    assert_eq!(chosen, [rules[0].id.clone(), rules[3].id.clone()]);
}

#[test]
fn a_held_item_never_enters_a_plan() {
    let rules = [trash_rule("a"), trash_rule("b")];
    let mut fakes = found(&rules);
    let repository = Measurement {
        contains_repository: true,
        ..measurement(5)
    };
    fakes.disk.measurements.insert(cache("a"), Ok(repository));
    let survey = scanned(&fakes, &rules);
    assert_eq!(survey.items[0].targets.len(), 1);

    let plan = build(&survey, &ids(&rules), Removal::Trash);

    assert_eq!(planned_paths(&plan), [cache("b")]);
    assert_eq!(plan.expected, frees(1_000_000));
}

#[test]
fn an_item_held_for_one_of_its_folders_keeps_the_others_out_of_a_plan() {
    let rules = [trash_rule("a"), trash_rule("b"), trash_rule("c")];
    let mut fakes = Fakes::new();
    fakes.finds(&rules[0], &[cache("own"), cache("shared")]);
    fakes.finds(&rules[1], &[cache("shared")]);
    fakes.finds(&rules[2], &[cache("c")]);
    fakes.answers_running(&rules[2], Ok(true));
    let survey = scanned(&fakes, &rules);
    let overlaps = Hold::Overlaps(rules[1].id.clone());
    assert_eq!(survey.items[0].hold, Some(overlaps));
    assert_eq!(survey.items[0].targets.len(), 1);
    assert_eq!(survey.items[2].targets.len(), 1);

    let plan = build(&survey, &ids(&rules), Removal::Permanent);

    assert!(plan.steps().is_empty());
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
fn the_total_counts_a_clone_group_shared_by_two_items() {
    let rules = [trash_rule("a"), trash_rule("b")];
    let mut fakes = found(&rules);
    for (name, inode) in [("a", 1), ("b", 2)] {
        let half = Ok(half_of_a_clone_group(inode));
        fakes.disk.measurements.insert(cache(name), half);
    }
    let survey = scanned(&fakes, &rules);

    let plan = build(&survey, &ids(&rules), Removal::Trash);

    let alone: Vec<_> = plan.steps().iter().map(|step| step.expected).collect();
    assert_eq!(alone, [Some(frees(0)), Some(frees(0))]);
    assert_eq!(plan.expected.likely, Bytes(100));
    let one = build(&survey, &ids(&rules[..1]), Removal::Trash);
    assert_eq!(one.expected.likely, Bytes(0));
}

#[test]
fn promises_nothing_for_a_command_that_keeps_a_part() {
    let rules = [pnpm_rule()];
    let fakes = found(&rules);

    let plan = planned(&fakes, &rules, Removal::Trash);

    assert_eq!(plan.steps()[0].expected, None);
    assert_eq!(plan.expected, frees(0));
}

#[test]
fn permanent_changes_trash_but_not_owner_commands() {
    let rules = [trash_rule("a"), npm_rule()];
    let fakes = found(&rules);
    let survey = scanned(&fakes, &rules);
    let npm = Operation::Command(command_of(&rules[1]));
    for (removal, first) in [
        (Removal::Trash, Operation::Trash),
        (Removal::Permanent, Operation::Delete),
    ] {
        let plan = build(&survey, &ids(&rules), removal);
        let operations: Vec<_> = plan.steps().iter().map(|step| &step.operation).collect();
        assert_eq!(operations, [&first, &npm]);
    }
}

#[test]
fn removes_each_folder_the_way_its_step_says() {
    let rules = [trash_rule("a"), npm_rule()];
    let npm = Call::Run(command_of(&rules[1]), cache("npm-cache"));
    for removal in BOTH {
        let first = taken(removal, cache("a"));
        let fakes = found(&rules);
        let plan = planned(&fakes, &rules, removal);

        let outcomes = execute(plan, &policy(), &fakes.read(), &fakes.write());

        assert_eq!(removals(&fakes), [first, npm.clone()]);
        let ended: Vec<_> = outcomes
            .iter()
            .map(|o| (&o.rule, o.target.as_path(), &o.status))
            .collect();
        let [a, b] = [cache("a"), cache("npm-cache")];
        let done = &Status::Done;
        assert_eq!(
            ended,
            [(&rules[0].id, &*a, done), (&rules[1].id, &*b, done)]
        );
    }
}

/// The calls of cleaning one rule.
fn calls_of(rule: &Rule, removal: Removal) -> Vec<Call> {
    let (status, fakes) = after_scan(rule, removal, |_| {});
    assert_eq!(status, Status::Done);
    fakes.calls()
}

/// Every call for one folder of a trash rule, in order.
fn calls_for_a_folder(rule: &Rule, removal: Removal, path: PathBuf) -> [Call; 7] {
    [
        Call::Measure(path.clone()),
        Call::AnyRunning(rule.safety.running.clone()),
        Call::AnyRunningFrom(vec![path.clone()]),
        Call::Started(path.clone()),
        Call::Facts(path.clone()),
        taken(removal, path.clone()),
        Call::Finished(path, Status::Done),
    ]
}

#[test]
fn checks_the_path_after_writing_the_log_and_right_before_removal() {
    let rule = trash_rule("a");
    for removal in BOTH {
        let expected = calls_for_a_folder(&rule, removal, cache("a"));
        assert_eq!(calls_of(&rule, removal), expected);
    }

    let rule = uv_rule();
    let path = cache("uv-cache");
    let expected = [
        Call::Passes(Precheck::UvLinkModeNotSymlink),
        Call::AnyRunning(rule.safety.running.clone()),
        Call::AnyRunningFrom(vec![path.clone()]),
        Call::Locate(rule.location.clone()),
        Call::Started(path.clone()),
        Call::Facts(path.clone()),
        Call::Run(command_of(&rule), path.clone()),
        Call::Finished(path, Status::Done),
    ];
    for removal in BOTH {
        assert_eq!(calls_of(&rule, removal), expected);
    }
}

#[test]
fn checks_each_folder_right_before_its_own_removal() {
    let rule = trash_rule("a");
    for removal in BOTH {
        let mut fakes = Fakes::new();
        fakes.finds(&rule, &[cache("x"), cache("y")]);
        let plan = planned(&fakes, std::slice::from_ref(&rule), removal);

        run(&fakes, plan);

        let folder = |name| calls_for_a_folder(&rule, removal, cache(name));
        assert_eq!(fakes.calls(), [folder("x"), folder("y")].concat());
    }
}

#[test]
fn walks_a_folder_again_only_when_a_repository_would_hold_it() {
    let mut allowed = trash_rule("a");
    allowed.safety.allow_git = Some("It clones dependencies here".to_owned());

    for removal in BOTH {
        let measures = |rule: &Rule| {
            let calls = calls_of(rule, removal);
            calls.iter().any(|call| matches!(call, Call::Measure(_)))
        };
        assert!(measures(&trash_rule("a")));
        assert!(!measures(&allowed));
        assert!(!measures(&npm_rule()));
        assert!(!measures(&pnpm_rule()));
    }
}

#[test]
fn skips_a_path_replaced_after_the_scan() {
    for rule in [trash_rule("a"), npm_rule()] {
        let path = cache(&rule.id.0);
        let replaced = |fakes: &mut Fakes| {
            let mut fresh = facts(&path);
            fresh.identity.inode = 11;
            fakes.disk.facts.insert(path.clone(), Ok(fresh));
        };
        assert_refused_late(rule, replaced, refused(Refusal::ChangedSinceScan));
    }
}

#[test]
fn skips_a_path_the_guard_now_refuses() {
    let linked = |fakes: &mut Fakes| {
        let mut fresh = facts(&cache("a"));
        fresh.crosses_symlink = true;
        fakes.disk.facts.insert(cache("a"), Ok(fresh));
    };
    assert_refused_late(trash_rule("a"), linked, refused(Refusal::Symlink));
}

#[test]
fn skips_a_path_that_cannot_be_read_right_before_removal() {
    let cases = [
        (PortError::NotFound, refused(Refusal::ChangedSinceScan)),
        (
            PortError::Denied,
            skipped(Hold::Unreadable(PortError::Denied)),
        ),
    ];
    for (error, expected) in cases {
        let change = |fakes: &mut Fakes| {
            fakes.disk.facts.insert(cache("a"), Err(error.clone()));
        };
        assert_refused_late(trash_rule("a"), change, expected);
    }
}

#[test]
fn skips_an_app_opened_after_the_scan() {
    for (answer, hold) in [(Ok(true), Hold::AppRunning), unseen()] {
        let rule = trash_rule("a");
        let opened = |fakes: &mut Fakes| {
            fakes.answers_running(&trash_rule("a"), answer.clone());
        };
        assert_skipped_early(rule, opened, skipped(hold));
    }
}

/// The answer when a running program could not be looked at, and what comes of it.
fn unseen() -> (Result<bool, PortError>, Hold) {
    let denied = PortError::Denied;
    (Err(denied.clone()), Hold::UseUnknown(denied))
}

#[test]
fn skips_a_program_started_from_the_cache_after_the_scan() {
    for (answer, hold) in [(Ok(true), Hold::InUse), unseen()] {
        for rule in [trash_rule("a"), npm_rule()] {
            let change = |fakes: &mut Fakes| fakes.system.in_use = Some(answer.clone());
            assert_skipped_early(rule, change, skipped(hold.clone()));
        }
    }
}

#[test]
fn skips_a_precheck_that_no_longer_passes() {
    // No rule file may give a trash rule a precheck, but only trash rules are ever deleted.
    let mut checked = trash_rule("a");
    checked.safety.precheck = Some(Precheck::UvLinkModeNotSymlink);
    for answer in [Ok(false), Err(PortError::Denied)] {
        for rule in [uv_rule(), checked.clone()] {
            let change = |fakes: &mut Fakes| fakes.system.precheck = Some(answer.clone());
            assert_skipped_early(
                rule,
                change,
                skipped(Hold::PrecheckFailed(Precheck::UvLinkModeNotSymlink)),
            );
        }
    }
}

#[test]
fn skips_a_step_of_a_rule_that_is_not_verified() {
    let rules = [trash_rule("a")];
    for removal in BOTH {
        let fakes = found(&rules);
        let mut survey = scanned(&fakes, &rules);
        // Changed by hand, as the survey itself would hold such a rule.
        survey.items[0].rule.evidence.verified = Verified::Pending;
        let plan = build(&survey, &ids(&rules), removal);
        fakes.forget_calls();

        assert_eq!(run(&fakes, plan), [skipped(Hold::NotVerified)]);
        assert!(removals(&fakes).is_empty());
        assert!(logged(&fakes).is_empty());
    }
}

#[test]
fn skips_a_repository_made_after_the_scan() {
    let cloned = Measurement {
        contains_repository: true,
        ..measurement(5)
    };
    let partly_read = Measurement {
        unreadable: 1,
        ..measurement(5)
    };
    let cases = [
        (Ok(cloned), refused(Refusal::ContainsRepository)),
        (
            Ok(partly_read),
            skipped(Hold::Unreadable(PortError::Denied)),
        ),
        (
            Err(PortError::Denied),
            skipped(Hold::Unreadable(PortError::Denied)),
        ),
        (Err(PortError::NotFound), refused(Refusal::ChangedSinceScan)),
    ];
    for (found, expected) in cases {
        let change = |fakes: &mut Fakes| {
            fakes.disk.measurements.insert(cache("a"), found.clone());
        };
        assert_skipped_early(trash_rule("a"), change, expected);
    }
}

#[test]
fn skips_a_tool_that_now_names_another_folder() {
    let moved = |fakes: &mut Fakes| {
        fakes.relocates(&npm_rule(), Ok(vec![cache("moved")]));
        let elsewhere = Ok(facts(&cache("moved")));
        fakes.disk.facts.insert(cache("moved"), elsewhere);
    };
    let path = cache("npm-cache");
    let expected = refused(Refusal::ChangedSinceScan);

    let (status, fakes) = after_scan(&npm_rule(), Removal::Trash, moved);

    assert_eq!(status, expected);
    assert!(removals(&fakes).is_empty());
    assert!(fakes.calls().contains(&Call::Facts(cache("moved"))));
    assert!(!fakes.calls().contains(&Call::Facts(path.clone())));
    let ended = Call::Finished(path.clone(), expected);
    assert_eq!(logged(&fakes), [Call::Started(path), ended]);
}

#[test]
fn skips_a_tool_that_does_not_name_exactly_one_folder() {
    let npm = || "npm".to_owned();
    let timed_out = PortError::TimedOut(npm());
    let cases = [
        (Ok(Vec::new()), refused(Refusal::ChangedSinceScan)),
        (
            Ok(vec![cache("npm-cache"), cache("other")]),
            refused(Refusal::ChangedSinceScan),
        ),
        (
            Err(PortError::ToolMissing(npm())),
            skipped(Hold::ToolMissing(npm())),
        ),
        (
            Err(timed_out.clone()),
            skipped(Hold::ToolFailed(npm(), timed_out)),
        ),
    ];
    for (answer, expected) in cases {
        let change = |fakes: &mut Fakes| fakes.relocates(&npm_rule(), answer.clone());
        assert_skipped_early(npm_rule(), change, expected);
    }
}

#[test]
fn removes_nothing_when_the_log_cannot_be_written() {
    let rules = [trash_rule("a"), npm_rule()];
    let full = PortError::Other("disk full".to_owned());
    for removal in BOTH {
        let mut fakes = found(&rules);
        let plan = planned(&fakes, &rules, removal);
        fakes.system.log = Err(full.clone());

        let statuses = run(&fakes, plan);

        let failed = Status::Failed(full.clone());
        assert_eq!(statuses, [failed.clone(), failed]);
        assert!(removals(&fakes).is_empty());
        let started = ["a", "npm-cache"].map(|name| Call::Started(cache(name)));
        assert_eq!(logged(&fakes), started);
    }
}

#[test]
fn one_failure_does_not_stop_the_rest() {
    let rules = [trash_rule("a"), trash_rule("b"), trash_rule("c")];
    let mut fakes = found(&rules);
    let plan = planned(&fakes, &rules, Removal::Trash);
    fakes.system.stuck.insert(cache("a"), PortError::Denied);
    fakes.disk.facts.insert(cache("b"), Err(PortError::Denied));

    let statuses = run(&fakes, plan);

    let expected = [
        Status::Failed(PortError::Denied),
        skipped(Hold::Unreadable(PortError::Denied)),
        Status::Done,
    ];
    assert_eq!(statuses, expected);
    let tried = [Call::Trash(cache("a")), Call::Trash(cache("c"))];
    assert_eq!(removals(&fakes), tried);
    let ended = |call: &&Call| matches!(call, Call::Finished(..));
    assert_eq!(logged(&fakes).iter().filter(ended).count(), 3);
}

#[test]
fn both_rules_of_a_folder_clean_it_in_one_step() {
    let rules = [uv_rule(), uv_unused_rule()];
    let mut fakes = found(&rules[..1]);
    fakes.answers_running(&rules[1], Ok(false));
    let plan = planned(&fakes, &rules, Removal::Trash);

    assert_eq!(run(&fakes, plan), [Status::Done]);

    let full = Call::Run(command_of(&rules[0]), cache("uv-cache"));
    assert_eq!(removals(&fakes), [full]);
}
