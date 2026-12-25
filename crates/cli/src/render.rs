//! Every word that is printed. Nothing is coloured, and what comes from the disk cannot
//! control the terminal.

use std::io::{self, Write};
use std::path::Path;

use desilt_core::guard::Refusal;
use desilt_core::ports::{DisplaySize, PortError};
use desilt_core::rule::{Action, Location, Precheck, Rule, RuleId, Tier, Verified};
use desilt_core::survey::{Hold, Item, Survey, Unrecognized};
use desilt_core::usage::{Bytes, Reclaimable, Usage};
use serde_json::{Value, json};

use crate::AppError;
use crate::commands::scan::PersonalFolder;

/// `likely` is shown when it is at least this much more than `at_least`, and a tenth more.
const WORTH_SHOWING: u64 = 50_000_000;
/// The narrowest column of names, wider than the heading beside `at least`.
const NAME_WIDTH: usize = 24;

/// What the lines of one scan share.
pub struct Layout<'a> {
    /// Written as `~`.
    pub home: &'a Path,
    /// Every rule of this scan, which gives the column width and the names of other rules.
    pub rules: &'a [Rule],
    /// Snapshots may hold what is removed.
    pub snapshots: bool,
}

/// One item, after the heading of its group when `previous` was another one. A rule whose
/// tool is not installed is left to [`survey`].
pub fn item(
    out: &mut dyn Write,
    item: &Item,
    layout: &Layout<'_>,
    previous: &mut Option<Tier>,
) -> io::Result<()> {
    if matches!(item.hold, Some(Hold::ToolMissing(_))) {
        return Ok(());
    }
    let tier = item.rule.tier;
    let width = name_width(layout.rules);
    if *previous != Some(tier) {
        if previous.is_some() {
            writeln!(out)?;
        }
        heading(out, tier, width)?;
        *previous = Some(tier);
    }
    let mark = if item.is_preselected() { "x" } else { " " };
    let name = &item.rule.text.name;
    let size = size_of(item).map(|size| size.at_least.to_string());
    let size = size.unwrap_or_else(|| "unknown".to_owned());
    let notes = notes(item, layout).join("; ");
    let line = format!("  [{mark}] {name:<width$}{size:<7}   {notes}");
    writeln!(out, "{}", line.trim_end())
}

fn heading(out: &mut dyn Write, tier: Tier, width: usize) -> io::Result<()> {
    match tier {
        // The sizes start after the mark, which takes six columns.
        Tier::Safe => writeln!(out, "{:<w$}at least", group(tier), w = width + 6),
        Tier::Rebuild => writeln!(out, "{}", group(tier)),
    }
}

fn group(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "SAFE: comes back by itself",
        Tier::Rebuild => "REBUILD: you may have to download or build again",
    }
}

fn name_width(rules: &[Rule]) -> usize {
    let longest = rules
        .iter()
        .map(|rule| rule.text.name.chars().count())
        .max();
    longest.map_or(NAME_WIDTH, |longest| NAME_WIDTH.max(longest + 4))
}

fn keeps_a_part(rule: &Rule) -> bool {
    matches!(rule.action, Action::Command { partial: true, .. })
}

fn usage_of(item: &Item) -> Usage {
    let mut usage = Usage::default();
    for target in &item.targets {
        usage.merge(&target.usage);
    }
    usage
}

/// `None` when nothing tells what removing the item would free.
fn size_of(item: &Item) -> Option<Reclaimable> {
    let is_known = !item.targets.is_empty() && !keeps_a_part(&item.rule);
    is_known.then(|| usage_of(item).reclaimable())
}

/// What follows the size, the most important first.
fn notes(item: &Item, layout: &Layout<'_>) -> Vec<String> {
    let mut notes = Vec::new();
    let hold = item.hold.as_ref();
    notes.extend(hold.map(|hold| hold_message(hold, item, layout.rules)));
    if keeps_a_part(&item.rule) {
        notes.push("what it frees is known only after cleaning".to_owned());
    }
    if let Some(size) = size_of(item) {
        let allocated = usage_of(item).allocated();
        notes.extend(comparison(size, allocated, layout.snapshots));
        if size.unmeasured > Bytes(0) {
            let more = size.unmeasured;
            notes.push(format!("an estimated {more} more, not measured exactly"));
        }
    }
    // A hold for what could not be read has said it already.
    if !matches!(hold, Some(Hold::Unreadable(_))) {
        notes.extend(unread(item));
    }
    // Only for what may be removed.
    let after = item.rule.text.after.as_ref().filter(|_| hold.is_none());
    notes.extend(after.map(|after| format!("run `{after}` afterwards")));
    notes
}

fn unread(item: &Item) -> Option<String> {
    let count = item.targets.iter().map(|target| target.unreadable);
    match count.fold(0, u64::saturating_add) {
        0 => None,
        1 => Some("1 entry inside could not be read".to_owned()),
        many => Some(format!("{many} entries inside could not be read")),
    }
}

/// What more than `at_least` may come back, and why `du` would say something else.
fn comparison(size: Reclaimable, allocated: Bytes, snapshots: bool) -> Option<String> {
    let more = size.likely.0.saturating_sub(size.at_least.0);
    let is_likely = more >= WORTH_SHOWING && more.saturating_mul(10) >= size.at_least.0;
    let is_far = allocated > Bytes(0) && allocated.0 >= size.likely.0.saturating_mul(2);
    if snapshots {
        // What the snapshots hold cannot be told apart, so no figure is promised.
        let sentence = "more may return when snapshots expire";
        let du = is_far.then(|| format!(" (du says {allocated})"));
        return (is_likely || is_far).then(|| format!("{sentence}{}", du.unwrap_or_default()));
    }
    let likely = format!("likely {}", size.likely);
    if !is_far {
        return is_likely.then_some(likely);
    }
    // Said only when at least half of it is known to be shared with something outside.
    let known = size.likely.0.saturating_add(size.unmeasured.0);
    let is_shared = allocated.0.saturating_sub(known) >= allocated.0 / 2;
    let why = if is_shared {
        ", mostly shared copies"
    } else {
        ""
    };
    let du = format!("du says {allocated}{why}");
    Some(if is_likely {
        format!("{likely} ({du})")
    } else {
        du
    })
}

/// Why an item may not be selected, in words that stay true when a check could not be made.
fn hold_message(hold: &Hold, item: &Item, rules: &[Rule]) -> String {
    let rule = &item.rule;
    let fixed = match hold {
        Hold::AppRunning => return running_message(&rule.safety.running),
        Hold::Overlaps(other) if *other != rule.id => return overlap_message(other, rules),
        Hold::ToolMissing(tool) => return format!("not checked: {tool} is not installed"),
        Hold::Overlaps(_) => "skipped: its folders lie inside one another",
        Hold::InUse => "skipped while a program runs from this folder",
        Hold::Refused(refusal) => refusal_message(*refusal),
        Hold::Unreadable(_) => match unread(item) {
            Some(count) => return format!("skipped: {count}"),
            None => "skipped: not everything in it could be read",
        },
        Hold::PrecheckFailed => "skipped: uv may be set to link packages into its cache",
        Hold::NotVerified => "shown only: removing it has not been tested yet",
    };
    fixed.to_owned()
}

fn refusal_message(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Protected => "skipped: this folder is protected",
        Refusal::Symlink => "skipped: it is a link to another place",
        Refusal::ContainsRepository => "skipped: it holds a Git repository",
        Refusal::OtherVolume => "skipped: it is on another volume",
        Refusal::NotOwned => "skipped: it belongs to another user",
        Refusal::OutsideHome => "skipped: it is outside your home folder",
        Refusal::NotACacheFolder => "skipped: it is not in a known cache folder",
        Refusal::NotPlainPath => "skipped: its path is not a plain one",
        Refusal::ChangedSinceScan => "skipped: it changed since the scan",
    }
}

fn running_message(names: &[String]) -> String {
    let names = app_names(names).join(" or ");
    format!("skipped while {names} is running")
}

fn app_names(names: &[String]) -> Vec<&str> {
    let names = names.iter();
    names
        .map(|name| name.strip_suffix(".app").unwrap_or(name))
        .collect()
}

fn overlap_message(other: &RuleId, rules: &[Rule]) -> String {
    let named = rules.iter().find(|rule| rule.id == *other);
    let name = named.map_or(other.0.as_str(), |rule| &rule.text.name);
    format!("skipped: shares a folder with {name}")
}

fn reason(hold: &Hold) -> &'static str {
    match hold {
        Hold::AppRunning => "app_running",
        Hold::InUse => "in_use",
        Hold::Refused(_) => "refused",
        Hold::Unreadable(_) => "unreadable",
        Hold::Overlaps(_) => "overlaps",
        Hold::PrecheckFailed => "precheck_failed",
        Hold::NotVerified => "not_verified",
        Hold::ToolMissing(_) => "tool_missing",
    }
}

/// What follows the items.
pub fn survey(
    out: &mut dyn Write,
    survey: &Survey,
    personal: &[PersonalFolder],
    layout: &Layout<'_>,
) -> io::Result<()> {
    if !survey.unrecognized.is_empty() {
        writeln!(out, "\nNOT RECOGNIZED: shown only, never deleted")?;
    }
    for folder in &survey.unrecognized {
        let path = shown(&folder.path, layout.home);
        let left_out = left_out(folder.unreadable);
        writeln!(out, "      {path} {}{left_out}", folder.size)?;
    }
    if !personal.is_empty() {
        writeln!(out, "\nPERSONAL: shown only, never deleted")?;
    }
    for folder in personal {
        let path = shown(&folder.path, layout.home);
        writeln!(out, "      {path} {}", personal_size(&folder.size))?;
    }
    summary(out, &survey.items)
}

/// What follows a size that does not count everything.
fn left_out(unreadable: u64) -> &'static str {
    match unreadable {
        0 => "",
        _ => ", not everything in it could be read",
    }
}

fn personal_size(size: &Result<DisplaySize, PortError>) -> String {
    match size {
        Ok(found) => format!("{}{}", found.size, left_out(found.unreadable)),
        Err(PortError::Denied) => "no access (your terminal may need Full Disk Access)".to_owned(),
        Err(_) => "could not be read".to_owned(),
    }
}

fn summary(out: &mut dyn Write, items: &[Item]) -> io::Result<()> {
    let marked = items.iter().filter(|item| item.is_preselected());
    let sizes = marked.filter_map(size_of).map(|size| size.at_least.0);
    let selected = Bytes(sizes.fold(0, u64::saturating_add));
    writeln!(out, "\nSelected: at least {selected}")?;
    let mut missing: Vec<&str> = Vec::new();
    for item in items {
        if let Some(Hold::ToolMissing(tool)) = &item.hold
            && !missing.contains(&tool.as_str())
        {
            missing.push(tool);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    writeln!(out, "Not checked, not installed: {}", missing.join(", "))
}

/// The whole scan as one JSON document. Sizes are in bytes and paths are whole.
pub fn json(
    out: &mut dyn Write,
    survey: &Survey,
    personal: &[PersonalFolder],
    layout: &Layout<'_>,
) -> io::Result<()> {
    let items = survey.items.iter().map(|item| json_item(item, layout));
    let unknown = survey.unrecognized.iter().map(json_unrecognized);
    let mut document = json!({
        "has_snapshots": layout.snapshots,
        "items": items.collect::<Vec<_>>(),
        "unrecognized": unknown.collect::<Vec<_>>(),
    });
    if !personal.is_empty() {
        document["personal"] = personal.iter().map(json_personal).collect();
    }
    serde_json::to_writer_pretty(&mut *out, &document)?;
    writeln!(out)
}

fn json_item(item: &Item, layout: &Layout<'_>) -> Value {
    let size = size_of(item);
    let likely = size.filter(|_| !layout.snapshots);
    let hold = item.hold.as_ref().map(|hold| {
        let message = hold_message(hold, item, layout.rules);
        json!({ "reason": reason(hold), "message": message })
    });
    let paths = item.targets.iter();
    let paths = paths.map(|target| target.path.as_path().to_string_lossy());
    json!({
        "id": item.rule.id.0,
        "tier": tier_word(item.rule.tier),
        "at_least": size.map(|size| size.at_least.0),
        "likely": likely.map(|size| size.likely.0),
        "hold": hold,
        "paths": paths.collect::<Vec<_>>(),
    })
}

fn json_unrecognized(folder: &Unrecognized) -> Value {
    json!({
        "path": folder.path.to_string_lossy(),
        "size": folder.size.0,
        "unreadable": folder.unreadable,
    })
}

fn json_personal(folder: &PersonalFolder) -> Value {
    let error = folder.size.as_ref().err().map(|error| match error {
        PortError::Denied => "no_access",
        _ => "unreadable",
    });
    json!({
        "path": folder.path.to_string_lossy(),
        "size": folder.size.as_ref().ok().map(|found| found.size.0),
        "unreadable": folder.size.as_ref().ok().map(|found| found.unreadable),
        "error": error,
    })
}

fn tier_word(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "safe",
        Tier::Rebuild => "rebuild",
    }
}

/// Everything about one rule.
pub fn rule(out: &mut dyn Write, rule: &Rule) -> io::Result<()> {
    writeln!(out, "{} ({})", rule.text.name, rule.id.0)?;
    writeln!(out, "{}\n", group(rule.tier))?;
    for (label, value) in facts(rule) {
        writeln!(out, "{label:<22}{value}")?;
    }
    Ok(())
}

fn facts(rule: &Rule) -> Vec<(&'static str, String)> {
    let text = &rule.text;
    let mut facts: Vec<_> = places(&rule.location);
    facts.push(("Cleaned by", cleaned_by(&rule.action)));
    facts.push(("Comes back", text.recreated_by.clone()));
    facts.push(("Cost", text.cost.clone()));
    let after = text.after.as_ref();
    facts.extend(after.map(|after| ("Afterwards", format!("run `{after}`"))));
    let running = &rule.safety.running;
    if !running.is_empty() {
        facts.push(("Skipped while running", app_names(running).join(", ")));
    }
    facts.extend(checks(rule));
    facts.push(("Tested", tested(&rule.evidence.verified)));
    facts.push(("Source", rule.evidence.source.clone()));
    facts
}

fn places(location: &Location) -> Vec<(&'static str, String)> {
    match location {
        Location::Paths(patterns) => {
            let spelled = patterns.iter().map(|pattern| {
                pattern
                    .replace("{home}", "~")
                    .replace("{user_caches}", "~/Library/Caches")
            });
            spelled.map(|place| ("Looks in", place)).collect()
        }
        Location::Ask { command, subdir } => {
            let asked = format!("the folder that `{}` names", spelled(command));
            let below = subdir.as_ref().map(|name| format!(", then `{name}` in it"));
            vec![("Looks in", asked + &below.unwrap_or_default())]
        }
    }
}

fn spelled(command: &desilt_core::rule::OwnerCommand) -> String {
    format!("{} {}", command.program, command.args.join(" "))
}

fn cleaned_by(action: &Action) -> String {
    match action {
        Action::Trash => "moving what is in it to the Trash".to_owned(),
        Action::Command { command, partial } => {
            let keeps = if *partial {
                ", which keeps part of it"
            } else {
                ""
            };
            format!("running `{}`{keeps}", spelled(command))
        }
    }
}

fn checks(rule: &Rule) -> Vec<(&'static str, String)> {
    let precheck = rule.safety.precheck.map(|check| match check {
        Precheck::UvLinkModeNotSymlink => "uv is not set to link packages into its cache",
    });
    let git = rule.safety.allow_git.as_ref();
    let precheck = precheck.map(|check| ("Only when", check.to_owned()));
    let git = git.map(|why| ("Git repositories", why.clone()));
    precheck.into_iter().chain(git).collect()
}

fn tested(verified: &Verified) -> String {
    match verified {
        Verified::Pending => "not tested yet, so it is only shown".to_owned(),
        Verified::On(versions) => versions.clone(),
    }
}

/// Why a whole command failed, and what to do about it.
pub fn error(out: &mut dyn Write, error: &AppError) -> io::Result<()> {
    let text = match error {
        AppError::Usage(text) => text.clone(),
        AppError::Platform(error) => format!("cannot look at this Mac: {error}"),
        AppError::Output(error) => format!("cannot write the result: {error}"),
    };
    writeln!(out, "{}: {}", desilt_core::APP_NAME, printable(&text))
}

/// The message for an id that no rule has.
pub fn unknown_rule(id: &str, rules: &[Rule]) -> String {
    let known: Vec<_> = rules.iter().map(|rule| rule.id.0.as_str()).collect();
    format!(
        "no rule is called `{id}`. Known rules: {}",
        known.join(", ")
    )
}

/// A path as it is shown to a person.
fn shown(path: &Path, home: &Path) -> String {
    let short = match path.strip_prefix(home) {
        Ok(below) => format!("~/{}", below.display()),
        Err(_) => path.display().to_string(),
    };
    printable(&short)
}

/// Writes out the characters that could move the cursor or reorder the line.
fn printable(text: &str) -> String {
    let steers = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let escape = |c: char| match steers(c) {
        true => c.escape_default().to_string(),
        false => c.to_string(),
    };
    text.chars().map(escape).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use desilt_core::guard::{self, FileIdentity, PathFacts, Policy};
    use desilt_core::rule::{self, RuleId};
    use desilt_core::survey::Target;
    use desilt_core::usage::{Bytes, CloneInfo, FileRecord, Usage};

    use super::*;

    const HOME: &str = "/Users/u";
    const MB: u64 = 1_000_000;

    fn sample(id: &str, name: &str, tier: &str) -> Rule {
        let text = format!(
            r#"
id = "{id}"
os = "macos"
tier = "{tier}"
action = "trash"
location.paths = ["{{user_caches}}/{id}"]

[safety]
running = ["Firefox.app", "firefox"]

[text]
name = "{name}"
recreated_by = "It is filled again"
cost = "Slower the first time"
after = "npx playwright install"

[evidence]
source = "https://example.com"
verified = "pending"
"#
        );
        rule::parse(id, &text).unwrap()
    }

    fn rules() -> Vec<Rule> {
        vec![
            sample("a", "Alpha cache", "safe"),
            sample("b", "Beta cache", "rebuild"),
        ]
    }

    fn pnpm() -> Rule {
        let text = r#"
id = "p"
os = "macos"
tier = "safe"
action.command = { program = "pnpm", args = ["store", "prune"], partial = true }
location.ask = { program = "pnpm", args = ["store", "path"] }

[safety]
running = ["pnpm-app"]

[text]
name = "pnpm store"
recreated_by = "pnpm downloads again"
cost = "Slower installs"

[evidence]
source = "https://example.com"
verified = "pending"
"#;
        rule::parse("p", text).unwrap()
    }

    /// An approved folder holding one file for each `(allocated, private)`.
    fn target(files: &[(u64, Option<u64>)]) -> Target {
        let policy = Policy {
            home: PathBuf::from(HOME),
            home_device: 1,
            protected: Vec::new(),
            cache_roots: vec![PathBuf::from("/Users/u/Library/Caches")],
            cache_folders: Vec::new(),
        };
        let facts = PathFacts {
            path: PathBuf::from("/Users/u/Library/Caches/a"),
            identity: FileIdentity {
                device: 1,
                inode: 1,
            },
            crosses_symlink: false,
            owned_by_user: true,
        };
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
        Target {
            path: guard::approve(facts, &policy).unwrap(),
            usage,
            unreadable: 0,
        }
    }

    /// `private` bytes of its own, and `shared` bytes that two clones inside it share.
    fn cloned(private: u64, shared: u64) -> Target {
        let mut target = target(&[(private, Some(private))]);
        for inode in [10, 11] {
            target.usage.add(&FileRecord {
                inode,
                links: 1,
                allocated: Bytes(shared),
                private: Some(Bytes(0)),
                clone: Some(CloneInfo { id: 1, copies: 2 }),
            });
        }
        target
    }

    fn found(rule: Rule, targets: Vec<Target>, hold: Option<Hold>) -> Item {
        Item {
            rule,
            targets,
            hold,
        }
    }

    fn layout(rules: &[Rule], snapshots: bool) -> Layout<'_> {
        Layout {
            home: Path::new(HOME),
            rules,
            snapshots,
        }
    }

    fn line(found: &Item, snapshots: bool) -> String {
        let rules = rules();
        let mut out = Vec::new();
        item(&mut out, found, &layout(&rules, snapshots), &mut None).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn line_of(targets: Vec<Target>, snapshots: bool) -> String {
        line(&found(rules().remove(0), targets, None), snapshots)
    }

    fn tail(survey_of: Survey) -> String {
        let rules = rules();
        let mut out = Vec::new();
        survey(&mut out, &survey_of, &[], &layout(&rules, false)).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn held(hold: Hold) -> String {
        line(
            &found(rules().remove(0), vec![target(&[(5, Some(5))])], Some(hold)),
            false,
        )
    }

    #[test]
    fn says_why_an_item_is_held() {
        let sentences = [
            (
                Hold::AppRunning,
                "skipped while Firefox or firefox is running",
            ),
            (Hold::InUse, "skipped while a program runs from this folder"),
            (
                Hold::Unreadable(PortError::Denied),
                "skipped: not everything in it could be read",
            ),
            (
                Hold::Overlaps(RuleId("b".to_owned())),
                "skipped: shares a folder with Beta cache",
            ),
            (
                Hold::Overlaps(RuleId("a".to_owned())),
                "skipped: its folders lie inside one another",
            ),
            (
                Hold::PrecheckFailed,
                "skipped: uv may be set to link packages into its cache",
            ),
            (
                Hold::NotVerified,
                "shown only: removing it has not been tested yet",
            ),
        ];
        for (hold, sentence) in sentences {
            let line = held(hold.clone());
            assert!(line.contains(sentence), "{hold:?}: {line}");
            assert!(line.contains("[ ] Alpha cache"), "{line}");
            assert!(!line.contains("npx"), "{line}");
        }
    }

    #[test]
    fn says_what_a_refusal_is() {
        let sentences = [
            (Refusal::Protected, "this folder is protected"),
            (Refusal::Symlink, "it is a link to another place"),
            (Refusal::ContainsRepository, "it holds a Git repository"),
            (Refusal::OtherVolume, "it is on another volume"),
            (Refusal::NotOwned, "it belongs to another user"),
            (Refusal::OutsideHome, "it is outside your home folder"),
            (
                Refusal::NotACacheFolder,
                "it is not in a known cache folder",
            ),
            (Refusal::NotPlainPath, "its path is not a plain one"),
            (Refusal::ChangedSinceScan, "it changed since the scan"),
        ];
        for (refusal, sentence) in sentences {
            let line = held(Hold::Refused(refusal));
            assert!(line.ends_with(&format!("skipped: {sentence}\n")), "{line}");
        }
    }

    #[test]
    fn says_once_how_much_could_not_be_read() {
        let unreadable = |count, hold| {
            let mut target = target(&[(5, Some(5))]);
            target.unreadable = count;
            line(&found(rules().remove(0), vec![target], Some(hold)), false)
        };
        let denied = || Hold::Unreadable(PortError::Denied);

        let one = unreadable(1, denied());
        assert!(
            one.ends_with("   skipped: 1 entry inside could not be read\n"),
            "{one}"
        );
        let two = unreadable(2, denied());
        assert!(
            two.ends_with("   skipped: 2 entries inside could not be read\n"),
            "{two}"
        );
        let uncounted = unreadable(0, denied());
        assert!(uncounted.ends_with("skipped: not everything in it could be read\n"));
        // Under another reason the count is still said.
        let other = unreadable(2, Hold::InUse);
        assert!(
            other.contains("; 2 entries inside could not be read"),
            "{other}"
        );
    }

    #[test]
    fn says_when_a_size_to_show_leaves_something_out() {
        let partly = |unreadable| DisplaySize {
            size: Bytes(317 * MB),
            unreadable,
        };
        let personal = [("Downloads", 2), (".Trash", 0)].map(|(name, unreadable)| PersonalFolder {
            path: Path::new(HOME).join(name),
            size: Ok(partly(unreadable)),
        });
        let found = Survey {
            items: Vec::new(),
            unrecognized: vec![Unrecognized {
                path: PathBuf::from("/Users/u/.cache/big"),
                size: Bytes(317 * MB),
                unreadable: 1,
            }],
        };
        let rules = rules();
        let mut out = Vec::new();

        survey(&mut out, &found, &personal, &layout(&rules, false)).unwrap();

        let printed = String::from_utf8(out).unwrap();
        for folder in ["~/.cache/big", "~/Downloads"] {
            let line = format!("{folder} 317 MB, not everything in it could be read\n");
            assert!(printed.contains(&line), "{printed}");
        }
        assert!(printed.contains("~/.Trash 317 MB\n"), "{printed}");
    }

    #[test]
    fn marks_only_a_safe_item_without_a_hold() {
        let rules = rules();
        let full = || vec![target(&[(5, Some(5))])];
        let safe = line(&found(rules[0].clone(), full(), None), false);
        let rebuild = line(&found(rules[1].clone(), full(), None), false);
        let shared = vec![target(&[(5 * MB, Some(0))])];
        let shared = line(&found(rules[0].clone(), shared, None), false);
        assert!(shared.contains("[ ] Alpha cache"), "{shared}");

        assert!(safe.starts_with("SAFE: comes back by itself"), "{safe}");
        assert!(safe.contains("  at least\n  [x] Alpha cache"), "{safe}");
        assert!(rebuild.starts_with("REBUILD: you may have to"), "{rebuild}");
        assert!(rebuild.contains("[ ] Beta cache"), "{rebuild}");
        assert!(rebuild.contains("run `npx playwright install` afterwards"));
    }

    #[test]
    fn prints_a_heading_once_for_its_group() {
        let rules = rules();
        let found = found(rules[0].clone(), vec![target(&[])], None);
        let (mut out, mut previous) = (Vec::new(), None);
        for _ in 0..2 {
            item(&mut out, &found, &layout(&rules, false), &mut previous).unwrap();
        }
        let printed = String::from_utf8(out).unwrap();
        assert_eq!(printed.matches("SAFE:").count(), 1, "{printed}");
    }

    #[test]
    fn shows_likely_and_du_only_when_they_matter() {
        // 50 MB and 10% more than `at_least`, and just under each.
        let shows = |private, shared| line_of(vec![cloned(private, shared)], false);
        assert!(shows(500 * MB, 50 * MB).contains("likely 550 MB"));
        assert!(!shows(400 * MB, 49 * MB).contains("likely"));
        assert!(!shows(501 * MB, 50 * MB).contains("likely"));

        let twice = line_of(vec![target(&[(200 * MB, Some(100 * MB))])], false);
        assert!(
            twice.contains("du says 200 MB, mostly shared copies"),
            "{twice}"
        );
        let less = line_of(vec![target(&[(199 * MB, Some(100 * MB))])], false);
        assert!(!less.contains("du says"), "{less}");

        let outside = target(&[(500 * MB, Some(0))]);
        let both = line_of(vec![cloned(100 * MB, 200 * MB), outside], false);
        assert!(
            both.contains("likely 300 MB (du says 1.0 GB, mostly shared copies)"),
            "{both}"
        );
    }

    #[test]
    fn hides_likely_when_there_are_snapshots() {
        let line = line_of(vec![cloned(500 * MB, 50 * MB)], true);
        assert!(!line.contains("likely"), "{line}");
        assert!(line.contains("more may return when snapshots expire"));

        // What snapshots hold is not a copy that something shares.
        let held = line_of(vec![target(&[(200 * MB, Some(0))])], true);
        assert!(held.contains("more may return when snapshots expire (du says 200 MB)"));
        assert!(!held.contains("shared"), "{held}");

        let nothing = line_of(vec![target(&[(5 * MB, Some(5 * MB))])], true);
        assert!(!nothing.contains("snapshots"), "{nothing}");
    }

    #[test]
    fn labels_unmeasured_bytes_as_an_estimate() {
        let targets = vec![target(&[(7 * MB, Some(7 * MB)), (300 * MB, None)])];
        let item = found(rules().remove(0), targets, None);

        let line = line(&item, false);
        assert!(line.contains("7 MB"), "{line}");
        assert!(line.contains("an estimated 300 MB more, not measured exactly"));
        // Nobody knows that any of it is shared.
        assert!(line.contains("du says 307 MB"), "{line}");
        assert!(!line.contains("shared"), "{line}");

        let tail = tail(Survey {
            items: vec![item],
            unrecognized: Vec::new(),
        });
        assert!(tail.contains("Selected: at least 7 MB\n"), "{tail}");
    }

    #[test]
    fn partial_commands_show_unknown_until_run() {
        let item = found(pnpm(), vec![target(&[])], None);

        let line = line(&item, false);
        assert!(line.contains("[x] pnpm store"), "{line}");
        assert!(line.contains("unknown"), "{line}");
        assert!(line.contains("known only after cleaning"), "{line}");
        assert!(!line.contains("0 B"), "{line}");

        let tail = tail(Survey {
            items: vec![item],
            unrecognized: Vec::new(),
        });
        assert!(tail.contains("Selected: at least 0 B\n"), "{tail}");
    }

    #[test]
    fn selected_adds_the_marked_items_only() {
        let rules = rules();
        let five =
            |rule: &Rule, hold| found(rule.clone(), vec![target(&[(5 * MB, Some(5 * MB))])], hold);
        let items = vec![
            five(&rules[0], None),
            five(&rules[0], Some(Hold::InUse)),
            five(&rules[1], None),
        ];

        let tail = tail(Survey {
            items,
            unrecognized: Vec::new(),
        });

        assert!(tail.contains("Selected: at least 5 MB\n"), "{tail}");
    }

    #[test]
    fn ends_with_the_tools_that_are_not_installed() {
        let missing = |tool: &str| {
            let hold = Hold::ToolMissing(tool.to_owned());
            found(pnpm(), Vec::new(), Some(hold))
        };
        let items = vec![missing("npm"), missing("pnpm")];
        assert_eq!(line(&items[0], false), "");

        let tail = tail(Survey {
            items,
            unrecognized: Vec::new(),
        });

        assert!(
            tail.ends_with("\nNot checked, not installed: npm, pnpm\n"),
            "{tail}"
        );
    }

    #[test]
    fn a_name_on_the_disk_cannot_control_the_terminal() {
        let path = PathBuf::from("/Users/u/.cache/a\x1b[2J\nb\u{202e}c");

        let tail = tail(Survey {
            items: Vec::new(),
            unrecognized: vec![Unrecognized {
                path,
                size: Bytes(317 * MB),
                unreadable: 0,
            }],
        });

        let expected = "      ~/.cache/a\\u{1b}[2J\\nb\\u{202e}c 317 MB\n";
        assert!(tail.contains(expected), "{tail:?}");
        assert!(tail.contains("NOT RECOGNIZED: shown only, never deleted"));
    }
}
