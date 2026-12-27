//! The whole scan as JSON, for a program to read.

use std::io::{self, Write};

use desilt_core::ports::PortError;
use desilt_core::rule::Tier;
use desilt_core::survey::{Hold, Item, Survey, Unrecognized};
use serde_json::{Value, json};

use super::{Layout, hold_message, size_of, steers};
use crate::commands::scan::PersonalFolder;

/// The whole scan as one JSON document. Sizes are in bytes and paths are whole.
pub fn json(
    out: &mut dyn Write,
    survey: &Survey,
    personal: Option<&[PersonalFolder]>,
    layout: &Layout<'_>,
) -> io::Result<()> {
    let items = survey.items.iter().map(|item| json_item(item, layout));
    let unknown = survey.unrecognized.iter().map(json_unrecognized);
    let mut document = json!({
        "has_snapshots": layout.snapshots,
        "items": items.collect::<Vec<_>>(),
        "unrecognized": unknown.collect::<Vec<_>>(),
    });
    if let Some(personal) = personal {
        document["personal"] = personal.iter().map(json_personal).collect();
    }
    let text = serde_json::to_string_pretty(&document)?;
    writeln!(out, "{}", escaped(&text))
}

/// Writes what would steer a terminal as `\uXXXX`, which `serde_json` does only below U+0020.
/// The line ends between the values are the only such characters that are not inside a string.
fn escaped(document: &str) -> String {
    let escape = |c: char| match steers(c) && c != '\n' {
        // All of them are below U+10000, so one unit of four digits holds each.
        true => format!("\\u{:04x}", u32::from(c)),
        false => c.to_string(),
    };
    document.chars().map(escape).collect()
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
        "unmeasured": size.map(|size| size.unmeasured.0),
        "unreadable": item.unreadable(),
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
        PortError::NotFound
        | PortError::ToolMissing(_)
        | PortError::TimedOut(_)
        | PortError::Other(_) => "unreadable",
    });
    json!({
        "path": folder.path.to_string_lossy(),
        "size": folder.size.as_ref().ok().map(|found| found.size.0),
        "unreadable": folder.size.as_ref().ok().map(|found| found.unreadable),
        "error": error,
    })
}

fn reason(hold: &Hold) -> &'static str {
    match hold {
        Hold::AppRunning => "app_running",
        Hold::InUse => "in_use",
        Hold::Refused(_) => "refused",
        Hold::Unreadable(_) => "unreadable",
        Hold::Overlaps(_) => "overlaps",
        Hold::PrecheckFailed(_) => "precheck_failed",
        Hold::NotVerified => "not_verified",
        Hold::ToolMissing(_) => "tool_missing",
        Hold::ToolFailed(..) => "tool_failed",
        Hold::NoMark => "no_mark",
        Hold::Foreign(_) => "foreign_entry",
        Hold::NoRecord => "no_record",
        Hold::SeenByGit => "seen_by_git",
        Hold::GitUnknown(_) => "git_unknown",
        Hold::ProjectInUse => "project_in_use",
    }
}

fn tier_word(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "safe",
        Tier::Rebuild => "rebuild",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use desilt_core::guard::Refusal;
    use desilt_core::rule::{self, Precheck, Rule, RuleId};

    use super::*;

    fn rule(id: &str, name: &str) -> Rule {
        let text = format!(
            r#"
id = "{id}"
os = "macos"
tier = "rebuild"
action = "trash"
location.paths = ["{{user_caches}}/{id}"]

[safety]
running = ["Firefox.app", "firefox"]

[text]
name = "{name}"
recreated_by = "It is filled again"
cost = "Slower the first time"

[evidence]
source = "https://example.com"
verified = "pending"
"#
        );
        rule::parse(id, &text).unwrap()
    }

    fn written(item: Item) -> Value {
        let rules = [item.rule.clone(), rule("b", "Beta cache")];
        let layout = Layout {
            home: Path::new("/Users/u"),
            rules: &rules,
            snapshots: false,
        };
        json_item(&item, &layout)
    }

    fn held(hold: Hold) -> Value {
        written(Item {
            rule: rule("a", "Alpha cache"),
            targets: Vec::new(),
            hold: Some(hold),
            every_path_measured: false,
        })
    }

    fn refusals() -> Vec<(Hold, &'static str, &'static str)> {
        let sentences = [
            (Refusal::Protected, "skipped: this folder is protected"),
            (Refusal::Symlink, "skipped: it is a link to another place"),
            (
                Refusal::ContainsRepository,
                "skipped: it holds a Git repository",
            ),
            (Refusal::OtherVolume, "skipped: it is on another volume"),
            (Refusal::NotOwned, "skipped: it belongs to another user"),
            (
                Refusal::OutsideHome,
                "skipped: it is outside your home folder",
            ),
            (
                Refusal::NotACacheFolder,
                "skipped: it is not in a known cache folder",
            ),
            (
                Refusal::OutsideProjects,
                "skipped: it is not in a folder that you named",
            ),
            (
                Refusal::InACache,
                "skipped: it is in a cache and not in a project",
            ),
            (
                Refusal::NotPlainPath,
                "skipped: its path is not a plain one",
            ),
            (
                Refusal::ChangedSinceScan,
                "skipped: it changed since the scan",
            ),
        ];
        let held =
            sentences.map(|(refusal, sentence)| (Hold::Refused(refusal), sentence, "refused"));
        held.to_vec()
    }

    fn failures() -> Vec<(Hold, &'static str, &'static str)> {
        let failed = |error| Hold::ToolFailed("npm".to_owned(), error);
        let other = |text: &str| failed(PortError::Other(text.to_owned()));
        vec![
            (
                failed(PortError::TimedOut("npm".to_owned())),
                "skipped: npm did not say where its cache is: it did not answer in time",
                "tool_failed",
            ),
            (
                other("`npm` failed: exit status: 3"),
                "skipped: npm did not say where its cache is: exit status: 3",
                "tool_failed",
            ),
            (
                other("`npm` did not name exactly one folder"),
                "skipped: npm did not say where its cache is: it did not name exactly one folder",
                "tool_failed",
            ),
            (
                other("odd\u{1b}[2J"),
                "skipped: npm did not say where its cache is: odd\\u{1b}[2J",
                "tool_failed",
            ),
        ]
    }

    fn others() -> Vec<(Hold, &'static str, &'static str)> {
        let overlaps = |id: &str| Hold::Overlaps(RuleId(id.to_owned()));
        vec![
            (
                Hold::AppRunning,
                "skipped while Firefox or firefox is running",
                "app_running",
            ),
            (
                Hold::InUse,
                "skipped while a program runs from this folder",
                "in_use",
            ),
            (
                Hold::Unreadable(PortError::Denied),
                "skipped: not everything in it could be read",
                "unreadable",
            ),
            (
                overlaps("b"),
                "skipped: shares a folder with Beta cache",
                "overlaps",
            ),
            (
                overlaps("a"),
                "skipped: its folders lie inside one another",
                "overlaps",
            ),
        ]
    }

    /// The reasons that belong to a rule, not to what was found.
    fn rule_wide() -> Vec<(Hold, &'static str, &'static str)> {
        vec![
            (
                Hold::PrecheckFailed(Precheck::UvLinkModeNotSymlink),
                "skipped: uv may be set to link packages into its cache",
                "precheck_failed",
            ),
            (
                Hold::PrecheckFailed(Precheck::NoGoFuzzInputs),
                "skipped: it may hold fuzzing inputs, which Go keeps",
                "precheck_failed",
            ),
            (
                Hold::PrecheckFailed(Precheck::Pnpm12_23OrLater),
                "skipped: it needs pnpm 12.23 or later, which could not be confirmed",
                "precheck_failed",
            ),
            (
                Hold::NotVerified,
                "shown only: removing it has not been tested yet",
                "not_verified",
            ),
            (
                Hold::ToolMissing("npm".to_owned()),
                "not checked: npm is not installed",
                "tool_missing",
            ),
        ]
    }

    /// The reasons that only a build folder in a project has.
    fn of_a_build_folder() -> Vec<(Hold, &'static str, &'static str)> {
        let unknown = |text: &str| Hold::GitUnknown(PortError::Other(text.to_owned()));
        vec![
            (
                Hold::NoMark,
                "skipped: nothing in it shows which tool made it",
                "no_mark",
            ),
            (
                Hold::Foreign("a\u{1b}[2J".to_owned()),
                "skipped: it also holds `a\\u{1b}[2J`, which its tool is not known to make",
                "foreign_entry",
            ),
            (
                Hold::NoRecord,
                "skipped: nothing beside it says what to install again",
                "no_record",
            ),
            (
                Hold::SeenByGit,
                "skipped: Git does not ignore everything in it",
                "seen_by_git",
            ),
            (
                unknown("odd\u{1b}[2J"),
                "skipped: Git could not say whether it ignores this: odd\\u{1b}[2J",
                "git_unknown",
            ),
            (
                Hold::ProjectInUse,
                "skipped while a program works in its project",
                "project_in_use",
            ),
        ]
    }

    #[test]
    fn writes_every_hold_with_its_sentence_and_reason() {
        let of_caches = [others(), rule_wide(), refusals(), failures()].concat();
        for (hold, message, reason) in [of_caches, of_a_build_folder()].concat() {
            let expected = json!({ "reason": reason, "message": message });
            assert_eq!(held(hold.clone())["hold"], expected, "{hold:?}");
        }
    }

    #[test]
    fn writes_the_tier_and_null_for_what_is_not_known() {
        let item = held(Hold::InUse);

        assert_eq!(item["tier"], "rebuild");
        for field in ["at_least", "likely", "unmeasured", "unreadable"] {
            assert_eq!(item.get(field), Some(&Value::Null), "{field}: {item}");
        }
    }

    #[test]
    fn writes_characters_that_could_steer_a_terminal_as_escapes() {
        let odd = "a\u{7f}b\u{9b}c\u{202e}d\u{61c}e\nf";
        let folder = Unrecognized {
            path: Path::new("/Users/u").join(odd),
            size: desilt_core::usage::Bytes(1),
            unreadable: 0,
        };
        let found = Survey {
            items: Vec::new(),
            unrecognized: vec![folder],
        };
        let layout = Layout {
            home: Path::new("/Users/u"),
            rules: &[],
            snapshots: false,
        };
        let mut out = Vec::new();

        json(&mut out, &found, None, &layout).unwrap();

        let printed = String::from_utf8(out).unwrap();
        let escaped = r"a\u007fb\u009bc\u202ed\u061ce\nf";
        assert!(printed.contains(escaped), "{printed:?}");
        let read: Value = serde_json::from_str(&printed).unwrap();
        assert_eq!(read["unrecognized"][0]["path"], format!("/Users/u/{odd}"));
    }
}
