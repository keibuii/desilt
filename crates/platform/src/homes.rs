//! A home in a temporary folder with three caches and fake tools, for the tests of this crate.

use std::fs;
use std::path::{Path, PathBuf};

use desilt_core::plan::{Plan, Removal, build};
use desilt_core::ports::{PortError, RunningApps};
use desilt_core::rule::{self, Rule, RuleId};
use desilt_core::survey::survey;

use crate::MacPlatform;
use crate::tools::fakes::Fakes;

const TRASH_RULE: &str = r#"
id = "test-cache"
os = "macos"
tier = "safe"
action = "trash"
location.paths = ["{user_caches}/Test"]

[safety]
running = ["Test.app"]

[text]
name = "Test cache"
recreated_by = "Test"
cost = "Nothing"

[evidence]
source = "https://example.com/"
verified = "Test 1, macOS 27.3, 2026-12-26"
"#;

const NPM_RULE: &str = r#"
id = "npm-cache"
os = "macos"
tier = "safe"
action.command = { program = "npm", args = ["cache", "clean", "--force"], partial = false }
location.ask = { program = "npm", args = ["config", "get", "cache"], subdir = "_cacache" }

[safety]
running = ["npm"]

[text]
name = "npm cache"
recreated_by = "Test"
cost = "Nothing"

[evidence]
source = "https://example.com/"
verified = "Test 1, macOS 27.3, 2026-12-26"
"#;

const PNPM_RULE: &str = r#"
id = "pnpm-store"
os = "macos"
tier = "safe"
action.command = { program = "pnpm", args = ["store", "prune"], partial = true }
location.ask = { program = "pnpm", args = ["store", "path"] }

[safety]
running = ["pnpm"]
precheck = "pnpm-12.23-or-later"

[text]
name = "pnpm store"
recreated_by = "Test"
cost = "Nothing"

[evidence]
source = "https://example.com/"
verified = "Test 1, macOS 27.3, 2026-12-26"
"#;

struct NothingRuns;

impl RunningApps for NothingRuns {
    fn any_running(&self, _: &[String]) -> Result<bool, PortError> {
        Ok(false)
    }

    fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
        Ok(false)
    }

    fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
        Ok(false)
    }
}

pub(crate) struct Home {
    pub(crate) fakes: Fakes,
    pub(crate) platform: MacPlatform,
}

impl Home {
    /// The only folder that tools are looked for in holds the fake ones, so that the
    /// real `npm` and `pnpm` cannot be found.
    pub(crate) fn new() -> Home {
        let fakes = Fakes::new();
        for cached in ["Library/Caches/Test", ".npm/_cacache", "Library/pnpm/store"] {
            let folder = fakes.home.join(cached);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("entry"), "cached").unwrap();
        }
        fake_tool(&fakes, "npm", "config", ".npm");
        fake_tool(&fakes, "pnpm", "path", "Library/pnpm/store");
        let search_path = fakes.bin.clone().into_os_string();
        let platform = MacPlatform::new(&fakes.home, search_path).unwrap();
        let platform = platform.with_apps(Box::new(NothingRuns));
        for tool in ["npm", "pnpm"] {
            assert_eq!(platform.tool_path(tool), Ok(fakes.bin.join(tool)));
        }
        Home { fakes, platform }
    }

    /// One step for each of the three caches.
    pub(crate) fn plan(&self, removal: Removal) -> Plan {
        let rules: Vec<Rule> = [
            ("test-cache", TRASH_RULE),
            ("npm-cache", NPM_RULE),
            ("pnpm-store", PNPM_RULE),
        ]
        .map(|(id, text)| rule::parse(id, text).unwrap())
        .into();
        let policy = self.platform.policy();
        let found = survey(&rules, policy, &self.platform.read_ports(), &mut |_| {});
        let chosen: Vec<RuleId> = rules.iter().map(|rule| rule.id.clone()).collect();
        let plan = build(&found, &chosen, removal);
        assert_eq!(plan.steps().len(), 3, "{:?}", found.items);
        plan
    }

    pub(crate) fn path(&self, below_home: &str) -> PathBuf {
        self.fakes.home.join(below_home)
    }
}

/// Says its folder when asked with `question` among the first two arguments, and its version,
/// and else leaves a mark in home. It names both by their full paths, never through `HOME`.
fn fake_tool(fakes: &Fakes, name: &str, question: &str, folder: &str) {
    let home: &Path = &fakes.home;
    let folder = home.join(folder);
    let mark = home.join(format!("{name}-cleaned"));
    let body = format!(
        "case \"$1 $2\" in\n*{question}*) echo '{}' ;;\n*--version*) echo 12.23.0 ;;\n\
         *) echo \"$@\" > '{}' ;;\nesac",
        folder.display(),
        mark.display()
    );
    fakes.script(name, &body);
}
