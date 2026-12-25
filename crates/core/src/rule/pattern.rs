//! The checks on the paths a trash rule may name.

use super::check::{RuleError, refuse};
use super::types::{Location, OWNER_TOOLS};

/// What a `location.paths` entry may start with, and how many folders it must name after that
/// before the first `*`.
const PATH_ROOTS: [(&str, usize); 2] = [("{home}/", 2), ("{user_caches}/", 1)];

pub(super) fn check_paths(paths: Vec<String>) -> Result<Location, RuleError> {
    if paths.is_empty() {
        return Err(refuse("location.paths", "needs at least one path"));
    }
    for path in &paths {
        check_pattern(path)?;
        check_outside_tool_caches(path)?;
    }
    Ok(Location::Paths(paths))
}

/// Refuses a pattern that could match more than the folders of one application.
fn check_pattern(path: &str) -> Result<(), RuleError> {
    match find_pattern_problem(path) {
        None => Ok(()),
        Some(problem) => Err(refuse("location.paths", format!("has {path:?}: {problem}"))),
    }
}

/// The first rule for paths that `path` breaks.
fn find_pattern_problem(path: &str) -> Option<String> {
    // macOS folds some other letters into ASCII ones, such as the long s in `Cache\u{17f}`.
    if !path.is_ascii() {
        return Some("a path may only use ASCII characters".to_owned());
    }
    if path.strip_prefix("{home}/").is_some_and(is_in_caches) {
        return Some("use `{user_caches}` for `~/Library/Caches`".to_owned());
    }
    let below_root = PATH_ROOTS
        .iter()
        .find_map(|(root, named)| Some((path.strip_prefix(root)?, *named)));
    let Some((rest, named)) = below_root else {
        return Some("a path must start with `{home}/` or `{user_caches}/`".to_owned());
    };
    if let Some(problem) = rest.split('/').find_map(find_name_problem) {
        return Some(problem.to_owned());
    }
    let too_early = rest.split('/').take(named).any(|part| part == "*");
    too_early.then(|| format!("`*` may only come after {named} named folder(s) here"))
}

/// What is wrong with one level of a path.
fn find_name_problem(part: &str) -> Option<&'static str> {
    let is_read_by_globs = |c: char| c.is_control() || matches!(c, '?' | '[' | ']' | '\\');
    match part {
        "" => Some("it has an empty part: remove `//` or the trailing `/`"),
        "." | ".." => Some("`.` and `..` are not allowed"),
        "*" => None,
        _ if part.contains('*') => {
            Some("`*` must stand alone for one whole folder level, so `**` is not allowed")
        }
        _ if part.contains(['{', '}']) => Some("a `{...}` placeholder may only be the first part"),
        _ if part.contains(is_read_by_globs) => {
            Some("a name may not contain control characters, `?`, `[`, `]` or `\\`")
        }
        _ => None,
    }
}

/// A trash rule may not reach into a tool's cache: it would pass by the tool's precheck.
fn check_outside_tool_caches(path: &str) -> Result<(), RuleError> {
    let taken = OWNER_TOOLS.iter().find_map(|tool| {
        let folder = tool.folders.iter().find(|folder| overlaps(path, folder))?;
        Some((tool.program, folder))
    });
    let Some((program, folder)) = taken else {
        return Ok(());
    };
    let reason = format!(
        "has {path:?}, which is, holds or lies inside `{folder}`, the cache of {program}. Clean \
         it with `action.command` and `location.ask` instead"
    );
    Err(refuse("location.paths", reason))
}

/// Whether `pattern` and `folder` are the same, or one lies inside the other.
fn overlaps(pattern: &str, folder: &str) -> bool {
    let mut levels = pattern.split('/').zip(folder.split('/'));
    levels.all(|(part, name)| part == "*" || part.eq_ignore_ascii_case(name))
}

/// Whether a path below home is in `Library/Caches`, which macOS matches in any letter case.
fn is_in_caches(below_home: &str) -> bool {
    let mut parts = below_home.split('/');
    let mut next_is = |name| parts.next().is_some_and(|p| p.eq_ignore_ascii_case(name));
    next_is("Library") && next_is("Caches")
}

#[cfg(test)]
mod tests {
    use super::super::file::parse;
    use super::super::file::samples::{COMMAND, TRASH, assert_refused, changed, refusal};
    use super::super::types::Location;
    use super::overlaps;

    fn with_path(path: &str) -> String {
        changed(TRASH, "{user_caches}/Microsoft Edge", path)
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
    fn rejects_characters_that_a_glob_would_read() {
        for name in ["a?", "[a]", "a]", "[a", "a\\\\b", "a\\u0007", "a\\n"] {
            let path = format!("{{user_caches}}/{name}");
            let message = refusal(TRASH, "{user_caches}/Microsoft Edge", &path);
            assert!(message.contains("may not contain"), "{path}: {message}");
        }
    }

    #[test]
    fn a_bad_pattern_names_the_rule_it_broke() {
        let cases = [
            ("/tmp/x", "must start with"),
            ("{user_caches}/a//b", "empty part"),
            ("{user_caches}/a/", "empty part"),
            ("{user_caches}/a/..", "`.` and `..`"),
            ("{user_caches}/a*", "one whole folder level"),
            ("{home}/a/**", "one whole folder level"),
            ("{user_caches}/{home}", "only be the first part"),
            ("{home}/.cargo/*", "2 named folder"),
            ("{user_caches}/*", "1 named folder"),
        ];
        for (path, broken) in cases {
            let message = refusal(TRASH, "{user_caches}/Microsoft Edge", path);
            assert!(message.contains(broken), "{path}: {message}");
            let others = cases.iter().filter(|(_, other)| *other != broken);
            for (_, other) in others {
                assert!(!message.contains(other), "{path}: {message}");
            }
        }
    }

    #[test]
    fn rejects_a_trash_rule_in_the_cache_of_a_tool() {
        for path in [
            "{home}/.cache",
            "{home}/.cache/uv",
            "{home}/.cache/uv/*",
            "{home}/.cache/uv/archive-v0",
            "{home}/.Cache/UV",
            "{home}/.cache/pip/http",
            "{home}/.npm",
            "{home}/.npm/_cacache",
            "{home}/Library",
            "{home}/Library/pnpm/store",
            "{home}/library/PNPM",
            "{user_caches}/pip",
            "{user_caches}/Pip/http/*",
        ] {
            let message = refusal(TRASH, "{user_caches}/Microsoft Edge", path);
            assert!(message.contains("location.paths"), "{path}: {message}");
            assert!(message.contains("action.command"), "{path}: {message}");
        }
    }

    #[test]
    fn a_star_in_a_pattern_matches_any_name() {
        assert!(overlaps("{home}/a/*/c", "{home}/a/b"));
        assert!(!overlaps("{home}/a/*/c", "{home}/z/b"));
    }

    #[test]
    fn accepts_a_folder_whose_name_only_looks_like_a_tool_cache() {
        for path in [
            "{home}/.cache/uvicorn",
            "{home}/.npmrc.d",
            "{home}/Library/pnpm-other",
            "{user_caches}/pipenv",
        ] {
            assert!(parse("edge-cache", &with_path(path)).is_ok(), "{path}");
        }
    }
}
