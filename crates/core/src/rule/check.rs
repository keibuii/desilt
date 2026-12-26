//! The checks on the single values of a rule, and why one is refused.

use super::types::{Action, Location, OWNER_TOOLS, OwnerCommand, OwnerTool, Precheck, Verified};

/// Why a rule file is refused.
#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    /// Bad TOML, or a field that is missing, unknown or of the wrong kind.
    #[error(transparent)]
    Format(#[from] toml::de::Error),
    #[error("`{field}` {reason}")]
    Invalid { field: &'static str, reason: String },
}

pub(super) fn refuse(field: &'static str, reason: impl Into<String>) -> RuleError {
    let reason = reason.into();
    RuleError::Invalid { field, reason }
}

pub(super) fn check_identity(folder: &str, id: &str) -> Result<(), RuleError> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if id.is_empty() || !id.chars().all(allowed) {
        let reason = format!("may only use a-z, 0-9 and `-`, not {id:?}");
        return Err(refuse("id", reason));
    }
    if id != folder {
        let reason = format!("is {id:?} but must equal the folder name {folder:?}");
        return Err(refuse("id", reason));
    }
    Ok(())
}

pub(super) fn check_os(os: &str) -> Result<(), RuleError> {
    if os != "macos" {
        return Err(refuse("os", "must be \"macos\""));
    }
    Ok(())
}

/// Every entry of [`OWNER_TOOLS`] for `program`, at least one.
fn find_tools(field: &'static str, program: &str) -> Result<Vec<OwnerTool>, RuleError> {
    let entries = OWNER_TOOLS.into_iter();
    let found: Vec<OwnerTool> = entries.filter(|tool| tool.program == program).collect();
    if !found.is_empty() {
        return Ok(found);
    }
    let reason = format!(
        "is {program:?}, but only these may run: {}. A new tool has to be added to \
         `OWNER_TOOLS` in code",
        program_names()
    );
    Err(refuse(field, reason))
}

/// Each program of [`OWNER_TOOLS`] once, in the order of the table.
fn program_names() -> String {
    let mut names: Vec<&str> = Vec::new();
    for tool in OWNER_TOOLS {
        if !names.contains(&tool.program) {
            names.push(tool.program);
        }
    }
    names.join(", ")
}

/// Accepts only arguments that `allowed` picks from one of the program's entries in
/// [`OWNER_TOOLS`]. `fields` names the program and the arguments, for the error message.
pub(super) fn check_command(
    fields: [&'static str; 2],
    program: String,
    args: Vec<String>,
    allowed: fn(&OwnerTool) -> &'static [&'static str],
) -> Result<OwnerCommand, RuleError> {
    let [program_field, args_field] = fields;
    let entries = find_tools(program_field, &program)?;
    if !entries.iter().any(|tool| args == allowed(tool)) {
        let expected: Vec<String> = entries
            .iter()
            .map(|tool| format!("{:?}", allowed(tool)))
            .collect();
        let expected = expected.join(" or ");
        let reason = format!("is {args:?}, but for {program} it must be {expected}");
        return Err(refuse(args_field, reason));
    }
    Ok(OwnerCommand { program, args })
}

/// The entry that has both the arguments that ask and those that clean. Each was found in some
/// entry of the program, which does not say that they are the same one.
fn matched_tool(ask: &OwnerCommand, clean: &OwnerCommand) -> Result<OwnerTool, RuleError> {
    let entries = find_tools("location.ask.program", &ask.program)?;
    let mut matching = entries.iter();
    if let Some(tool) = matching.find(|tool| ask.args == tool.ask && clean.args == tool.clean) {
        return Ok(*tool);
    }
    let pairs: Vec<String> = entries
        .iter()
        .map(|tool| format!("{:?} with {:?}", tool.ask, tool.clean))
        .collect();
    let reason = format!(
        "is {:?}, which does not belong with `location.ask.args` {:?}; for {} these go \
         together: {}",
        clean.args,
        ask.args,
        ask.program,
        pairs.join(", or ")
    );
    Err(refuse("action.command.args", reason))
}

/// The tool that reports a folder is the one that cleans it, and fixed paths go to the Trash.
pub(super) fn check_pairing(location: &Location, action: &Action) -> Result<(), RuleError> {
    match (action, location) {
        (Action::Trash, Location::Paths(_)) => Ok(()),
        (Action::Trash, Location::Ask { .. }) => Err(refuse(
            "location.paths",
            "is required with `action = \"trash\"`, in place of `location.ask`",
        )),
        (Action::Command { .. }, Location::Paths(_)) => Err(refuse(
            "location.ask",
            "is required with `action.command`, in place of `location.paths`",
        )),
        (Action::Command { command, .. }, Location::Ask { command: ask, .. }) => {
            check_same_program(&command.program, &ask.program)
        }
    }
}

fn check_same_program(cleans: &str, asked: &str) -> Result<(), RuleError> {
    if cleans == asked {
        return Ok(());
    }
    let reason = format!("is {cleans:?} but must be {asked:?}, as in `location.ask.program`");
    Err(refuse("action.command.program", reason))
}

/// A command rule states exactly what its tool needs, and a trash rule names no precheck.
pub(super) fn check_tool_facts(
    location: &Location,
    action: &Action,
    precheck: Option<Precheck>,
) -> Result<(), RuleError> {
    match (location, action) {
        (
            Location::Ask { command, subdir },
            Action::Command {
                command: clean,
                partial,
            },
        ) => {
            let tool = matched_tool(command, clean)?;
            check_precheck(tool.precheck, precheck)?;
            check_subdir(tool.subdir, subdir.as_deref())?;
            check_partial(tool.partial, *partial)
        }
        (Location::Paths(_), _) | (Location::Ask { .. }, Action::Trash) => {
            check_precheck(None, precheck)
        }
    }
}

fn check_precheck(required: Option<Precheck>, declared: Option<Precheck>) -> Result<(), RuleError> {
    if declared == required {
        return Ok(());
    }
    let reason = match required {
        Some(check) => format!(
            "is required for this command: add `precheck = \"{}\"`",
            spell_precheck(check)
        ),
        None => "must be removed: this rule's way of cleaning has no precheck".to_owned(),
    };
    Err(refuse("safety.precheck", reason))
}

fn check_subdir(required: Option<&str>, declared: Option<&str>) -> Result<(), RuleError> {
    if declared == required {
        return Ok(());
    }
    let reason = match required {
        Some(name) => format!("is required for this command: add `subdir = {name:?}`"),
        None => "must be removed: this tool's whole cache folder is cleaned".to_owned(),
    };
    Err(refuse("location.ask.subdir", reason))
}

fn check_partial(required: bool, declared: bool) -> Result<(), RuleError> {
    if declared == required {
        return Ok(());
    }
    let reason = format!("must be `partial = {required}` for this command");
    Err(refuse("action.command.partial", reason))
}

/// How a rule file spells a precheck.
fn spell_precheck(check: Precheck) -> &'static str {
    match check {
        Precheck::UvLinkModeNotSymlink => "uv-link-mode-not-symlink",
        Precheck::NoGoFuzzInputs => "no-go-fuzz-inputs",
        Precheck::Pnpm12_23OrLater => "pnpm-12.23-or-later",
    }
}

pub(super) fn check_source(field: &'static str, source: &str) -> Result<(), RuleError> {
    let address = source.strip_prefix("https://");
    if !is_printable(source) || address.is_none_or(|rest| rest.trim().is_empty()) {
        let reason =
            format!("must be the `https://` address of an official document, not {source:?}");
        return Err(refuse(field, reason));
    }
    Ok(())
}

pub(super) fn read_verified(field: &'static str, text: String) -> Result<Verified, RuleError> {
    let text = require_text(field, text)?;
    match text.as_str() {
        "pending" => Ok(Verified::Pending),
        trial if is_trial(trial) => Ok(Verified::On(text)),
        _ => {
            let reason = format!(
                "must be `pending`, or `<app> <version>, macOS <version>, <YYYY-MM-DD>` such as \
                 `Edge 143.0, macOS 27.3, 2026-12-26`, not {text:?}"
            );
            Err(refuse(field, reason))
        }
    }
}

/// Whether `text` reads `<app> <version>, macOS <version>, <YYYY-MM-DD>`.
fn is_trial(text: &str) -> bool {
    let parts: Vec<&str> = text.split(", ").collect();
    let [app, os, date] = parts[..] else {
        return false;
    };
    let app_is_versioned = app
        .rsplit_once(' ')
        .is_some_and(|(name, version)| !name.trim().is_empty() && is_version(version));
    let os_is_versioned = os.strip_prefix("macOS ").is_some_and(is_version);
    app_is_versioned && os_is_versioned && is_date(date)
}

/// Whether `text` is digits separated by dots.
fn is_version(text: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split('.').all(is_number)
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

/// Whether `text` is ASCII that shows on one line, with nothing a terminal would act on.
fn is_printable(text: &str) -> bool {
    text.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
}

pub(super) fn require_text(field: &'static str, value: String) -> Result<String, RuleError> {
    if value.trim().is_empty() {
        return Err(refuse(field, "must not be empty or blank"));
    }
    if !is_printable(&value) {
        let reason = format!("must be printable ASCII on one line, not {value:?}");
        return Err(refuse(field, reason));
    }
    Ok(value)
}

pub(super) fn require_text_if_present(
    field: &'static str,
    value: Option<String>,
) -> Result<Option<String>, RuleError> {
    value.map(|value| require_text(field, value)).transpose()
}

/// Names of applications, which may use any letters.
pub(super) fn require_entries(
    field: &'static str,
    values: Vec<String>,
) -> Result<Vec<String>, RuleError> {
    if values.is_empty() {
        return Err(refuse(field, "needs at least one entry"));
    }
    values.into_iter().map(|v| require_name(field, v)).collect()
}

fn require_name(field: &'static str, name: String) -> Result<String, RuleError> {
    if name.trim().is_empty() || name.contains(char::is_control) {
        let reason = format!("has {name:?}: a name must not be blank or hold control characters");
        return Err(refuse(field, reason));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::super::file::parse;
    use super::super::file::samples::{COMMAND, TRASH, assert_refused, changed, refusal};
    use super::super::types::{OWNER_TOOLS, OwnerCommand, Precheck, Verified, is_cleaning_command};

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
        assert!(refusal(COMMAND, ask.0, ask.1).contains("uv, npm, pip3, pnpm, go. "));
    }

    const UV_PRECHECK: &str = "precheck = \"uv-link-mode-not-symlink\"\n";

    const GO_PRECHECK: &str = "precheck = \"no-go-fuzz-inputs\"\n";

    const PNPM_PRECHECK: &str = "precheck = \"pnpm-12.23-or-later\"\n";

    const NPM_SUBDIR: &str = ", subdir = \"_cacache\"";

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
            "npm" => rule,
            "uv" => {
                let rule = changed(&rule, NPM_SUBDIR, "");
                let rule = changed(&rule, "[safety]\n", &format!("[safety]\n{UV_PRECHECK}"));
                if clean.contains("prune") {
                    return changed(&rule, "partial = false", "partial = true");
                }
                rule
            }
            "pnpm" => {
                let rule = changed(&rule, NPM_SUBDIR, "");
                let rule = changed(&rule, "[safety]\n", &format!("[safety]\n{PNPM_PRECHECK}"));
                changed(&rule, "partial = false", "partial = true")
            }
            "go" if ask.contains("GOCACHE") => {
                let rule = changed(&rule, NPM_SUBDIR, "");
                changed(&rule, "[safety]\n", &format!("[safety]\n{GO_PRECHECK}"))
            }
            _ => changed(&rule, NPM_SUBDIR, ""),
        }
    }

    #[test]
    fn accepts_the_commands_of_every_tool() {
        let tools = [
            ("uv", "cache dir", "cache clean"),
            ("uv", "cache dir", "cache prune"),
            ("npm", "config get cache", "cache clean --force"),
            ("pip3", "cache dir", "cache purge"),
            ("pnpm", "store path", "store prune"),
            ("go", "env GOCACHE", "clean -cache"),
            ("go", "env GOMODCACHE", "clean -modcache"),
        ];
        for (program, ask, clean) in tools {
            let rule = command_rule(program, ask, clean);
            assert!(parse("npm-cache", &rule).is_ok(), "{program}");
        }
        assert_eq!(OWNER_TOOLS.len(), tools.len());
    }

    fn command(program: &str, args: &[&str]) -> OwnerCommand {
        OwnerCommand {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }

    #[test]
    fn tells_a_command_that_cleans_from_every_other() {
        for tool in OWNER_TOOLS {
            let program = tool.program;
            assert!(
                is_cleaning_command(&command(program, tool.clean)),
                "{program}"
            );
            assert!(
                !is_cleaning_command(&command(program, tool.ask)),
                "{program}"
            );
            let longer = [tool.clean, &["x"]].concat();
            assert!(
                !is_cleaning_command(&command(program, &longer)),
                "{program}"
            );
            let shorter = &tool.clean[..tool.clean.len() - 1];
            assert!(
                !is_cleaning_command(&command(program, shorter)),
                "{program}"
            );
            let elsewhere = format!("/usr/local/bin/{program}");
            assert!(
                !is_cleaning_command(&command(&elsewhere, tool.clean)),
                "{program}"
            );
        }
        assert!(!is_cleaning_command(&command("yarn", &["cache", "clean"])));
        // The arguments of another tool.
        assert!(!is_cleaning_command(&command("uv", &["store", "prune"])));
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
            (
                "go",
                "env GOCACHE",
                "clean -cache -modcache",
                "action.command.args",
            ),
            (
                "go",
                "env GOCACHE",
                "clean -fuzzcache",
                "action.command.args",
            ),
            ("go", "env GOCACHE", "clean", "action.command.args"),
            ("go", "env GOPATH", "clean -cache", "location.ask.args"),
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
    fn lists_what_is_allowed_for_a_program_with_several_entries() {
        let rule = command_rule("go", "env GOMODCACHE", "clean -testcache");
        let message = parse("npm-cache", &rule).unwrap_err().to_string();
        let allowed = "[\"clean\", \"-cache\"] or [\"clean\", \"-modcache\"]";
        assert!(message.contains(allowed), "{message}");
    }

    #[test]
    fn rejects_an_ask_and_a_clean_of_different_entries() {
        let pairs = [
            ("env GOCACHE", "clean -modcache"),
            ("env GOMODCACHE", "clean -cache"),
        ];
        for (ask, clean) in pairs {
            let rule = command_rule("go", ask, clean);
            let message = parse("npm-cache", &rule).expect_err(clean).to_string();
            assert!(message.contains("`action.command.args`"), "{message}");
            assert!(message.contains("does not belong with"), "{message}");
        }
    }

    #[test]
    fn only_the_go_build_cache_declares_the_fuzz_precheck() {
        let build = command_rule("go", "env GOCACHE", "clean -cache");
        let rule = parse("npm-cache", &build).unwrap();
        assert_eq!(rule.safety.precheck, Some(Precheck::NoGoFuzzInputs));
        let without = changed(&build, GO_PRECHECK, "");
        let message = parse("npm-cache", &without).unwrap_err().to_string();
        let line = "is required for this command: add `precheck = \"no-go-fuzz-inputs\"`";
        assert!(message.contains(line), "{message}");

        let modules = command_rule("go", "env GOMODCACHE", "clean -modcache");
        let with = changed(&modules, "[safety]\n", &format!("[safety]\n{GO_PRECHECK}"));
        let message = parse("npm-cache", &with).unwrap_err().to_string();
        assert!(message.contains("safety.precheck"), "{message}");
    }

    #[test]
    fn a_command_rule_declares_the_precheck_of_its_tool() {
        let uv = Precheck::UvLinkModeNotSymlink;
        let pnpm = Precheck::Pnpm12_23OrLater;
        for (program, ask, clean, line, check) in [
            ("uv", "cache dir", "cache clean", UV_PRECHECK, uv),
            ("uv", "cache dir", "cache prune", UV_PRECHECK, uv),
            ("pnpm", "store path", "store prune", PNPM_PRECHECK, pnpm),
        ] {
            let text = command_rule(program, ask, clean);
            let rule = parse("npm-cache", &text).unwrap();
            assert_eq!(rule.safety.precheck, Some(check));

            // That of another tool does not do in its place.
            for to in ["", GO_PRECHECK] {
                let outcome = parse("npm-cache", &changed(&text, line, to));
                let message = outcome.expect_err(program).to_string();
                assert!(message.contains("safety.precheck"), "{message}");
                let add = format!("add `{}`", line.trim_end());
                assert!(message.contains(&add), "{message}");
            }
        }

        for (program, ask, clean) in [
            ("npm", "config get cache", "cache clean --force"),
            ("pip3", "cache dir", "cache purge"),
        ] {
            let rule = command_rule(program, ask, clean);
            let with = changed(&rule, "[safety]\n", &format!("[safety]\n{UV_PRECHECK}"));
            let message = parse("npm-cache", &with).expect_err(program).to_string();
            assert!(message.contains("safety.precheck"), "{program}: {message}");
        }
    }

    #[test]
    fn a_command_rule_states_the_subdir_and_partial_of_its_tool() {
        let uv = command_rule("uv", "cache dir", "cache clean");
        let npm = command_rule("npm", "config get cache", "cache clean --force");
        let pnpm = command_rule("pnpm", "store path", "store prune");
        let with_subdir = "args = [\"cache\", \"dir\"], subdir = \"archive-v0\"";
        let cases = [
            (
                &uv,
                "args = [\"cache\", \"dir\"]",
                with_subdir,
                "location.ask.subdir",
            ),
            (&npm, NPM_SUBDIR, "", "location.ask.subdir"),
            (&npm, "\"_cacache\"", "\"_logs\"", "location.ask.subdir"),
            (
                &npm,
                "partial = false",
                "partial = true",
                "action.command.partial",
            ),
            (
                &uv,
                "partial = false",
                "partial = true",
                "action.command.partial",
            ),
            (
                &pnpm,
                "partial = true",
                "partial = false",
                "action.command.partial",
            ),
        ];
        for (rule, from, to, field) in cases {
            let outcome = parse("npm-cache", &changed(rule, from, to));
            let message = outcome.expect_err(to).to_string();
            assert!(message.contains(field), "{from:?} -> {to:?}: {message}");
        }
    }

    // One program may clean all of one cache and only a part of the same one.
    #[test]
    fn each_command_of_uv_states_its_own_partial() {
        let unused = command_rule("uv", "cache dir", "cache prune");
        let whole = changed(&unused, "partial = true", "partial = false");
        let message = parse("npm-cache", &whole).unwrap_err().to_string();
        let line = "must be `partial = true` for this command";
        assert!(message.contains(line), "{message}");
    }

    #[test]
    fn a_trash_rule_declares_no_precheck() {
        let with = format!("[safety]\n{UV_PRECHECK}");
        assert_refused(TRASH, "safety.precheck", &[("[safety]\n", &with)]);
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
            "Google Chrome 143.0.7499.40, macOS 27.3.1, 2026-12-26",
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
            "not tested on Edge 1, macOS 2 or so (guess), 2026-12-26",
            "Edge v143, macOS 27, 2026-12-26",
            "Edge 143., macOS 27, 2026-12-26",
            "Edge 1..3, macOS 27, 2026-12-26",
            "Edge 143, macOS 27 beta, 2026-12-26",
            "Edge 143, macOS 27., 2026-12-26",
            "Edge\\n143, macOS 27, 2026-12-26",
        ];
        for text in bad {
            let outcome = parse("edge-cache", &with_verified(text));
            let message = outcome.expect_err(text).to_string();
            assert!(message.contains("evidence.verified"), "{text}: {message}");
        }
    }

    #[test]
    fn text_is_printable_ascii_on_one_line() {
        let fields = [
            ("text.name", "npm cache"),
            ("text.recreated_by", "npm downloads packages again"),
            ("text.cost", "The next install is slower"),
            ("text.after", "Nothing else to do"),
            (
                "safety.allow_git",
                "npm keeps clones of git dependencies here",
            ),
            (
                "evidence.source",
                "https://docs.npmjs.com/cli/v11/commands/npm-cache",
            ),
            ("evidence.verified", "npm 11, macOS 27, 2026-12-26"),
        ];
        for (field, value) in fields {
            for extra in ["\u{e9}", "\\t", "\\r", "\\n", "\\u001b"] {
                let to = format!("\"{value}{extra}\"");
                assert_refused(COMMAND, field, &[(&format!("\"{value}\""), &to)]);
            }
        }
    }

    #[test]
    fn running_names_may_use_any_letters_but_no_control_characters() {
        let french = changed(TRASH, "\"Microsoft Edge.app\"", "\"\u{c9}dition.app\"");
        assert!(parse("edge-cache", &french).is_ok());

        for to in ["\"a\\u0007\"", "\"a\\nb\""] {
            assert_refused(TRASH, "safety.running", &[("\"Microsoft Edge.app\"", to)]);
        }
    }

    #[test]
    fn prints_rejected_values_escaped() {
        let id = refusal(TRASH, "\"edge-cache\"", "\"edge\\rcache\"");
        let program = refusal(
            COMMAND,
            "ask = { program = \"npm\"",
            "ask = { program = \"n\\rm\"",
        );
        let source = refusal(COMMAND, "\"Nothing else to do\"", "\"a\\rb\"");
        for message in [id, program, source] {
            assert!(message.contains("\\r"), "{message:?}");
            assert!(!message.contains('\r'), "{message:?}");
        }
    }

    #[test]
    fn says_that_a_new_tool_is_added_in_code() {
        let message = refusal(
            COMMAND,
            "ask = { program = \"npm\"",
            "ask = { program = \"yarn\"",
        );

        assert!(
            message.contains("added to `OWNER_TOOLS` in code"),
            "{message}"
        );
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
