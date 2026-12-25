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

/// A folder here holds one rule. Cargo scans it all, so a new folder also reruns this script.
const RULES: &str = "../../rules/macos";

fn main() {
    println!("cargo::rerun-if-changed={RULES}");
    // Every rule is checked before the build fails, so that all problems show at once.
    match table() {
        Ok(table) => write_table(&table),
        Err(problems) => problems.iter().for_each(|problem| report(problem)),
    }
}

/// `cargo::error` takes one line, while a TOML error spans several.
fn report(problem: &str) {
    let lines: Vec<&str> = problem.lines().map(str::trim).collect();
    println!("cargo::error={}", lines.join(" "));
}

/// The Rust source of `TEXTS`, or what is wrong with each bad rule.
fn table() -> Result<String, Vec<String>> {
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    for folder in rule_folders().map_err(|problem| vec![problem])? {
        match entry(&folder) {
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

/// The absolute path of every rule folder, sorted by name.
fn rule_folders() -> Result<Vec<PathBuf>, String> {
    let manifest = env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?;
    let rules = Path::new(&manifest).join(RULES);
    let unreadable = |e: std::io::Error| format!("{}: {e}", rules.display());
    // Resolved, so that messages name the file without `../..` in the middle.
    let rules = fs::canonicalize(&rules).map_err(unreadable)?;
    let unreadable = |e: std::io::Error| format!("{}: {e}", rules.display());
    let mut folders = Vec::new();
    for found in fs::read_dir(&rules).map_err(unreadable)? {
        let path = found.map_err(unreadable)?.path();
        if path.is_dir() {
            folders.push(path);
        }
    }
    folders.sort();
    Ok(folders)
}

/// One line of the table, after the rule in `folder` passed every check.
fn entry(folder: &Path) -> Result<String, String> {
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
