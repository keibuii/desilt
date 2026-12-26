//! The cleaning rules that are built into the program.

mod check;
mod file;
mod pattern;
mod project;
mod project_file;
mod types;

pub use check::RuleError;
pub use file::parse;
pub use pattern::level_matches;
pub use project::{FolderSigns, Known, ProjectRule, ProjectText, Recipe, Sign, SignKind};
pub use project_file::parse_project;
pub use types::{
    Action, Evidence, Location, OWNER_TOOLS, OwnerCommand, OwnerTool, Precheck, Rule, RuleId,
    RuleText, Safety, Tier, Verified, is_cleaning_command,
};

// `TEXTS` and `PROJECT_TEXTS`: the folder name and the text of every `rule.toml` in
// `rules/macos/*` and in `rules/projects/*`, each sorted by name.
include!(concat!(env!("OUT_DIR"), "/rules.rs"));

/// Every rule, sorted by id.
pub fn embedded() -> Vec<Rule> {
    // Nothing is left out here: `build.rs` has already run the same parser over every text.
    TEXTS
        .iter()
        .filter_map(|(folder, text)| parse(folder, text).ok())
        .collect()
}

/// The rule with this id.
pub fn find<'r>(rules: &'r [Rule], id: &str) -> Option<&'r Rule> {
    rules.iter().find(|rule| rule.id.0 == id)
}

/// Every rule for a build folder in a project, sorted by id.
pub fn embedded_projects() -> Vec<ProjectRule> {
    PROJECT_TEXTS
        .iter()
        .filter_map(|(folder, text)| parse_project(folder, text).ok())
        .collect()
}

/// The project rule with this id.
pub fn find_project<'r>(rules: &'r [ProjectRule], id: &str) -> Option<&'r ProjectRule> {
    rules.iter().find(|rule| rule.id.0 == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_rule_parses() {
        let rules = embedded();

        assert!(!rules.is_empty());
        assert_eq!(rules.len(), TEXTS.len());
        assert!(rules.is_sorted_by(|a, b| a.id < b.id));
    }

    #[test]
    fn finds_a_rule_by_its_id() {
        let rules = embedded();

        let found = find(&rules, "edge-cache").map(|rule| &rule.id);
        assert_eq!(found, Some(&RuleId("edge-cache".to_owned())));
        assert_eq!(find(&rules, "edge"), None);
    }

    #[test]
    fn every_embedded_project_rule_parses() {
        let rules = embedded_projects();

        assert!(!rules.is_empty());
        assert_eq!(rules.len(), PROJECT_TEXTS.len());
        assert!(rules.is_sorted_by(|a, b| a.id < b.id));
    }

    #[test]
    fn finds_a_project_rule_by_its_id() {
        let rules = embedded_projects();

        let found = find_project(&rules, "cargo-target").map(|rule| &rule.id);
        assert_eq!(found, Some(&RuleId("cargo-target".to_owned())));
        assert_eq!(find_project(&rules, "cargo"), None);
    }

    #[test]
    fn no_project_rule_shares_an_id_with_a_cache_rule() {
        let caches = embedded();

        for rule in embedded_projects() {
            assert_eq!(find(&caches, &rule.id.0), None);
        }
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fixture {
        must_go: Vec<String>,
        must_stay: Vec<String>,
    }

    #[test]
    fn the_cargo_target_fixture_names_paths_below_home() {
        let text = include_str!("../../../rules/projects/cargo-target/fixture.toml");

        let fixture: Fixture = toml::from_str(text).unwrap();

        assert!(!fixture.must_go.is_empty() && !fixture.must_stay.is_empty());
        for path in fixture.must_go.iter().chain(&fixture.must_stay) {
            let mut levels = path.split('/');
            let is_below = levels.all(|level| !matches!(level, "" | "." | ".." | "~"));
            assert!(is_below, "{path}");
        }
    }
}
