//! Checks every rule and embeds it in the library. A bad rule fails the build.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

// The library's parser, compiled here as well. These files use each other only through `super`.
#[path = "src/rule"]
#[expect(dead_code, reason = "the build only needs to know that a rule parses")]
mod rule {
    pub mod check;
    pub mod file;
    pub mod pattern;
    pub mod project;
    pub mod project_file;
    pub mod types;
}

/// Holds a folder for each kind of rule, with one folder for each rule in it. Cargo scans it all,
/// so anything new reruns this script.
const RULES: &str = "../../rules";

/// Reads one rule file with the parser of its kind.
type Check = fn(&str, &str) -> Result<(), rule::check::RuleError>;

/// Each kind of rule: its folder in [`RULES`], the table it goes into and its parser.
const KINDS: [(&str, &str, Check); 2] = [
    ("macos", "TEXTS", |folder, text| {
        rule::file::parse(folder, text).map(drop)
    }),
    ("projects", "PROJECT_TEXTS", |folder, text| {
        rule::project_file::parse_project(folder, text).map(drop)
    }),
];

fn main() {
    println!("cargo::rerun-if-changed={RULES}");
    // Every rule is checked before the build fails, so that all problems show at once.
    match build_tables() {
        Ok(tables) => write_tables(&tables),
        Err(problems) => problems.iter().for_each(|problem| report(problem)),
    }
}

/// `cargo::error` takes one line, while a TOML error spans several.
fn report(problem: &str) {
    let lines: Vec<&str> = problem.lines().map(str::trim).collect();
    // A name or value with a control character in it must not rewrite the line in a terminal.
    let line: String = lines.join(" ").chars().map(escape_control).collect();
    println!("cargo::error={line}");
}

fn escape_control(c: char) -> String {
    if c.is_control() {
        c.escape_default().to_string()
    } else {
        c.to_string()
    }
}

/// The Rust source of the tables, or what is wrong with each bad rule.
fn build_tables() -> Result<String, Vec<String>> {
    let rules = find_rules().map_err(|problem| vec![problem])?;
    let mut problems = find_stray_entries(&rules).map_err(|problem| vec![problem])?;
    let mut tables = String::new();
    let mut ids = Vec::new();
    for (kind, table, check) in KINDS {
        let (folders, misplaced) =
            find_rule_folders(&rules.join(kind)).map_err(|problem| vec![problem])?;
        problems.extend(misplaced);
        ids.extend(
            folders
                .iter()
                .filter_map(|folder| folder.file_name())
                .map(ToOwned::to_owned),
        );
        tables.push_str(&build_table(table, &folders, check, &mut problems));
    }
    problems.extend(find_shared_ids(ids));
    if problems.is_empty() {
        Ok(tables)
    } else {
        Err(problems)
    }
}

/// The folder [`RULES`], resolved so that messages name a file without `../..` in the middle.
fn find_rules() -> Result<PathBuf, String> {
    let manifest = env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?;
    let rules = Path::new(&manifest).join(RULES);
    fs::canonicalize(&rules).map_err(|e| format!("{}: {e}", rules.display()))
}

/// What is wrong with anything beside the folders of [`KINDS`].
fn find_stray_entries(rules: &Path) -> Result<Vec<String>, String> {
    let is_kind = |path: &Path| KINDS.iter().any(|(kind, ..)| *path == rules.join(kind));
    let entries = list_entries(rules)?.into_iter();
    let stray = entries.filter(|path| !is_kind(path) && !is_hidden(path));
    Ok(stray.map(|path| describe_misplaced(&path)).collect())
}

/// The absolute path of every rule folder of one kind, and what is wrong with anything else there.
fn find_rule_folders(kind: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let (folders, others): (Vec<_>, Vec<_>) =
        list_entries(kind)?.into_iter().partition(|p| p.is_dir());
    let misplaced = others.iter().filter(|path| !is_hidden(path));
    let problems = misplaced.map(|path| describe_misplaced(path)).collect();
    Ok((folders, problems))
}

fn build_table(
    name: &str,
    folders: &[PathBuf],
    check: Check,
    problems: &mut Vec<String>,
) -> String {
    let mut entries = String::new();
    for folder in folders {
        match embed_rule(folder, check) {
            Ok(entry) => entries.push_str(&entry),
            Err(problem) => problems.push(problem),
        }
    }
    format!("const {name}: &[(&str, &str)] = &[\n{entries}];\n")
}

/// One id names one rule, of whatever kind: the user picks and reads about a rule by it.
fn find_shared_ids(mut ids: Vec<OsString>) -> Vec<String> {
    ids.sort();
    let shared = ids.windows(2).filter(|pair| pair[0] == pair[1]);
    let describe = |pair: &[OsString]| {
        let id = pair[0].display();
        format!("`{id}` names both a cache rule and a project rule; rename one of the folders")
    };
    shared.map(describe).collect()
}

/// Everything in `folder`, sorted by name.
fn list_entries(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let unreadable = |e: std::io::Error| format!("{}: {e}", folder.display());
    let found = fs::read_dir(folder).map_err(unreadable)?;
    let paths = found.map(|entry| entry.map(|entry| entry.path()));
    let mut paths: Vec<PathBuf> = paths.collect::<Result<_, _>>().map_err(unreadable)?;
    paths.sort();
    Ok(paths)
}

/// Whether the name starts with a dot, such as `.DS_Store`.
fn is_hidden(path: &Path) -> bool {
    let name = path.file_name();
    name.is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
}

fn describe_misplaced(path: &Path) -> String {
    let path = path.display();
    let places = "`rules/macos/<id>/rule.toml` or `rules/projects/<id>/rule.toml`";
    format!("{path}: not a rule folder; put the rule in {places}")
}

/// One line of the table, after the rule in `folder` passed every check.
fn embed_rule(folder: &Path, check: Check) -> Result<String, String> {
    let path = folder.join("rule.toml");
    let problem = |reason: String| format!("{}: {reason}", path.display());
    let name = folder.file_name().and_then(|name| name.to_str());
    let name = name.ok_or_else(|| problem("the folder name is not UTF-8".to_owned()))?;
    let text = fs::read_to_string(&path).map_err(|e| problem(e.to_string()))?;
    check(name, &text).map_err(|e| problem(e.to_string()))?;
    let source = path.to_str();
    let source = source.ok_or_else(|| problem("the path is not UTF-8".to_owned()))?;
    Ok(format!("    ({name:?}, include_str!({source:?})),\n"))
}

fn write_tables(tables: &str) {
    let written = env::var("OUT_DIR")
        .map_err(|e| e.to_string())
        .and_then(|out| {
            fs::write(Path::new(&out).join("rules.rs"), tables).map_err(|e| e.to_string())
        });
    if let Err(reason) = written {
        report(&format!("cannot write the rule tables: {reason}"));
    }
}
