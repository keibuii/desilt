//! The format of a rule file, and the checks a rule must pass to exist.
//!
//! `build.rs` compiles this file too, so that a bad rule fails the build. It may therefore use
//! nothing else from this crate.

use serde::Deserialize;

/// A tool that may report and clean its own cache, with the only arguments it may get.
#[derive(Debug, Clone, Copy)]
pub struct OwnerTool {
    pub program: &'static str,
    pub ask: &'static [&'static str],
    pub clean: &'static [&'static str],
}

/// Everything a rule can make this program execute. A rule file cannot extend it.
#[rustfmt::skip] // One line per tool, to read as a table.
pub const OWNER_TOOLS: [OwnerTool; 4] = [
    OwnerTool { program: "uv", ask: &["cache", "dir"], clean: &["cache", "clean"] },
    OwnerTool { program: "npm", ask: &["config", "get", "cache"], clean: &["cache", "clean", "--force"] },
    OwnerTool { program: "pip3", ask: &["cache", "dir"], clean: &["cache", "purge"] },
    OwnerTool { program: "pnpm", ask: &["store", "path"], clean: &["store", "prune"] },
];

/// What a `location.paths` entry may start with, and how many folders it must name after that
/// before the first `*`.
const PATH_ROOTS: [(&str, usize); 2] = [("{home}/", 2), ("{user_caches}/", 1)];

/// The name of a rule, which is also the name of its folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuleId(pub String);

/// What removing a cache costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// The application fills it again by itself.
    Safe,
    /// The user has to download or build something again.
    Rebuild,
}

/// A program and its fixed arguments, run without a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// Where the cache is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// Fixed patterns, each starting with `{home}/` or `{user_caches}/`.
    Paths(Vec<String>),
    /// The tool that owns the cache is asked for its folder.
    Ask {
        command: OwnerCommand,
        subdir: Option<String>,
    },
}

/// How the cache is cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Trash,
    /// The tool that owns the cache cleans it. `partial` when it keeps part of the folder.
    Command {
        command: OwnerCommand,
        partial: bool,
    },
}

/// A check written in code that must pass before a rule may clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precheck {
    UvLinkModeNotSymlink,
}

/// Whether removing the cache has been tried for real.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verified {
    Pending,
    /// The versions and date of the trial: `<app> <version>, macOS <version>, <YYYY-MM-DD>`.
    On(String),
}

/// What holds a rule back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Safety {
    /// `.app` bundle names or executable names that must not be running.
    pub running: Vec<String>,
    /// Why this cache may hold Git repositories and still be removed.
    pub allow_git: Option<String>,
    pub precheck: Option<Precheck>,
}

/// What the user reads about a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleText {
    pub name: String,
    pub recreated_by: String,
    pub cost: String,
    pub after: Option<String>,
}

/// Why the cache is safe to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The official document, as an `https://` address.
    pub source: String,
    pub verified: Verified,
}

/// One cleaning rule that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub tier: Tier,
    pub location: Location,
    pub action: Action,
    pub safety: Safety,
    pub text: RuleText,
    pub evidence: Evidence,
}

/// Why a rule file is refused.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// Bad TOML, or a field that is missing, unknown or of the wrong kind.
    #[error(transparent)]
    Format(#[from] toml::de::Error),
    #[error("`{field}` {reason}")]
    Invalid { field: &'static str, reason: String },
}

fn invalid(field: &'static str, reason: impl Into<String>) -> RuleError {
    let reason = reason.into();
    RuleError::Invalid { field, reason }
}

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
    Ok(Rule {
        id: RuleId(raw.id),
        tier: tier(raw.tier),
        location,
        action,
        safety: safety(raw.safety)?,
        text: text(raw.text)?,
        evidence: evidence(raw.evidence)?,
    })
}

fn check_identity(folder: &str, id: &str, os: &str) -> Result<(), RuleError> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if id.is_empty() || !id.chars().all(allowed) {
        return Err(invalid("id", "may only use a-z, 0-9 and `-`"));
    }
    if id != folder {
        let reason = format!("is \"{id}\" but must equal the folder name \"{folder}\"");
        return Err(invalid("id", reason));
    }
    if os != "macos" {
        return Err(invalid("os", "must be \"macos\""));
    }
    Ok(())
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

fn checked_paths(paths: Vec<String>) -> Result<Location, RuleError> {
    if paths.is_empty() {
        return Err(invalid("location.paths", "needs at least one path"));
    }
    paths.iter().try_for_each(|path| check_pattern(path))?;
    Ok(Location::Paths(paths))
}

/// Refuses a pattern that could match more than the folders of one application.
fn check_pattern(path: &str) -> Result<(), RuleError> {
    if path.strip_prefix("{home}/").is_some_and(is_in_caches) {
        let reason = format!("has {path:?}: use `{{user_caches}}` for `~/Library/Caches`");
        return Err(invalid("location.paths", reason));
    }
    let below_root = PATH_ROOTS
        .iter()
        .find_map(|(root, named)| Some((path.strip_prefix(root)?, *named)));
    let narrow = below_root.is_some_and(|(rest, named)| {
        let all_allowed = rest.split('/').all(is_pattern_part);
        all_allowed && rest.split('/').take(named).all(|part| part != "*")
    });
    if narrow {
        return Ok(());
    }
    let reason = format!(
        "has \"{path}\", but a path starts with `{{home}}/` or `{{user_caches}}/`, `*` is one whole \
         level after 2 folders under `{{home}}` or 1 under `{{user_caches}}`, and `**`, `.`, `..`, \
         `//`, a trailing `/` and other `{{...}}` are not allowed"
    );
    Err(invalid("location.paths", reason))
}

/// Whether a path below home is in `Library/Caches`, which macOS matches in any letter case.
fn is_in_caches(below_home: &str) -> bool {
    let mut parts = below_home.split('/');
    let mut next_is = |name| parts.next().is_some_and(|p| p.eq_ignore_ascii_case(name));
    next_is("Library") && next_is("Caches")
}

fn is_pattern_part(part: &str) -> bool {
    part == "*" || is_folder_name(part)
}

/// Whether `part` names exactly one folder, with nothing to expand.
fn is_folder_name(part: &str) -> bool {
    !matches!(part, "" | "." | "..") && !part.contains(['*', '{', '}'])
}

fn asked_location(raw: RawAsk) -> Result<Location, RuleError> {
    let fields = ["location.ask.program", "location.ask.args"];
    let command = owner_command(fields, raw.program, raw.args, |tool| tool.ask)?;
    let stays_inside = |subdir: &String| subdir.split('/').all(is_folder_name);
    if !raw.subdir.as_ref().is_none_or(stays_inside) {
        let reason = "must be a relative path like `_cacache`, without `*`, `..` or `{...}`";
        return Err(invalid("location.ask.subdir", reason));
    }
    Ok(Location::Ask {
        command,
        subdir: raw.subdir,
    })
}

/// Accepts only the arguments that `allowed` picks from the tool's entry in [`OWNER_TOOLS`].
/// `fields` names the program and the arguments, for the error message.
fn owner_command(
    fields: [&'static str; 2],
    program: String,
    args: Vec<String>,
    allowed: fn(&OwnerTool) -> &'static [&'static str],
) -> Result<OwnerCommand, RuleError> {
    let [program_field, args_field] = fields;
    let Some(tool) = OWNER_TOOLS.iter().find(|tool| tool.program == program) else {
        let programs = OWNER_TOOLS.map(|tool| tool.program).join(", ");
        let reason = format!("is \"{program}\", but only these may run: {programs}");
        return Err(invalid(program_field, reason));
    };
    let expected = allowed(tool);
    if args != expected {
        let reason = format!("is {args:?}, but for {program} it must be {expected:?}");
        return Err(invalid(args_field, reason));
    }
    Ok(OwnerCommand { program, args })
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
        let reason = "use `action = \"trash\"` or `action.command`";
        return Err(invalid("action", reason));
    };
    // A value read this way has no line number left, so the message names the table.
    let clean: RawClean = command.try_into().map_err(|e: toml::de::Error| {
        invalid("action.command", format!("is wrong: {}", e.message()))
    })?;
    let fields = ["action.command.program", "action.command.args"];
    let command = owner_command(fields, clean.program, clean.args, |tool| tool.clean)?;
    Ok(Action::Command {
        command,
        partial: clean.partial,
    })
}

/// The tool that reports a folder is the one that cleans it, and fixed paths go to the Trash.
fn check_pairing(location: &Location, action: &Action) -> Result<(), RuleError> {
    match (action, location) {
        (Action::Trash, Location::Paths(_)) => Ok(()),
        (Action::Trash, Location::Ask { .. }) => Err(invalid(
            "location.paths",
            "is required with `action = \"trash\"`, in place of `location.ask`",
        )),
        (Action::Command { .. }, Location::Paths(_)) => Err(invalid(
            "location.ask",
            "is required with `action.command`, in place of `location.paths`",
        )),
        (Action::Command { command, .. }, Location::Ask { command: ask, .. }) => {
            if command.program == ask.program {
                return Ok(());
            }
            let (cleans, asked) = (&command.program, &ask.program);
            let reason =
                format!("is {cleans:?} but must be {asked:?}, as in `location.ask.program`");
            Err(invalid("action.command.program", reason))
        }
    }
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
    let address = raw.source.strip_prefix("https://");
    if address.is_none_or(|rest| rest.trim().is_empty()) {
        let reason = "must be an official `https://` address";
        return Err(invalid("evidence.source", reason));
    }
    let verified = match raw.verified.as_str() {
        "pending" => Verified::Pending,
        trial if is_trial(trial) => Verified::On(raw.verified),
        _ => {
            let reason = "must be `pending`, or `<app> <version>, macOS <version>, <YYYY-MM-DD>` \
                          such as `Edge 143.0, macOS 27.3, 2026-12-26`";
            return Err(invalid("evidence.verified", reason));
        }
    };
    Ok(Evidence {
        source: raw.source,
        verified,
    })
}

/// Whether `text` reads `<app> <version>, macOS <version>, <YYYY-MM-DD>`.
fn is_trial(text: &str) -> bool {
    let parts: Vec<&str> = text.split(", ").collect();
    let [app, os, date] = parts[..] else {
        return false;
    };
    let has_digit = |word: &str| word.contains(|c: char| c.is_ascii_digit());
    let app_is_versioned = app
        .rsplit_once(' ')
        .is_some_and(|(name, version)| !name.trim().is_empty() && has_digit(version));
    let os_is_versioned = os
        .strip_prefix("macOS ")
        .is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()));
    app_is_versioned && os_is_versioned && is_date(date)
}

fn is_date(text: &str) -> bool {
    let number = |part: &str, length: usize| {
        let digits = part.len() == length && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse::<u32>().ok()).flatten()
    };
    let parts: Vec<&str> = text.split('-').collect();
    let [year, month, day] = parts[..] else {
        return false;
    };
    number(year, 4).is_some()
        && number(month, 2).is_some_and(|month| (1..=12).contains(&month))
        && number(day, 2).is_some_and(|day| (1..=31).contains(&day))
}

fn filled(field: &'static str, value: String) -> Result<String, RuleError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must not be empty or blank"));
    }
    Ok(value)
}

fn filled_if_present(
    field: &'static str,
    value: Option<String>,
) -> Result<Option<String>, RuleError> {
    value.map(|value| filled(field, value)).transpose()
}

fn filled_list(field: &'static str, values: Vec<String>) -> Result<Vec<String>, RuleError> {
    if values.is_empty() {
        return Err(invalid(field, "needs at least one entry"));
    }
    values.into_iter().map(|v| filled(field, v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rule that moves a folder to the Trash. Each test changes one part of it.
    const TRASH: &str = r#"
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
    const COMMAND: &str = r#"
id = "npm-cache"
os = "macos"
tier = "rebuild"
action.command = { program = "npm", args = ["cache", "clean", "--force"], partial = false }
location.ask = { program = "npm", args = ["config", "get", "cache"], subdir = "_cacache" }

[safety]
running = ["npm"]
allow_git = "npm keeps clones of git dependencies here"
precheck = "uv-link-mode-not-symlink"

[text]
name = "npm cache"
recreated_by = "npm downloads packages again"
cost = "The next install is slower"
after = "Nothing else to do"

[evidence]
source = "https://docs.npmjs.com/cli/v11/commands/npm-cache"
verified = "npm 11, macOS 27, 2026-12-26"
"#;

    fn changed(rule: &str, from: &str, to: &str) -> String {
        assert!(rule.contains(from), "the sample has no {from:?}");
        rule.replacen(from, to, 1)
    }

    /// Why the changed sample is refused.
    fn refusal(rule: &str, from: &str, to: &str) -> String {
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
    fn assert_refused(rule: &str, field: &str, changes: &[(&str, &str)]) {
        for (from, to) in changes {
            let message = refusal(rule, from, to);
            assert!(message.contains(field), "{to:?} gave: {message}");
        }
    }

    fn with_path(path: &str) -> String {
        changed(TRASH, "{user_caches}/Microsoft Edge", path)
    }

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
        assert_eq!(rule.safety.precheck, Some(Precheck::UvLinkModeNotSymlink));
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
    fn rejects_an_empty_source_or_running_list() {
        let source = "source = \"https://docs.npmjs.com/cli/v11/commands/npm-cache\"";
        let bad = [
            "source = \"\"",
            "source = \"https://\"",
            "source = \"http://docs.npmjs.com\"",
            "source = \"the npm manual\"",
        ];
        for to in bad {
            assert_refused(COMMAND, "evidence.source", &[(source, to)]);
        }
        let running = "running = [\"npm\"]";
        assert_refused(COMMAND, "safety.running", &[(running, "running = []")]);
        assert_refused(
            COMMAND,
            "safety.running",
            &[(running, "running = [\"npm\", \" \"]")],
        );
    }

    #[test]
    fn rejects_a_program_that_is_not_allowed() {
        let ask = ("ask = { program = \"npm\"", "ask = { program = \"rm\"");
        let clean = (
            "command = { program = \"npm\"",
            "command = { program = \"rm\"",
        );
        assert_refused(COMMAND, "location.ask.program", &[ask]);
        assert_refused(COMMAND, "action.command.program", &[clean]);
        assert!(refusal(COMMAND, ask.0, ask.1).contains("uv, npm, pip3, pnpm"));
    }

    fn command_rule(program: &str, ask: &str, clean: &str) -> String {
        let list = |words: &str| format!("{:?}", words.split(' ').collect::<Vec<_>>());
        let (ask, clean) = (list(ask), list(clean));
        // The ask arguments go first: `action.command` is the earlier line, so a second
        // replacement of the same text would otherwise land on it.
        let rule = changed(
            COMMAND,
            "program = \"npm\", args = [\"config\", \"get\", \"cache\"]",
            &format!("program = \"{program}\", args = {ask}"),
        );
        changed(
            &rule,
            "program = \"npm\", args = [\"cache\", \"clean\", \"--force\"]",
            &format!("program = \"{program}\", args = {clean}"),
        )
    }

    #[test]
    fn accepts_the_commands_of_every_tool() {
        let tools = [
            ("uv", "cache dir", "cache clean"),
            ("npm", "config get cache", "cache clean --force"),
            ("pip3", "cache dir", "cache purge"),
            ("pnpm", "store path", "store prune"),
        ];
        for (program, ask, clean) in tools {
            let rule = command_rule(program, ask, clean);
            assert!(parse("npm-cache", &rule).is_ok(), "{program}");
        }
        assert_eq!(OWNER_TOOLS.len(), tools.len());
    }

    #[test]
    fn rejects_arguments_that_are_not_allowed() {
        let (ask, clean) = ("config get cache", "cache clean --force");
        let cases = [
            ("npm", ask, "exec -- rm -rf x", "action.command.args"),
            ("npm", "exec -- rm -rf x", clean, "location.ask.args"),
            ("uv", "cache dir", "run x", "action.command.args"),
            ("uv", "run x", "cache clean", "location.ask.args"),
            ("npm", ask, "cache clean --force x", "action.command.args"),
            ("npm", "config get cache x", clean, "location.ask.args"),
            ("npm", ask, "cache clean", "action.command.args"),
            ("npm", "config get", clean, "location.ask.args"),
            ("npm", clean, clean, "location.ask.args"),
            ("npm", ask, ask, "action.command.args"),
            ("npm", clean, ask, "location.ask.args"),
        ];
        for (program, ask, clean, field) in cases {
            let outcome = parse("npm-cache", &command_rule(program, ask, clean));
            let message = outcome.expect_err(clean).to_string();
            assert!(message.contains(field), "{ask} / {clean}: {message}");
        }
    }

    #[test]
    fn shows_the_arguments_that_are_allowed() {
        let clean = refusal(COMMAND, "\"--force\"", "\"--force\", \"x\"");
        assert!(
            clean.contains("[\"cache\", \"clean\", \"--force\"]"),
            "{clean}"
        );
        let ask = refusal(COMMAND, "\"get\", ", "");
        assert!(ask.contains("[\"config\", \"get\", \"cache\"]"), "{ask}");
    }

    #[test]
    fn rejects_an_action_that_does_not_fit_the_location() {
        let npm_ask = "program = \"npm\", args = [\"config\", \"get\", \"cache\"]";
        let other_tool = (npm_ask, "program = \"pnpm\", args = [\"store\", \"path\"]");
        assert_refused(COMMAND, "action.command.program", &[other_tool]);

        let command = "action.command = { program = \"npm\", args = [\"cache\", \"clean\", \"--force\"], \
                       partial = true }";
        assert_refused(TRASH, "location.ask", &[("action = \"trash\"", command)]);

        let ask = format!("location.ask = {{ {npm_ask} }}");
        let paths = "location.paths = [\"{user_caches}/Microsoft Edge\"]";
        assert_refused(TRASH, "location.paths", &[(paths, &ask)]);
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

    const WIDE_PATTERNS: &[&str] = &[
        "{home}/**",
        "{home}/*",
        "/tmp/x",
        "{user_caches}",
        "{user_caches}/",
        "{user_caches}/a*",
        "{user_caches}/*/cache",
        "{user_caches}/a/**",
        "{home}/a/../..",
        "{home}/..",
        "{home}/.",
        "{user_caches}/a//b",
        "{user_caches}/a/",
        "{user_caches}/{home}",
        "{user_caches}/a}",
        "{downloads}/a",
        "~/Library/Caches/a",
        "{home}a",
        "{home}/.cache/*",
        "{home}/Library/*",
        "{home}/Library/*/x",
        "{home}/Library/Caches",
        "{home}/Library/Caches/*",
        "{home}/Library/Caches/Firefox",
        "{home}/library/caches/Firefox",
        "{home}/LIBRARY/CACHES/a/*",
    ];

    #[test]
    fn rejects_wide_patterns() {
        for path in WIDE_PATTERNS {
            let outcome = parse("edge-cache", &with_path(path));
            let message = outcome.expect_err(path).to_string();
            assert!(message.contains("location.paths"), "{path}: {message}");
        }
        let empty = ("[\"{user_caches}/Microsoft Edge\"]", "[]");
        assert_refused(TRASH, "location.paths", &[empty]);
    }

    #[test]
    fn says_to_use_user_caches_for_the_caches_folder() {
        for path in ["{home}/Library/Caches/Firefox", "{home}/library/CACHES"] {
            let message = refusal(TRASH, "{user_caches}/Microsoft Edge", path);
            assert!(message.contains("use `{user_caches}`"), "{path}: {message}");
        }
    }

    #[test]
    fn accepts_patterns_below_a_named_folder() {
        let narrow = [
            "{user_caches}/Firefox/Profiles/*/cache2",
            "{home}/.cargo/registry/cache",
            "{home}/.cargo/registry/*",
            "{home}/Library/CachesOfMine",
        ];
        for path in narrow {
            let rule = parse("edge-cache", &with_path(path)).unwrap();
            assert_eq!(rule.location, Location::Paths(vec![path.to_owned()]));
        }
    }

    #[test]
    fn rejects_a_subdir_that_leaves_the_folder() {
        for subdir in [
            "", "/tmp", "..", "a/../..", ".", "a/", "a//b", "*", "{home}",
        ] {
            let to = format!("subdir = \"{subdir}\"");
            assert_refused(
                COMMAND,
                "location.ask.subdir",
                &[("subdir = \"_cacache\"", &to)],
            );
        }
    }

    #[test]
    fn rejects_blank_values() {
        let cases = [
            ("text.name", "name = \"npm cache\"", "name = \" \""),
            (
                "text.recreated_by",
                "\"npm downloads packages again\"",
                "\"\"",
            ),
            ("text.cost", "\"The next install is slower\"", "\"\""),
            ("text.after", "\"Nothing else to do\"", "\"\""),
            (
                "evidence.verified",
                "\"npm 11, macOS 27, 2026-12-26\"",
                "\" \"",
            ),
            (
                "safety.allow_git",
                "\"npm keeps clones of git dependencies here\"",
                "\"\"",
            ),
            ("location.ask.args", "\"get\"", "\"\""),
            ("action.command.args", "\"--force\"", "\" \""),
            (
                "action.command.args",
                "[\"cache\", \"clean\", \"--force\"]",
                "[]",
            ),
        ];
        for (field, from, to) in cases {
            assert_refused(COMMAND, field, &[(from, to)]);
        }
    }

    fn with_verified(text: &str) -> String {
        changed(TRASH, "\"pending\"", &format!("\"{text}\""))
    }

    #[test]
    fn accepts_a_trial_with_versions_and_a_date() {
        for text in [
            "Edge 143.0, macOS 27.3, 2026-12-26",
            "Microsoft Edge 143, macOS 27, 2027-01-31",
        ] {
            let rule = parse("edge-cache", &with_verified(text)).unwrap();
            assert_eq!(rule.evidence.verified, Verified::On(text.to_owned()));
        }
    }

    #[test]
    fn rejects_a_vague_verified_text() {
        let bad = [
            "Pending",
            "pending ",
            "todo",
            "tested",
            "not yet",
            "Edge 143.0, macOS 27.3",
            "Edge 143.0, macOS 27.3, today",
            "Edge, macOS 27.3, 2026-12-26",
            "143.0, macOS 27.3, 2026-12-26",
            "Edge 143.0, 27.3, 2026-12-26",
            "Edge 143.0, macOS Tahoe, 2026-12-26",
            "Edge 143.0, macOS 27.3, 2026-13-01",
            "Edge 143.0, macOS 27.3, 2026-00-01",
            "Edge 143.0, macOS 27.3, 2026-12-32",
            "Edge 143.0, macOS 27.3, 2026-12-00",
            "Edge 143.0, macOS 27.3, 26-12-2026",
            "Edge 143.0, macOS 27.3, 2026-1-05",
            "Edge 143.0, macOS 27.3, +026-12-26",
            "Edge 143.0, macOS 27.3, 2026-12-26, ok",
        ];
        for text in bad {
            let outcome = parse("edge-cache", &with_verified(text));
            let message = outcome.expect_err(text).to_string();
            assert!(message.contains("evidence.verified"), "{text}: {message}");
        }
    }

    #[test]
    fn rejects_a_folder_name_that_differs_from_the_id() {
        let message = parse("edge", TRASH).unwrap_err().to_string();

        assert!(message.contains("`id`"), "{message}");
        assert!(message.contains("edge-cache"), "{message}");
    }

    #[test]
    fn rejects_an_id_or_os_that_is_not_allowed() {
        for id in ["", "Edge", "edge_cache", "edge cache"] {
            let toml = changed(TRASH, "id = \"edge-cache\"", &format!("id = \"{id}\""));
            let message = parse(id, &toml).expect_err(id).to_string();
            assert!(message.contains("`id`"), "{id:?}: {message}");
        }
        assert_refused(TRASH, "`os`", &[("\"macos\"", "\"linux\"")]);
        assert_refused(TRASH, "rebuild", &[("\"safe\"", "\"risky\"")]);
    }
}
