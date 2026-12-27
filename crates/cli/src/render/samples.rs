//! Build folders that were never on any disk, for the tests of what is printed about them.

use std::path::{Path, PathBuf};

use desilt_core::guard::{FileIdentity, PathFacts, Policy, approve_build_folder};
use desilt_core::projects::{BuildFolder, Repository};
use desilt_core::rule::{ProjectRule, parse_project};
use desilt_core::survey::Target;
use desilt_core::usage::{Bytes, FileRecord, Usage};

pub const HOME: &str = "/Users/u";
/// The folder that the user named.
pub const ROOT: &str = "/Users/u/code";

/// The rule about folders called as `path` ends, with what its sentences name.
fn rule(path: &Path) -> ProjectRule {
    let name = path.file_name().unwrap().to_str().unwrap();
    let (id, made_by, running, command) = match name {
        "target" => (
            "cargo-target",
            "Cargo",
            r#""cargo", "rustc""#,
            "cargo build",
        ),
        "node_modules" => ("node-modules", "npm", r#""node""#, "npm ci"),
        ".next" => ("next-build", "Next.js", r#""node""#, "next build"),
        ".venv" => ("python-venv", "Python", r#""python3""#, "uv sync"),
        other => panic!("no sample rule for {other}"),
    };
    let text = format!(
        r#"
id = "{id}"

[folder]
names = ["{name}"]
marks = ["mark"]

[safety]
running = [{running}]

[text]
name = "A build folder"
made_by = "{made_by}"
recreated_by = "It is built again"
cost = "The next build takes longer"

[[again]]
command = "{command}"
source = "https://example.com"
verified = "Tool 1.0, macOS 27, 2026-12-27"
"#
    );
    parse_project(id, &text).unwrap()
}

/// `bytes` that nothing shares, in one file. The size is its inode too, so give each its own.
pub fn alone(bytes: u64) -> Usage {
    let mut usage = Usage::default();
    usage.add(&FileRecord {
        inode: bytes,
        links: 1,
        allocated: Bytes(bytes),
        private: Some(Bytes(bytes)),
        clone: None,
    });
    usage
}

/// A folder at `path` in [`ROOT`] that may be selected. It is in a repository.
pub fn folder(path: &str, usage: Usage) -> BuildFolder {
    let path = Path::new(ROOT).join(path);
    let policy = Policy {
        home: PathBuf::from(HOME),
        home_device: 1,
        protected: Vec::new(),
        cache_roots: Vec::new(),
        cache_folders: Vec::new(),
        project_roots: vec![PathBuf::from(ROOT)],
    };
    let facts = PathFacts {
        path: path.clone(),
        identity: FileIdentity {
            device: 1,
            inode: 1,
        },
        crosses_symlink: false,
        owned_by_user: true,
    };
    let rule = rule(&path);
    BuildFolder {
        recipe: rule.again.first().cloned(),
        rule,
        target: Some(Target {
            path: approve_build_folder(facts, &policy).unwrap(),
            usage,
            unreadable: 0,
        }),
        repository: Repository::At(path.parent().unwrap().to_owned()),
        path,
        last_changed: None,
        hold: None,
    }
}
