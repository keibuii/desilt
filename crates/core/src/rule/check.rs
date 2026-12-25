//! The checks on the single values of a rule, and why one is refused.

use super::types::{Action, Location, OWNER_TOOLS, OwnerCommand, OwnerTool, Precheck, Verified};

/// What a `location.paths` entry may start with, and how many folders it must name after that
/// before the first `*`.
const PATH_ROOTS: [(&str, usize); 2] = [("{home}/", 2), ("{user_caches}/", 1)];

/// Why a rule file is refused.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// Bad TOML, or a field that is missing, unknown or of the wrong kind.
    #[error(transparent)]
    Format(#[from] toml::de::Error),
    #[error("`{field}` {reason}")]
    Invalid { field: &'static str, reason: String },
}

pub(super) fn invalid(field: &'static str, reason: impl Into<String>) -> RuleError {
    let reason = reason.into();
    RuleError::Invalid { field, reason }
}

pub(super) fn check_identity(folder: &str, id: &str, os: &str) -> Result<(), RuleError> {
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

pub(super) fn checked_paths(paths: Vec<String>) -> Result<Location, RuleError> {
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
    // macOS folds some other letters into ASCII ones, such as the long s in `Cache\u{17f}`.
    if !path.is_ascii() {
        let reason = format!("has {path:?}, but a path may only use ASCII characters");
        return Err(invalid("location.paths", reason));
    }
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
        "has \"{path}\", but a path must start with `{{home}}/` or `{{user_caches}}/`. `*` may \
         stand for one whole folder level, after two named folders under `{{home}}` or one under \
         `{{user_caches}}`. `**`, `.`, `..`, empty parts, a trailing `/` and other `{{...}}` \
         placeholders are not allowed"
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

pub(super) fn check_subdir(subdir: Option<&str>) -> Result<(), RuleError> {
    if subdir.is_some_and(|subdir| !subdir.is_ascii()) {
        let reason = "may only use ASCII characters";
        return Err(invalid("location.ask.subdir", reason));
    }
    let stays_inside = |subdir: &str| subdir.split('/').all(is_folder_name);
    if subdir.is_none_or(stays_inside) {
        return Ok(());
    }
    let reason = "must be a relative path such as `_cacache`, without `*`, `.`, `..`, \
                  empty parts, a trailing `/` or `{...}`";
    Err(invalid("location.ask.subdir", reason))
}

/// Accepts only the arguments that `allowed` picks from the tool's entry in [`OWNER_TOOLS`].
/// `fields` names the program and the arguments, for the error message.
pub(super) fn owner_command(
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

/// The tool that reports a folder is the one that cleans it, and fixed paths go to the Trash.
pub(super) fn check_pairing(location: &Location, action: &Action) -> Result<(), RuleError> {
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

/// A rule declares exactly the precheck of the tool it names, and a trash rule none.
pub(super) fn check_precheck(
    location: &Location,
    declared: Option<Precheck>,
) -> Result<(), RuleError> {
    let required = match location {
        Location::Paths(_) => None,
        Location::Ask { command, .. } => OWNER_TOOLS
            .iter()
            .find(|tool| tool.program == command.program)
            .and_then(|tool| tool.precheck),
    };
    if declared == required {
        return Ok(());
    }
    let reason = match required {
        Some(check) => format!(
            "is required for this tool: add `precheck = \"{}\"`",
            precheck_name(check)
        ),
        None => "must be removed: this rule's way of cleaning has no precheck".to_owned(),
    };
    Err(invalid("safety.precheck", reason))
}

/// How a rule file spells a precheck.
fn precheck_name(check: Precheck) -> &'static str {
    match check {
        Precheck::UvLinkModeNotSymlink => "uv-link-mode-not-symlink",
    }
}

pub(super) fn check_source(source: &str) -> Result<(), RuleError> {
    let address = source.strip_prefix("https://");
    if address.is_none_or(|rest| rest.trim().is_empty()) {
        let reason = "must be the `https://` address of an official document";
        return Err(invalid("evidence.source", reason));
    }
    Ok(())
}

pub(super) fn verified(text: String) -> Result<Verified, RuleError> {
    match text.as_str() {
        "pending" => Ok(Verified::Pending),
        trial if is_trial(trial) => Ok(Verified::On(text)),
        _ => {
            let reason = "must be `pending`, or `<app> <version>, macOS <version>, <YYYY-MM-DD>` \
                          such as `Edge 143.0, macOS 27.3, 2026-12-26`";
            Err(invalid("evidence.verified", reason))
        }
    }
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

pub(super) fn filled(field: &'static str, value: String) -> Result<String, RuleError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must not be empty or blank"));
    }
    Ok(value)
}

pub(super) fn filled_if_present(
    field: &'static str,
    value: Option<String>,
) -> Result<Option<String>, RuleError> {
    value.map(|value| filled(field, value)).transpose()
}

pub(super) fn filled_list(
    field: &'static str,
    values: Vec<String>,
) -> Result<Vec<String>, RuleError> {
    if values.is_empty() {
        return Err(invalid(field, "needs at least one entry"));
    }
    values.into_iter().map(|v| filled(field, v)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::file::parse;
    use super::super::file::samples::{COMMAND, TRASH, assert_refused, changed, refusal};
    use super::super::types::{Location, OWNER_TOOLS, Precheck, Verified};

    fn with_path(path: &str) -> String {
        changed(TRASH, "{user_caches}/Microsoft Edge", path)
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

    const UV_PRECHECK: &str = "precheck = \"uv-link-mode-not-symlink\"\n";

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
        let rule = changed(
            &rule,
            "program = \"npm\", args = [\"cache\", \"clean\", \"--force\"]",
            &format!("program = \"{program}\", args = {clean}"),
        );
        match program {
            "uv" => changed(&rule, "[safety]\n", &format!("[safety]\n{UV_PRECHECK}")),
            _ => rule,
        }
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
    fn a_command_rule_declares_the_precheck_of_its_tool() {
        let uv = command_rule("uv", "cache dir", "cache clean");
        let rule = parse("npm-cache", &uv).unwrap();
        assert_eq!(rule.safety.precheck, Some(Precheck::UvLinkModeNotSymlink));

        let without = changed(&uv, UV_PRECHECK, "");
        let message = parse("npm-cache", &without).unwrap_err().to_string();
        assert!(message.contains("safety.precheck"), "{message}");
        let line = "add `precheck = \"uv-link-mode-not-symlink\"`";
        assert!(message.contains(line), "{message}");

        for (program, ask, clean) in [
            ("npm", "config get cache", "cache clean --force"),
            ("pip3", "cache dir", "cache purge"),
            ("pnpm", "store path", "store prune"),
        ] {
            let rule = command_rule(program, ask, clean);
            let with = changed(&rule, "[safety]\n", &format!("[safety]\n{UV_PRECHECK}"));
            let message = parse("npm-cache", &with).expect_err(program).to_string();
            assert!(message.contains("safety.precheck"), "{program}: {message}");
        }
    }

    #[test]
    fn a_trash_rule_declares_no_precheck() {
        let with = format!("[safety]\n{UV_PRECHECK}");
        assert_refused(TRASH, "safety.precheck", &[("[safety]\n", &with)]);
    }

    #[test]
    fn rejects_a_path_that_is_not_ascii() {
        for path in [
            "{home}/Library/Cache\u{17f}/*",
            "{home}/Library/Cache\u{17f}/Firefox",
            "{user_caches}/Caf\u{e9}",
        ] {
            let message = refusal(TRASH, "{user_caches}/Microsoft Edge", path);
            assert!(message.contains("location.paths"), "{path}: {message}");
            assert!(message.contains("ASCII"), "{path}: {message}");
        }
        let subdir = ("subdir = \"_cacache\"", "subdir = \"_cach\u{e9}\"");
        assert_refused(COMMAND, "location.ask.subdir", &[subdir]);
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
