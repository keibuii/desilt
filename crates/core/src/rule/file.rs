//! The format of a rule file.
//!
//! `build.rs` compiles this file and its siblings `check`, `pattern` and `types` too, so that a bad rule fails the build.
//! They may therefore use each other, through `super`, and nothing else from this crate.

use serde::Deserialize;

use super::check::{
    RuleError, check_identity, check_pairing, check_source, check_tool_facts, filled,
    filled_if_present, filled_list, invalid, owner_command, verified,
};
use super::pattern::checked_paths;
use super::types::{Action, Evidence, Location, Precheck, Rule, RuleId, RuleText, Safety, Tier};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    os: String,
    tier: RawTier,
    /// `"trash"` or an `action.command` table, told apart in [`action`].
    action: toml::Value,
    location: RawLocation,
    safety: RawSafety,
    text: RawText,
    evidence: RawEvidence,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum RawTier {
    Safe,
    Rebuild,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClean {
    program: String,
    args: Vec<String>,
    partial: bool,
}

/// Exactly one of the two must be given.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocation {
    paths: Option<Vec<String>>,
    ask: Option<RawAsk>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAsk {
    program: String,
    args: Vec<String>,
    subdir: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSafety {
    running: Vec<String>,
    allow_git: Option<String>,
    precheck: Option<RawPrecheck>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawPrecheck {
    UvLinkModeNotSymlink,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawText {
    name: String,
    recreated_by: String,
    cost: String,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEvidence {
    source: String,
    verified: String,
}

/// Reads the rule file found in `folder`, and refuses it unless every check passes.
pub fn parse(folder: &str, toml: &str) -> Result<Rule, RuleError> {
    let raw: RawRule = toml::from_str(toml)?;
    check_identity(folder, &raw.id, &raw.os)?;
    let location = location(raw.location)?;
    let action = action(raw.action)?;
    check_pairing(&location, &action)?;
    let safety = safety(raw.safety)?;
    check_tool_facts(&location, &action, safety.precheck)?;
    Ok(Rule {
        id: RuleId(raw.id),
        tier: tier(raw.tier),
        location,
        action,
        safety,
        text: text(raw.text)?,
        evidence: evidence(raw.evidence)?,
    })
}

fn tier(raw: RawTier) -> Tier {
    match raw {
        RawTier::Safe => Tier::Safe,
        RawTier::Rebuild => Tier::Rebuild,
    }
}

fn location(raw: RawLocation) -> Result<Location, RuleError> {
    match (raw.paths, raw.ask) {
        (Some(paths), None) => checked_paths(paths),
        (None, Some(ask)) => asked_location(ask),
        (Some(_), Some(_)) | (None, None) => Err(invalid(
            "location",
            "needs exactly one of `location.paths` or `location.ask`",
        )),
    }
}

fn asked_location(raw: RawAsk) -> Result<Location, RuleError> {
    let fields = ["location.ask.program", "location.ask.args"];
    let command = owner_command(fields, raw.program, raw.args, |tool| tool.ask)?;
    Ok(Location::Ask {
        command,
        subdir: raw.subdir,
    })
}

fn action(raw: toml::Value) -> Result<Action, RuleError> {
    if raw.as_str() == Some("trash") {
        return Ok(Action::Trash);
    }
    let command = match raw {
        toml::Value::Table(mut table) if table.len() == 1 => table.remove("command"),
        _ => None,
    };
    let Some(command) = command else {
        let reason = "must be either `action = \"trash\"` or an `action.command` table";
        return Err(invalid("action", reason));
    };
    // A value read this way has no line number left, so the message names the table.
    let clean: RawClean = command.try_into().map_err(|e: toml::de::Error| {
        invalid("action.command", format!("is wrong: {}", e.message()))
    })?;
    command_action(clean)
}

fn command_action(clean: RawClean) -> Result<Action, RuleError> {
    let fields = ["action.command.program", "action.command.args"];
    let command = owner_command(fields, clean.program, clean.args, |tool| tool.clean)?;
    Ok(Action::Command {
        command,
        partial: clean.partial,
    })
}

fn safety(raw: RawSafety) -> Result<Safety, RuleError> {
    Ok(Safety {
        running: filled_list("safety.running", raw.running)?,
        allow_git: filled_if_present("safety.allow_git", raw.allow_git)?,
        precheck: raw.precheck.map(|check| match check {
            RawPrecheck::UvLinkModeNotSymlink => Precheck::UvLinkModeNotSymlink,
        }),
    })
}

fn text(raw: RawText) -> Result<RuleText, RuleError> {
    Ok(RuleText {
        name: filled("text.name", raw.name)?,
        recreated_by: filled("text.recreated_by", raw.recreated_by)?,
        cost: filled("text.cost", raw.cost)?,
        after: filled_if_present("text.after", raw.after)?,
    })
}

fn evidence(raw: RawEvidence) -> Result<Evidence, RuleError> {
    check_source(&raw.source)?;
    Ok(Evidence {
        verified: verified(raw.verified)?,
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
    use super::samples::{COMMAND, TRASH, assert_refused, refusal};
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
