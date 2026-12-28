//! The format of a project rule file.
//!
//! `build.rs` compiles this file too, so it uses its siblings through `super` and nothing else
//! from this crate.

use serde::Deserialize;

use super::check::{
    RuleError, check_identity, check_source, read_verified, refuse, require_entries, require_text,
};
use super::pattern::{find_name_problem, level_matches};
use super::project::{
    FolderSigns, Known, PartSigns, ProjectRule, ProjectText, Recipe, Sign, SignKind,
};
use super::types::{Evidence, RuleId};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a project rule file")]
struct RawRule {
    id: String,
    folder: RawFolder,
    safety: RawSafety,
    text: RawText,
    parts: Option<RawParts>,
    #[serde(default)]
    again: Vec<RawRecipe>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[folder]` table")]
struct RawFolder {
    names: Vec<String>,
    #[serde(default)]
    beside: Vec<Vec<String>>,
    #[serde(default)]
    marks: Vec<String>,
    known: Option<Vec<String>>,
    known_folders_with: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[safety]` table")]
struct RawSafety {
    #[serde(deserialize_with = "super::file::read_running")]
    running: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[text]` table")]
struct RawText {
    name: String,
    made_by: String,
    recreated_by: String,
    cost: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a `[parts]` table")]
struct RawParts {
    with: Vec<String>,
    source: String,
    verified: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "an `[[again]]` table")]
struct RawRecipe {
    command: String,
    file: Option<String>,
    mark: Option<String>,
    folder: Option<String>,
    source: String,
    verified: String,
}

/// Reads the project rule file found in `folder`, and refuses it unless every check passes.
pub fn parse_project(folder: &str, toml: &str) -> Result<ProjectRule, RuleError> {
    let raw: RawRule = toml::from_str(toml)?;
    check_identity(folder, &raw.id)?;
    let folder = read_folder(raw.folder)?;
    Ok(ProjectRule {
        id: RuleId(raw.id),
        running: require_entries("safety.running", raw.safety.running)?,
        text: read_text(raw.text)?,
        parts: raw.parts.map(|raw| read_parts(raw, &folder)).transpose()?,
        again: read_recipes(raw.again, &folder.names)?,
        folder,
    })
}

fn read_folder(raw: RawFolder) -> Result<FolderSigns, RuleError> {
    let names = require_entries("folder.names", raw.names)?;
    let names: Vec<String> = names
        .into_iter()
        .map(|name| check_plain_name("folder.names", name))
        .collect::<Result<_, _>>()?;
    let beside = read_beside(raw.beside)?;
    let marks = read_inside("folder.marks", raw.marks)?;
    if beside.is_empty() && marks.is_empty() {
        let reason = "needs `beside` or `marks`: a name alone does not say who made a folder";
        return Err(refuse("folder", reason));
    }
    check_not_itself(&names, &beside)?;
    Ok(FolderSigns {
        names,
        beside,
        marks,
        known: read_known(raw.known, raw.known_folders_with)?,
    })
}

fn read_beside(groups: Vec<Vec<String>>) -> Result<Vec<Vec<Sign>>, RuleError> {
    let read_group = |group: Vec<String>| {
        if group.is_empty() {
            let reason = "has an empty group, which nothing beside a folder could satisfy";
            return Err(refuse("folder.beside", reason));
        }
        read_signs("folder.beside", group)
    };
    groups.into_iter().map(read_group).collect()
}

/// Refuses a sign that the folder itself satisfies: it is beside itself, so it would be its own
/// evidence.
fn check_not_itself(names: &[String], beside: &[Vec<Sign>]) -> Result<(), RuleError> {
    let matches_the_folder = |sign: &&Sign| {
        let matches = |name: &String| level_matches(&sign.pattern, name.as_ref());
        // A parent does not help: in a folder so called, the folder is in the listing itself.
        sign.kind == SignKind::Folder && names.iter().any(matches)
    };
    match beside.iter().flatten().find(matches_the_folder) {
        None => Ok(()),
        Some(sign) => {
            let reason = format!("has `{}/`, which the folder itself is", sign.pattern);
            Err(refuse("folder.beside", reason))
        }
    }
}

/// Signs for what is inside the folder, where there is no parent to name.
fn read_inside(field: &'static str, texts: Vec<String>) -> Result<Vec<Sign>, RuleError> {
    let signs = read_signs(field, texts)?;
    if signs.iter().any(|sign| sign.within.is_some()) {
        let reason = "may not name a parent folder: only `beside` and `known` can";
        return Err(refuse(field, reason));
    }
    Ok(signs)
}

fn read_signs(field: &'static str, texts: Vec<String>) -> Result<Vec<Sign>, RuleError> {
    let texts = texts.into_iter();
    texts.map(|text| read_sign(field, text)).collect()
}

/// `name` is a file, `name/` a folder, and `parent/name` counts only in a folder so called.
fn read_sign(field: &'static str, text: String) -> Result<Sign, RuleError> {
    let text = require_text(field, text)?;
    let (path, kind) = match text.strip_suffix('/') {
        Some(path) => (path, SignKind::Folder),
        None => (text.as_str(), SignKind::File),
    };
    let (within, pattern) = match path.split_once('/') {
        Some((within, pattern)) => (Some(within.to_owned()), pattern),
        None => (None, path),
    };
    check_level(field, pattern)?;
    if pattern == "*" {
        let reason = format!("has {text:?}: every name matches `*`, so it is no evidence");
        return Err(refuse(field, reason));
    }
    Ok(Sign {
        within: within
            .map(|name| check_plain_name(field, name))
            .transpose()?,
        pattern: pattern.to_owned(),
        kind,
    })
}

/// One level of a pattern, held to what `location.paths` allows.
fn check_level(field: &'static str, level: &str) -> Result<(), RuleError> {
    let problem = if level.contains('/') {
        Some("only one parent folder may be named")
    } else {
        find_name_problem(level)
    };
    match problem {
        None => Ok(()),
        Some(problem) => Err(refuse(field, format!("has {level:?}: {problem}"))),
    }
}

/// A name that stands for itself only.
fn check_plain_name(field: &'static str, name: String) -> Result<String, RuleError> {
    let name = require_text(field, name)?;
    if name.contains(['/', '*']) {
        let reason = format!("has {name:?}: a plain name may not contain `/` or `*`");
        return Err(refuse(field, reason));
    }
    check_level(field, &name)?;
    Ok(name)
}

fn read_known(
    entries: Option<Vec<String>>,
    folders_with: Option<Vec<String>>,
) -> Result<Option<Known>, RuleError> {
    let Some(entries) = entries else {
        return match folders_with {
            None => Ok(None),
            Some(_) => Err(refuse(
                "folder.known_folders_with",
                "needs `known`: without it anything may be in the folder",
            )),
        };
    };
    let signs = read_signs("folder.known", entries)?.into_iter();
    let (parts, entries) = signs.partition(|sign| sign.within.is_some());
    Ok(Some(Known {
        entries,
        parts,
        folders_with: read_inside(
            "folder.known_folders_with",
            folders_with.unwrap_or_default(),
        )?,
    }))
}

fn read_parts(raw: RawParts, folder: &FolderSigns) -> Result<PartSigns, RuleError> {
    if folder.known.is_none() {
        let reason = "needs `folder.known`: without it nothing in the folder is foreign, and it \
                      goes whole";
        return Err(refuse("parts", reason));
    }
    if raw.with.is_empty() {
        let reason = "needs at least one entry: a name alone does not say who made a part";
        return Err(refuse("parts.with", reason));
    }
    check_source("parts.source", &raw.source)?;
    Ok(PartSigns {
        with: read_inside("parts.with", raw.with)?,
        evidence: Evidence {
            verified: read_verified("parts.verified", raw.verified)?,
            source: raw.source,
        },
    })
}

fn read_text(raw: RawText) -> Result<ProjectText, RuleError> {
    Ok(ProjectText {
        name: require_text("text.name", raw.name)?,
        made_by: require_text("text.made_by", raw.made_by)?,
        recreated_by: require_text("text.recreated_by", raw.recreated_by)?,
        cost: require_text("text.cost", raw.cost)?,
    })
}

/// `names` are those of the folders that the rule looks for.
fn read_recipes(raw: Vec<RawRecipe>, names: &[String]) -> Result<Vec<Recipe>, RuleError> {
    if raw.is_empty() {
        let reason = "needs at least one `[[again]]` table: a way to make the folder again";
        return Err(refuse("again", reason));
    }
    let mut recipes: Vec<Recipe> = Vec::new();
    for raw in raw {
        let recipe = read_recipe(raw)?;
        check_makes_one_of(names, &recipe)?;
        if recipes.iter().any(|other| is_same_way(other, &recipe)) {
            let reason = "has two tables with the same `file`, `mark` and `folder`";
            return Err(refuse("again", reason));
        }
        recipes.push(recipe);
    }
    Ok(recipes)
}

/// Refuses a way to make a folder that the rule never finds, as nobody would notice the mistake,
/// and one that does not say which of several it makes.
fn check_makes_one_of(names: &[String], recipe: &Recipe) -> Result<(), RuleError> {
    match &recipe.folder {
        None if names.len() > 1 => {
            let reason = "is missing: with several `folder.names`, each way has to name its own";
            Err(refuse("again.folder", reason))
        }
        Some(folder) if !names.contains(folder) => {
            let reason = format!("is {folder:?}, which is not one of `folder.names`");
            Err(refuse("again.folder", reason))
        }
        Some(_) | None => Ok(()),
    }
}

/// Whether both ask for the same. Without case, as the usual volume of a Mac takes both spellings
/// for one file.
fn is_same_way(one: &Recipe, other: &Recipe) -> bool {
    let mark = |way: &Recipe| way.mark.as_ref().map(|mark| mark.pattern.clone());
    is_same_name(&one.file, &other.file)
        && is_same_name(&mark(one), &mark(other))
        && is_same_name(&one.folder, &other.folder)
}

fn is_same_name(one: &Option<String>, other: &Option<String>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => one.eq_ignore_ascii_case(other),
        (None, None) => true,
        _ => false,
    }
}

fn read_recipe(raw: RawRecipe) -> Result<Recipe, RuleError> {
    let name = |field, value: Option<String>| {
        value
            .map(|value| check_plain_name(field, value))
            .transpose()
    };
    check_source("again.source", &raw.source)?;
    Ok(Recipe {
        command: require_text("again.command", raw.command)?,
        file: name("again.file", raw.file)?,
        mark: raw.mark.map(read_mark).transpose()?,
        folder: name("again.folder", raw.folder)?,
        evidence: Evidence {
            verified: read_verified("again.verified", raw.verified)?,
            source: raw.source,
        },
    })
}

/// `name` is a file and `name/` a folder, as in [`read_sign`], but only a plain name: what stands
/// for one tool may not stand for another.
fn read_mark(text: String) -> Result<Sign, RuleError> {
    let field = "again.mark";
    let (name, kind) = match text.strip_suffix('/') {
        Some(name) => (name.to_owned(), SignKind::Folder),
        None => (text, SignKind::File),
    };
    Ok(Sign {
        within: None,
        pattern: check_plain_name(field, name)?,
        kind,
    })
}

/// The project rule file that the tests of this module change.
#[cfg(test)]
mod samples {
    use super::parse_project;

    pub const PROJECT: &str = r#"
id = "cargo-target"

[folder]
names = ["target"]
beside = [["Cargo.toml"], ["app/", "project/build.properties"]]
marks = ["CACHEDIR.TAG"]
known = ["debug/", "scala-*", "share/man/"]
known_folders_with = [".cargo-lock"]

[safety]
running = ["cargo"]

[text]
name = "Cargo build folder"
made_by = "Cargo"
recreated_by = "Cargo builds it again"
cost = "The next build takes longer"

[[again]]
command = "cargo build"
source = "https://doc.rust-lang.org/cargo/commands/cargo-clean.html"
verified = "pending"

[[again]]
command = "cargo fetch"
file = "Cargo.lock"
mark = "CACHEDIR.TAG"
folder = "target"
source = "https://doc.rust-lang.org/cargo/commands/cargo-fetch.html"
verified = "cargo 1.100, macOS 27, 2026-12-27"

[parts]
with = [".lock", "deps/"]
source = "https://doc.rust-lang.org/cargo/reference/build-cache.html"
verified = "pending"
"#;

    pub fn changed(from: &str, to: &str) -> String {
        assert!(PROJECT.contains(from), "the sample has no {from:?}");
        PROJECT.replacen(from, to, 1)
    }

    /// Every change must be refused with a message that names `field`.
    pub fn assert_refused(field: &str, changes: &[(&str, &str)]) {
        for (from, to) in changes {
            match parse_project("cargo-target", &changed(from, to)) {
                Ok(_) => panic!("accepted after changing {from:?} to {to:?}"),
                Err(error) => {
                    let message = error.to_string();
                    assert!(message.contains(field), "{to:?} gave: {message}");
                    assert!(!message.contains("Raw"), "{to:?} gave: {message}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::Verified;
    use super::samples::{PROJECT, assert_refused, changed};
    use super::*;

    const NAMES: &str = "names = [\"target\"]";

    fn sign(within: Option<&str>, pattern: &str, kind: SignKind) -> Sign {
        Sign {
            within: within.map(str::to_owned),
            pattern: pattern.to_owned(),
            kind,
        }
    }

    fn file(pattern: &str) -> Sign {
        sign(None, pattern, SignKind::File)
    }

    #[test]
    fn reads_every_field() {
        let rule = parse_project("cargo-target", PROJECT).unwrap();

        assert_eq!(rule.id, RuleId("cargo-target".to_owned()));
        let beside = vec![
            vec![file("Cargo.toml")],
            vec![
                sign(None, "app", SignKind::Folder),
                sign(Some("project"), "build.properties", SignKind::File),
            ],
        ];
        let known = Known {
            entries: vec![sign(None, "debug", SignKind::Folder), file("scala-*")],
            parts: vec![sign(Some("share"), "man", SignKind::Folder)],
            folders_with: vec![file(".cargo-lock")],
        };
        let folder = FolderSigns {
            names: vec!["target".to_owned()],
            beside,
            marks: vec![file("CACHEDIR.TAG")],
            known: Some(known),
        };
        assert_eq!(rule.folder, folder);
        assert_eq!(rule.running, ["cargo"]);
        let text = ProjectText {
            name: "Cargo build folder".to_owned(),
            made_by: "Cargo".to_owned(),
            recreated_by: "Cargo builds it again".to_owned(),
            cost: "The next build takes longer".to_owned(),
        };
        assert_eq!(rule.text, text);
    }

    #[test]
    fn reads_every_way_to_make_the_folder_again() {
        let rule = parse_project("cargo-target", PROJECT).unwrap();

        let [plain, locked] = &rule.again[..] else {
            panic!("{:?}", rule.again);
        };
        assert_eq!(plain.command, "cargo build");
        assert_eq!((&plain.file, &plain.mark), (&None, &None));
        assert_eq!(plain.folder, None);
        assert_eq!(plain.evidence.verified, Verified::Pending);
        assert_eq!(locked.file.as_deref(), Some("Cargo.lock"));
        assert_eq!(locked.mark, Some(file("CACHEDIR.TAG")));
        assert_eq!(locked.folder.as_deref(), Some("target"));
        let tried = "cargo 1.100, macOS 27, 2026-12-27".to_owned();
        assert_eq!(locked.evidence.verified, Verified::On(tried));
    }

    /// The table of the sample about parts.
    const PARTS: &str = "[parts]
with = [\".lock\", \"deps/\"]
source = \"https://doc.rust-lang.org/cargo/reference/build-cache.html\"
verified = \"pending\"
";

    #[test]
    fn reads_what_shows_that_a_part_can_go_alone() {
        let rule = parse_project("cargo-target", PROJECT).unwrap();

        let expected = PartSigns {
            with: vec![file(".lock"), sign(None, "deps", SignKind::Folder)],
            evidence: Evidence {
                source: "https://doc.rust-lang.org/cargo/reference/build-cache.html".to_owned(),
                verified: Verified::Pending,
            },
        };
        assert_eq!(rule.parts, Some(expected));
        let without = parse_project("cargo-target", &changed(PARTS, "")).unwrap();
        assert_eq!(without.parts, None);
    }

    #[test]
    fn refuses_parts_that_say_too_little() {
        let with = "with = [\".lock\", \"deps/\"]";
        for bad in ["[]", "[\"*\"]", "[\"*/\"]", "[\"debug/.lock\"]", "[\"\"]"] {
            assert_refused("parts.with", &[(with, &format!("with = {bad}"))]);
        }
        assert_refused("with", &[(with, "")]);
        assert_refused("colour", &[(with, &format!("{with}\ncolour = 1"))]);
        let source = "\"https://doc.rust-lang.org/cargo/reference/build-cache.html\"";
        assert_refused("parts.source", &[(source, "\"http://example.com\"")]);
        let verified = format!("source = {source}\nverified = \"pending\"");
        let unclear = verified.replacen("pending", "yes", 1);
        assert_refused("parts.verified", &[(&verified, &unclear)]);
    }

    // Nothing is foreign to such a folder, so its parts would never be asked about.
    #[test]
    fn refuses_parts_of_a_folder_that_may_hold_anything() {
        let toml = changed("known = [\"debug/\", \"scala-*\", \"share/man/\"]\n", "");
        let toml = toml.replacen("known_folders_with = [\".cargo-lock\"]\n", "", 1);

        let refused = parse_project("cargo-target", &toml).unwrap_err();

        assert!(refused.to_string().contains("`parts`"), "{refused}");
    }

    #[test]
    fn a_mark_with_a_slash_at_its_end_is_a_folder() {
        let toml = changed("mark = \"CACHEDIR.TAG\"", "mark = \".deps/\"");
        let rule = parse_project("cargo-target", &toml).unwrap();
        let mark = rule.again[1].mark.clone().unwrap();
        assert_eq!((mark.within, mark.pattern), (None, ".deps".to_owned()));
        assert_eq!(mark.kind, SignKind::Folder);
    }

    #[test]
    fn a_folder_without_known_may_hold_anything() {
        let toml = changed("known = [\"debug/\", \"scala-*\", \"share/man/\"]\n", "");
        let toml = toml.replacen("known_folders_with = [\".cargo-lock\"]\n", "", 1);
        let toml = toml.replacen(PARTS, "", 1);

        let rule = parse_project("cargo-target", &toml).unwrap();

        assert_eq!(rule.folder.known, None);
    }

    #[test]
    fn refuses_an_unknown_field() {
        assert_refused("colour", &[("id =", "colour = 1\nid =")]);
        assert_refused("os", &[("id =", "os = \"macos\"\nid =")]);
        assert_refused("colour", &[("names =", "colour = 1\nnames =")]);
        assert_refused("colour", &[("running =", "colour = 1\nrunning =")]);
        assert_refused("colour", &[("made_by =", "colour = 1\nmade_by =")]);
        assert_refused("colour", &[("command =", "colour = 1\ncommand =")]);
    }

    #[test]
    fn refuses_an_id_that_is_not_the_folder_name() {
        assert_refused("id", &[("\"cargo-target\"", "\"cargo\"")]);
    }

    #[test]
    fn refuses_a_rule_without_a_way_to_make_it_again() {
        let recipes = PROJECT.find("[[again]]").unwrap();
        let without = &PROJECT[..recipes];

        for toml in [without.to_owned(), format!("again = []\n{without}")] {
            let message = parse_project("cargo-target", &toml)
                .unwrap_err()
                .to_string();
            assert!(message.contains("`again`"), "{message}");
        }
    }

    #[test]
    fn refuses_an_empty_list_of_names() {
        assert_refused("folder.names", &[(NAMES, "names = []")]);
    }

    #[test]
    fn refuses_a_name_with_a_slash_or_a_star() {
        for name in ["a/target", "target/", "*", "target-*", "..", ""] {
            let to = format!("names = [\"{name}\"]");
            assert_refused("folder.names", &[(NAMES, &to)]);
        }
    }

    #[test]
    fn refuses_a_parent_where_none_can_be_named() {
        for (from, field) in [
            ("\"CACHEDIR.TAG\"", "folder.marks"),
            ("\".cargo-lock\"", "folder.known_folders_with"),
        ] {
            assert_refused(field, &[(from, "\"project/x\"")]);
        }
    }

    #[test]
    fn refuses_a_sign_that_is_not_one_level() {
        for sign in [
            "a/b/c", "/x", "a//", "*/x", "..", "a*b", "[a]", "", "\\u00e9",
        ] {
            let to = format!("\"{sign}\"");
            assert_refused("folder.beside", &[("\"Cargo.toml\"", &to)]);
        }
        assert_refused("folder.beside", &[("[\"Cargo.toml\"]", "[]")]);
    }

    #[test]
    fn refuses_a_part_of_a_folder_that_says_too_little() {
        for part in [
            "share/*",
            "share/*/",
            "*/man/",
            "sha*/man/",
            "a/b/c/",
            "../man/",
            "/man/",
        ] {
            let to = format!("\"{part}\"");
            assert_refused("folder.known", &[("\"share/man/\"", &to)]);
        }
    }

    #[test]
    fn refuses_a_sign_that_every_name_matches() {
        for (from, field) in [
            ("\"Cargo.toml\"", "folder.beside"),
            ("\"CACHEDIR.TAG\"", "folder.marks"),
            ("\"debug/\"", "folder.known"),
            ("\".cargo-lock\"", "folder.known_folders_with"),
        ] {
            for sign in ["\"*\"", "\"*/\"", "\"**\""] {
                assert_refused(field, &[(from, sign)]);
            }
        }
        assert_refused(
            "folder.beside",
            &[("project/build.properties", "project/*")],
        );
    }

    #[test]
    fn refuses_a_rule_that_goes_by_the_name_alone() {
        let beside = "beside = [[\"Cargo.toml\"], [\"app/\", \"project/build.properties\"]]\n";
        let marks = "marks = [\"CACHEDIR.TAG\"]\n";
        for (beside_to, marks_to) in [("", ""), ("beside = []\n", "marks = []\n")] {
            let toml = changed(beside, beside_to).replacen(marks, marks_to, 1);

            let outcome = parse_project("cargo-target", &toml);

            let message = outcome.expect_err(&toml).to_string();
            assert!(message.contains("`beside` or `marks`"), "{message}");
        }
        for one in [beside, marks] {
            assert!(parse_project("cargo-target", &changed(one, "")).is_ok());
        }
    }

    #[test]
    fn refuses_known_folders_with_without_known() {
        let known = "known = [\"debug/\", \"scala-*\", \"share/man/\"]\n";
        assert_refused("folder.known_folders_with", &[(known, "")]);
    }

    #[test]
    fn refuses_a_folder_that_would_be_its_own_evidence() {
        for sign in ["\"target/\"", "\"targ*/\"", "\"project/target/\""] {
            let to = format!("\"Cargo.toml\", {sign}");
            assert_refused("folder.beside", &[("\"Cargo.toml\"", &to)]);
        }
        // A file of that name is something else than the folder.
        let toml = changed("\"Cargo.toml\"", "\"target\"");
        assert!(parse_project("cargo-target", &toml).is_ok());
    }

    #[test]
    fn refuses_two_recipes_that_differ_only_in_case() {
        let second = "file = \"Cargo.lock\"\nmark = \"CACHEDIR.TAG\"\nfolder = \"target\"\n";
        let copy = |file, mark| {
            format!(
                "{PROJECT}\n[[again]]\ncommand = \"c\"\nfile = \"{file}\"\nmark = \"{mark}\"\n\
                 folder = \"target\"\nsource = \"https://example.com\"\nverified = \"pending\"\n"
            )
        };
        assert!(PROJECT.contains(second));
        for (file, mark) in [
            ("cargo.lock", "CACHEDIR.TAG"),
            ("Cargo.lock", "cachedir.tag"),
        ] {
            let message = parse_project("cargo-target", &copy(file, mark))
                .expect_err(file)
                .to_string();
            assert!(message.contains("`again`"), "{message}");
        }
        assert!(parse_project("cargo-target", &copy("other.lock", "CACHEDIR.TAG")).is_ok());
    }

    #[test]
    fn refuses_two_recipes_for_the_same_file_mark_and_folder() {
        let second = "file = \"Cargo.lock\"\nmark = \"CACHEDIR.TAG\"\nfolder = \"target\"\n";
        assert_refused("`again`", &[(second, "")]);
    }

    /// The sample with a third recipe for the same file and mark as the second, and this line.
    fn with_a_third(names: &str, folder: &str) -> Result<ProjectRule, RuleError> {
        let third = format!(
            "\n[[again]]\ncommand = \"c\"\nfile = \"Cargo.lock\"\nmark = \"CACHEDIR.TAG\"\n\
             {folder}\nsource = \"https://example.com\"\nverified = \"pending\"\n"
        );
        let named = "command = \"cargo build\"\nfolder = \"target\"";
        let two = changed(NAMES, names).replacen("command = \"cargo build\"", named, 1);
        parse_project("cargo-target", &(two + &third))
    }

    #[test]
    fn takes_two_recipes_that_make_different_folders() {
        let both = "names = [\"target\", \"build\"]";
        let rule = with_a_third(both, "folder = \"build\"").unwrap();
        assert_eq!(rule.again.len(), 3);
        assert!(with_a_third(both, "folder = \"target\"").is_err());
    }

    // Nobody could tell which of the folders its command makes.
    #[test]
    fn refuses_a_recipe_without_a_folder_in_a_rule_for_several() {
        let both = "names = [\"target\", \"build\"]";
        let message = with_a_third(both, "").expect_err("accepted").to_string();
        assert!(message.contains("`again.folder`"), "{message}");
        assert!(with_a_third(NAMES, "").is_ok());
    }

    #[test]
    fn refuses_a_recipe_for_a_folder_that_the_rule_does_not_look_for() {
        let folder = "folder = \"target\"";
        for other in ["debug", "Target", "target/", "*", ""] {
            let to = format!("folder = \"{other}\"");
            assert_refused("again.folder", &[(folder, &to)]);
        }
    }

    #[test]
    fn refuses_a_source_that_is_no_https_address() {
        let source = "\"https://doc.rust-lang.org/cargo/commands/cargo-clean.html\"";
        for to in ["\"\"", "\"https://\"", "\"http://doc.rust-lang.org\""] {
            assert_refused("again.source", &[(source, to)]);
        }
    }

    #[test]
    fn refuses_every_other_bad_value() {
        assert_refused("again.verified", &[("\"pending\"", "\"yes\"")]);
        assert_refused("again.command", &[("\"cargo build\"", "\" \"")]);
        assert_refused("again.file", &[("\"Cargo.lock\"", "\"a/Cargo.lock\"")]);
        let mark = "mark = \"CACHEDIR.TAG\"";
        for bad in ["*", "deps-*/", "/", "", "a/b", "a/b/", "..", "../"] {
            assert_refused("again.mark", &[(mark, &format!("mark = \"{bad}\""))]);
        }
        assert_refused("text.made_by", &[("\"Cargo\"", "\"\"")]);
        assert_refused("safety.running", &[("[\"cargo\"]", "[]")]);
    }
}
