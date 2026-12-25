//! The format of a rule file, and the checks a rule must pass to exist.
//!
//! `build.rs` compiles this file too, so that a bad rule fails the build. It may therefore use
//! nothing else from this crate.

use serde::Deserialize;

/// The only programs a rule may run. A rule file cannot extend this list.
pub const ALLOWED_PROGRAMS: [&str; 4] = ["uv", "npm", "pip3", "pnpm"];

/// What a `location.paths` entry may start with.
const PATH_ROOTS: [&str; 2] = ["{home}/", "{user_caches}/"];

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
    /// The versions and date of the trial.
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
    for path in &paths {
        check_pattern(path)?;
    }
    Ok(Location::Paths(paths))
}

/// Refuses a pattern that could match more than the folders of one application.
fn check_pattern(path: &str) -> Result<(), RuleError> {
    let below_root = PATH_ROOTS.iter().find_map(|root| path.strip_prefix(root));
    let narrow = below_root.is_some_and(|rest| {
        let mut parts = rest.split('/');
        let first_is_named = parts.next().is_some_and(|p| p != "*" && is_pattern_part(p));
        first_is_named && parts.all(is_pattern_part)
    });
    if narrow {
        return Ok(());
    }
    let reason = format!(
        "has \"{path}\", but a path must start with `{{home}}/` or `{{user_caches}}/`, then name \
         a folder. After that, `*` may stand for one whole folder level. `**`, `.`, `..`, empty \
         parts, a trailing `/` and other `{{...}}` placeholders are not allowed"
    );
    Err(invalid("location.paths", reason))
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
    let command = owner_command(fields, raw.program, raw.args)?;
    let stays_inside = |subdir: &String| subdir.split('/').all(is_folder_name);
    if !raw.subdir.as_ref().is_none_or(stays_inside) {
        let reason = "must be a relative path such as `_cacache`, without `*`, `.`, `..`, \
                      empty parts, a trailing `/` or `{...}`";
        return Err(invalid("location.ask.subdir", reason));
    }
    Ok(Location::Ask {
        command,
        subdir: raw.subdir,
    })
}

/// `fields` names the program and the arguments, for the error message.
fn owner_command(
    fields: [&'static str; 2],
    program: String,
    args: Vec<String>,
) -> Result<OwnerCommand, RuleError> {
    let [program_field, args_field] = fields;
    if !ALLOWED_PROGRAMS.contains(&program.as_str()) {
        let allowed = ALLOWED_PROGRAMS.join(", ");
        let reason = format!("is \"{program}\", but only these may run: {allowed}");
        return Err(invalid(program_field, reason));
    }
    let args = filled_list(args_field, args)?;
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
        let reason = "must be either `action = \"trash\"` or an `action.command` table";
        return Err(invalid("action", reason));
    };
    // A value read this way has no line number left, so the message names the table.
    let clean = command.try_into().map_err(|e: toml::de::Error| {
        invalid("action.command", format!("is wrong: {}", e.message()))
    })?;
    command_action(clean)
}

fn command_action(clean: RawClean) -> Result<Action, RuleError> {
    let fields = ["action.command.program", "action.command.args"];
    let command = owner_command(fields, clean.program, clean.args)?;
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
            same_program(&command.program, &ask.program)
        }
    }
}

fn same_program(cleans: &str, asked: &str) -> Result<(), RuleError> {
    if cleans == asked {
        return Ok(());
    }
    let reason = format!("is \"{cleans}\" but must be \"{asked}\", as in `location.ask.program`");
    Err(invalid("action.command.program", reason))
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
        let reason = "must be the `https://` address of an official document";
        return Err(invalid("evidence.source", reason));
    }
    let verified = match filled("evidence.verified", raw.verified)? {
        pending if pending == "pending" => Verified::Pending,
        tried => Verified::On(tried),
    };
    Ok(Evidence {
        source: raw.source,
        verified,
    })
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

    #[test]
    fn rejects_an_action_that_does_not_fit_the_location() {
        let other_tool = ("ask = { program = \"npm\"", "ask = { program = \"pnpm\"");
        assert_refused(COMMAND, "action.command.program", &[other_tool]);

        let command = "action.command = { program = \"npm\", args = [\"prune\"], partial = true }";
        assert_refused(TRASH, "location.ask", &[("action = \"trash\"", command)]);

        let ask = "location.ask = { program = \"npm\", args = [\"root\"] }";
        let paths = "location.paths = [\"{user_caches}/Microsoft Edge\"]";
        assert_refused(TRASH, "location.paths", &[(paths, ask)]);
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

    #[test]
    fn rejects_wide_patterns() {
        let wide = [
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
        ];
        for path in wide {
            let outcome = parse("edge-cache", &with_path(path));
            let message = outcome.expect_err(path).to_string();
            assert!(message.contains("location.paths"), "{path}: {message}");
        }
        let empty = ("[\"{user_caches}/Microsoft Edge\"]", "[]");
        assert_refused(TRASH, "location.paths", &[empty]);
    }

    #[test]
    fn accepts_patterns_below_a_named_folder() {
        let narrow = [
            "{user_caches}/Firefox/Profiles/*/cache2",
            "{home}/.cargo/registry/cache",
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
