//! The format of a rule file.
//!
//! `build.rs` compiles this file and its siblings `check`, `pattern`, `project`, `project_file`
//! and `types` too, so that a bad rule fails the build.
//! They may therefore use each other, through `super`, and nothing else from this crate.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use super::check::{
    RuleError, check_command, check_identity, check_os, check_pairing, check_source,
    check_tool_facts, read_verified, refuse, require_entries, require_text,
    require_text_if_present,
};
use super::pattern::check_paths;
use super::types::{Action, Evidence, Location, Precheck, Rule, RuleId, RuleText, Safety, Tier};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a rule file")]
struct RawRule {
    id: String,
    os: String,
    tier: RawTier,
    /// `"trash"` or an `action.command` table, told apart in [`read_action`].
    action: toml::Value,
    location: RawLocation,
    safety: RawSafety,
    text: RawText,
    evidence: RawEvidence,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase", expecting = "\"safe\" or \"rebuild\"")]
enum RawTier {
    Safe,
    Rebuild,
}

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table such as `{ program = \"npm\", args = [...], partial = false }`"
)]
struct RawClean {
    program: String,
    args: Vec<String>,
    partial: bool,
}

/// Exactly one of the two must be given.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a table with `paths` or `ask`")]
struct RawLocation {
    paths: Option<Vec<String>>,
    ask: Option<RawAsk>,
}

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table such as `{ program = \"npm\", args = [...] }`"
)]
struct RawAsk {
    program: String,
    args: Vec<String>,
    subdir: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[safety]` table")]
struct RawSafety {
    #[serde(deserialize_with = "read_running")]
    running: Vec<String>,
    allow_git: Option<String>,
    precheck: Option<RawPrecheck>,
}

#[derive(Deserialize)]
#[serde(
    rename_all = "kebab-case",
    expecting = "the name of a precheck, such as \"uv-link-mode-not-symlink\""
)]
enum RawPrecheck {
    UvLinkModeNotSymlink,
    NoGoFuzzInputs,
    #[serde(rename = "pnpm-12.23-or-later")]
    Pnpm12_23OrLater,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[text]` table")]
struct RawText {
    name: String,
    recreated_by: String,
    cost: String,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "an `[evidence]` table")]
struct RawEvidence {
    source: String,
    verified: String,
}

/// Says how the list is written when it is something else, such as a single name.
pub(super) fn read_running<'de, D: Deserializer<'de>>(value: D) -> Result<Vec<String>, D::Error> {
    Vec::deserialize(value).map_err(|error| {
        let example = "`running` is a list, such as `running = [\"Safari.app\"]`";
        D::Error::custom(format!("{}; {example}", error.to_string().trim_end()))
    })
}

/// Reads the rule file found in `folder`, and refuses it unless every check passes.
pub fn parse(folder: &str, toml: &str) -> Result<Rule, RuleError> {
    let raw: RawRule = toml::from_str(toml)?;
    check_identity(folder, &raw.id)?;
    check_os(&raw.os)?;
    let location = read_location(raw.location)?;
    let action = read_action(raw.action)?;
    check_pairing(&location, &action)?;
    let safety = read_safety(raw.safety)?;
    check_tool_facts(&location, &action, safety.precheck)?;
    Ok(Rule {
        id: RuleId(raw.id),
        tier: convert_tier(raw.tier),
        location,
        action,
        safety,
        text: read_text(raw.text)?,
        evidence: read_evidence(raw.evidence)?,
    })
}

fn convert_tier(raw: RawTier) -> Tier {
    match raw {
        RawTier::Safe => Tier::Safe,
        RawTier::Rebuild => Tier::Rebuild,
    }
}

fn read_location(raw: RawLocation) -> Result<Location, RuleError> {
    match (raw.paths, raw.ask) {
        (Some(paths), None) => check_paths(paths),
        (None, Some(ask)) => read_ask(ask),
        (Some(_), Some(_)) | (None, None) => Err(refuse(
            "location",
            "needs exactly one of `location.paths` or `location.ask`",
        )),
    }
}

fn read_ask(raw: RawAsk) -> Result<Location, RuleError> {
    let fields = ["location.ask.program", "location.ask.args"];
    let command = check_command(fields, raw.program, raw.args, |tool| tool.ask)?;
    Ok(Location::Ask {
        command,
        subdir: raw.subdir,
    })
}

fn read_action(raw: toml::Value) -> Result<Action, RuleError> {
    if raw.as_str() == Some("trash") {
        return Ok(Action::Trash);
    }
    let command = match raw {
        toml::Value::Table(mut table) if table.len() == 1 => table.remove("command"),
        _ => None,
    };
    let Some(command) = command else {
        let reason = "must be either `action = \"trash\"` or an `action.command` table";
        return Err(refuse("action", reason));
    };
    // A value read this way has no line number left, so the message names the table.
    let clean: RawClean = command.try_into().map_err(|e: toml::de::Error| {
        refuse("action.command", format!("is wrong: {}", e.message()))
    })?;
    read_command_action(clean)
}

fn read_command_action(clean: RawClean) -> Result<Action, RuleError> {
    let fields = ["action.command.program", "action.command.args"];
    let command = check_command(fields, clean.program, clean.args, |tool| tool.clean)?;
    Ok(Action::Command {
        command,
        partial: clean.partial,
    })
}

fn read_safety(raw: RawSafety) -> Result<Safety, RuleError> {
    Ok(Safety {
        running: require_entries("safety.running", raw.running)?,
        allow_git: require_text_if_present("safety.allow_git", raw.allow_git)?,
        precheck: raw.precheck.map(|check| match check {
            RawPrecheck::UvLinkModeNotSymlink => Precheck::UvLinkModeNotSymlink,
            RawPrecheck::NoGoFuzzInputs => Precheck::NoGoFuzzInputs,
            RawPrecheck::Pnpm12_23OrLater => Precheck::Pnpm12_23OrLater,
        }),
    })
}

fn read_text(raw: RawText) -> Result<RuleText, RuleError> {
    Ok(RuleText {
        name: require_text("text.name", raw.name)?,
        recreated_by: require_text("text.recreated_by", raw.recreated_by)?,
        cost: require_text("text.cost", raw.cost)?,
        after: require_text_if_present("text.after", raw.after)?,
    })
}

fn read_evidence(raw: RawEvidence) -> Result<Evidence, RuleError> {
    check_source("evidence.source", &raw.source)?;
    Ok(Evidence {
        verified: read_verified("evidence.verified", raw.verified)?,
        source: raw.source,
    })
}

/// The rule files that the tests of this module and of `check` change.
#[cfg(test)]
pub(super) mod samples {
    use super::parse;

    /// A rule that moves a folder to the Trash. Each test changes one part of it.
    pub const TRASH: &str = r#"
id = "edge-cache"
os = "macos"
tier = "safe"
action = "trash"
location.paths = ["{user_caches}/Microsoft Edge"]

[safety]
running = ["Microsoft Edge.app"]

[text]
name = "Microsoft Edge cache"
recreated_by = "Edge refills it as you browse"
cost = "Pages load slower the first time"

[evidence]
source = "https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/FileSystemProgrammingGuide/FileSystemOverview/FileSystemOverview.html"
verified = "pending"
"#;

    /// A rule that asks a tool where its cache is and lets the tool clean it.
    pub const COMMAND: &str = r#"
id = "npm-cache"
os = "macos"
tier = "rebuild"
action.command = { program = "npm", args = ["cache", "clean", "--force"], partial = false }
location.ask = { program = "npm", args = ["config", "get", "cache"], subdir = "_cacache" }

[safety]
running = ["npm"]
allow_git = "npm keeps clones of git dependencies here"

[text]
name = "npm cache"
recreated_by = "npm downloads packages again"
cost = "The next install is slower"
after = "Nothing else to do"

[evidence]
source = "https://docs.npmjs.com/cli/v11/commands/npm-cache"
verified = "npm 11, macOS 27, 2026-12-26"
"#;

    pub fn changed(rule: &str, from: &str, to: &str) -> String {
        assert!(rule.contains(from), "the sample has no {from:?}");
        rule.replacen(from, to, 1)
    }

    /// Why the changed sample is refused.
    pub fn refusal(rule: &str, from: &str, to: &str) -> String {
        let folder = if rule == TRASH {
            "edge-cache"
        } else {
            "npm-cache"
        };
        match parse(folder, &changed(rule, from, to)) {
            Ok(_) => panic!("accepted after changing {from:?} to {to:?}"),
            Err(error) => error.to_string(),
        }
    }

    /// Every change must be refused with a message that names `field`.
    pub fn assert_refused(rule: &str, field: &str, changes: &[(&str, &str)]) {
        for (from, to) in changes {
            let message = refusal(rule, from, to);
            assert!(message.contains(field), "{to:?} gave: {message}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{OwnerCommand, Verified};
    use super::samples::{COMMAND, TRASH, assert_refused, changed, refusal};
    use super::*;

    fn owner(program: &str, args: &[&str]) -> OwnerCommand {
        OwnerCommand {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }

    #[test]
    fn reads_a_complete_rule() {
        let rule = parse("edge-cache", TRASH).unwrap();

        assert_eq!(rule.id, RuleId("edge-cache".to_owned()));
        assert_eq!(rule.tier, Tier::Safe);
        let paths = vec!["{user_caches}/Microsoft Edge".to_owned()];
        assert_eq!(rule.location, Location::Paths(paths));
        assert_eq!(rule.action, Action::Trash);
        assert_eq!(rule.safety.running, ["Microsoft Edge.app"]);
        assert_eq!(rule.safety.allow_git, None);
        assert_eq!(rule.safety.precheck, None);
        assert_eq!(rule.text.name, "Microsoft Edge cache");
        assert_eq!(rule.text.after, None);
        assert_eq!(rule.evidence.verified, Verified::Pending);
    }

    #[test]
    fn reads_a_command_rule() {
        let rule = parse("npm-cache", COMMAND).unwrap();

        let ask = Location::Ask {
            command: owner("npm", &["config", "get", "cache"]),
            subdir: Some("_cacache".to_owned()),
        };
        let clean = Action::Command {
            command: owner("npm", &["cache", "clean", "--force"]),
            partial: false,
        };
        assert_eq!(rule.tier, Tier::Rebuild);
        assert_eq!(rule.location, ask);
        assert_eq!(rule.action, clean);
        assert_eq!(rule.safety.precheck, None);
        assert!(rule.safety.allow_git.is_some());
        assert_eq!(rule.text.after.as_deref(), Some("Nothing else to do"));
        let tried = "npm 11, macOS 27, 2026-12-26".to_owned();
        assert_eq!(rule.evidence.verified, Verified::On(tried));
    }

    #[test]
    fn rejects_a_misspelled_field() {
        assert_refused(TRASH, "runing", &[("running", "runing")]);
        assert_refused(TRASH, "colour", &[("os =", "colour = 1\nos =")]);
        assert_refused(COMMAND, "subdirectory", &[("subdir", "subdirectory")]);
        assert_refused(COMMAND, "partail", &[("partial", "partail")]);
        assert_refused(COMMAND, "action.command", &[("partial", "partail")]);
        assert_refused(TRASH, "source", &[("source =", "# source =")]);
        assert_refused(TRASH, "colour", &[("cost =", "colour = 1\ncost =")]);
        assert_refused(TRASH, "colour", &[("source =", "colour = 1\nsource =")]);
        let location = "location.colour = 1\nlocation.paths";
        assert_refused(TRASH, "colour", &[("location.paths", location)]);
    }

    #[test]
    fn messages_name_no_rust_types() {
        let paths = "location.paths = [\"{user_caches}/Microsoft Edge\"]";
        let safety = "[safety]\nrunning = [\"Microsoft Edge.app\"]";
        let text = "[text]\nname = \"Microsoft Edge cache\"\nrecreated_by = \"Edge refills it as \
                    you browse\"\ncost = \"Pages load slower the first time\"";
        let cases = [
            (paths, "location = 1"),
            (paths, "location.ask = 1"),
            ("action = \"trash\"", "action.command = 1"),
            ("\"safe\"", "1"),
            (safety, "[[safety]]"),
            (text, ""),
        ];
        for (from, to) in cases {
            let message = refusal(TRASH, from, to);
            assert!(!message.contains("Raw"), "{to:?}: {message}");
        }
        for (table, top) in [(safety, "safety"), (text, "text")] {
            let without = changed(TRASH, table, "");
            let toml = changed(&without, "os =", &format!("{top} = 1\nos ="));
            let message = parse("edge-cache", &toml).unwrap_err().to_string();
            assert!(!message.contains("Raw"), "{top}: {message}");
        }
    }

    #[test]
    fn shows_how_to_write_the_running_list() {
        let message = refusal(TRASH, "[\"Microsoft Edge.app\"]", "\"Microsoft Edge.app\"");

        assert!(message.contains("running = [\"Safari.app\"]"), "{message}");
        assert!(message.contains("a sequence; `running`"), "{message}");
    }

    #[test]
    fn says_which_location_and_action_are_allowed() {
        let paths = "location.paths = [\"{user_caches}/Microsoft Edge\"]";
        let both = format!("{paths}\nlocation.ask = {{ program = \"npm\", args = [\"x\"] }}");
        for to in [both.as_str(), "location = {}"] {
            let message = refusal(TRASH, paths, to);
            assert!(
                message.contains("`location.paths` or `location.ask`"),
                "{message}"
            );
        }
        for word in ["delete", "command"] {
            let message = refusal(TRASH, "\"trash\"", &format!("\"{word}\""));
            assert!(message.contains("action = \"trash\""), "{message}");
            assert!(message.contains("action.command"), "{message}");
        }
    }
}
