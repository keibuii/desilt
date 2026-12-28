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
pub use project::{
    FolderSigns, Known, PartSigns, ProjectRule, ProjectText, Recipe, Sign, SignKind,
};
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
    use std::ffi::OsStr;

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

    // One tool's `target` is another's too, and whoever is asked first must see what is not its
    // own.
    #[test]
    fn project_rules_that_share_a_folder_name_know_what_belongs_in_it() {
        let rules = embedded_projects();

        for (at, one) in rules.iter().enumerate() {
            let shares = |other: &&ProjectRule| {
                let names = &other.folder.names;
                names.iter().any(|name| one.folder.names.contains(name))
            };
            for other in rules[at + 1..].iter().filter(shares) {
                let both = one.folder.known.is_some() && other.folder.known.is_some();
                assert!(both, "{} and {}", one.id.0, other.id.0);
            }
        }
    }

    // The last name is there for a pattern that takes every name.
    #[test]
    fn no_project_rule_takes_a_name_that_people_give_to_their_own_folders() {
        let own = [
            "src",
            "share",
            "etc",
            "man",
            "out",
            "samples",
            "scala-notes",
            "made-up_name.1",
        ];

        for rule in embedded_projects() {
            let known = rule.folder.known.iter();
            let known = known.flat_map(|known| known.entries.iter().chain(&known.folders_with));
            for sign in known.chain(&rule.folder.marks) {
                let is_taken = |name: &&str| level_matches(&sign.pattern, OsStr::new(name));
                let taken = own.iter().copied().find(is_taken);
                assert_eq!(taken, None, "{}: {sign:?}", rule.id.0);
            }
        }
    }

    // People keep files of their own in `share`, so each part of it was decided on by itself.
    #[test]
    fn manual_pages_are_all_that_is_known_in_a_folder_that_people_use() {
        let rules = embedded_projects().into_iter();
        let known = rules.filter_map(|rule| Some((rule.id.0, rule.folder.known?.parts)));
        let known: Vec<_> = known.filter(|(_, parts)| !parts.is_empty()).collect();

        let pages = Sign {
            within: Some("share".to_owned()),
            pattern: "man".to_owned(),
            kind: SignKind::Folder,
        };
        assert_eq!(known, [("python-venv".to_owned(), vec![pages])]);
    }
}
