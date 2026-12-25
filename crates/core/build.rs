//! Checks every rule and embeds it in the library. A bad rule fails the build.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

// The library's parser, compiled here as well. These files use each other only through `super`.
#[path = "src/rule"]
#[expect(dead_code, reason = "the build only needs to know that a rule parses")]
mod rule {
    pub mod check;
    pub mod file;
    pub mod pattern;
    pub mod types;
}

/// `macos` in here holds one folder for each rule. Cargo scans it all, so anything new reruns this
/// script.
const RULES: &str = "../../rules";

fn main() {
    println!("cargo::rerun-if-changed={RULES}");
    // Every rule is checked before the build fails, so that all problems show at once.
    match build_table() {
        Ok(table) => write_table(&table),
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

/// The Rust source of `TEXTS`, or what is wrong with each bad rule.
fn build_table() -> Result<String, Vec<String>> {
    let (folders, mut problems) = find_rule_folders().map_err(|problem| vec![problem])?;
    let mut entries = Vec::new();
    for folder in folders {
        match embed_rule(&folder) {
            Ok(entry) => entries.push(entry),
            Err(problem) => problems.push(problem),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let entries = entries.concat();
    Ok(format!("const TEXTS: &[(&str, &str)] = &[\n{entries}];\n"))
}

/// The absolute path of every rule folder, and what is wrong with anything else found there.
fn find_rule_folders() -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let manifest = env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?;
    let rules = Path::new(&manifest).join(RULES);
    // Resolved, so that messages name the file without `../..` in the middle.
    let rules = fs::canonicalize(&rules).map_err(|e| format!("{}: {e}", rules.display()))?;
    let macos = rules.join("macos");
    let (folders, mut misplaced): (Vec<_>, Vec<_>) =
        list_entries(&macos)?.into_iter().partition(|p| p.is_dir());
    misplaced.retain(|path| !is_hidden(path));
    let beside_macos = list_entries(&rules)?.into_iter();
    misplaced.extend(beside_macos.filter(|path| *path != macos && !is_hidden(path)));
    let problems = misplaced.iter().map(|path| describe_misplaced(path));
    Ok((folders, problems.collect()))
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
    format!("{path}: not a rule folder; put the rule in `rules/macos/<id>/rule.toml`")
}

/// One line of the table, after the rule in `folder` passed every check.
fn embed_rule(folder: &Path) -> Result<String, String> {
    let path = folder.join("rule.toml");
    let problem = |reason: String| format!("{}: {reason}", path.display());
    let name = folder.file_name().and_then(|name| name.to_str());
    let name = name.ok_or_else(|| problem("the folder name is not UTF-8".to_owned()))?;
    let text = fs::read_to_string(&path).map_err(|e| problem(e.to_string()))?;
    rule::file::parse(name, &text).map_err(|e| problem(e.to_string()))?;
    let source = path.to_str();
    let source = source.ok_or_else(|| problem("the path is not UTF-8".to_owned()))?;
    Ok(format!("    ({name:?}, include_str!({source:?})),\n"))
}

fn write_table(table: &str) {
    let written = env::var("OUT_DIR")
        .map_err(|e| e.to_string())
        .and_then(|out| {
            fs::write(Path::new(&out).join("rules.rs"), table).map_err(|e| e.to_string())
        });
    if let Err(reason) = written {
        report(&format!("cannot write the rule table: {reason}"));
    }
}
