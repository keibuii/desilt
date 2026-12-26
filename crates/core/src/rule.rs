//! The cleaning rules that are built into the program.

mod check;
mod file;
mod pattern;
mod types;

pub use check::RuleError;
pub use file::parse;
pub use pattern::level_matches;
pub use types::{
    Action, Evidence, Location, OWNER_TOOLS, OwnerCommand, OwnerTool, Precheck, Rule, RuleId,
    RuleText, Safety, Tier, Verified, is_cleaning_command,
};

// `TEXTS`: the folder name and the text of every `rules/macos/*/rule.toml`, sorted by name.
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
}
