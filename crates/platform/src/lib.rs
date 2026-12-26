//! Talks to the operating system. Never decides what may be removed.

#![deny(clippy::print_stdout, clippy::print_stderr)]

#[cfg(target_os = "macos")]
pub mod journal;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod remover;
#[cfg(target_os = "macos")]
pub mod tools;

#[cfg(target_os = "macos")]
use std::env;
#[cfg(target_os = "macos")]
use std::ffi::OsString;
#[cfg(target_os = "macos")]
use std::fs;
#[cfg(target_os = "macos")]
use std::io;
#[cfg(target_os = "macos")]
use std::os::unix::fs::MetadataExt;
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
use desilt_core::guard::Policy;
#[cfg(target_os = "macos")]
use desilt_core::ports::{PortError, ReadPorts, RunningApps, WritePorts};

#[cfg(target_os = "macos")]
use crate::journal::FileJournal;
#[cfg(target_os = "macos")]
use crate::macos::{
    account::account_home,
    apps::MacApps,
    locator::MacLocator,
    meter::MacMeter,
    paths::{MacPaths, effective_user, policy_for},
    prechecks::{MacPrechecks, uv_config_files},
    space::MacSpace,
};
#[cfg(target_os = "macos")]
use crate::remover::FsRemover;
#[cfg(target_os = "macos")]
use crate::tools::Tools;

/// Where the log of removals is kept, below home.
#[cfg(target_os = "macos")]
const LOG_FOLDER: &str = "Library/Logs/desilt";

/// Every port of one home folder on this Mac, and the policy that goes with them.
#[cfg(target_os = "macos")]
pub struct MacPlatform {
    policy: Policy,
    paths: MacPaths,
    locator: MacLocator,
    meter: MacMeter,
    apps: Box<dyn RunningApps>,
    space: MacSpace,
    prechecks: MacPrechecks,
    /// From the user database, so that `HOME` cannot say what it is.
    account_home: Result<PathBuf, PortError>,
}

#[cfg(target_os = "macos")]
impl MacPlatform {
    /// Reads the environment, which nothing else here does. Tools are looked for in
    /// `search_path`. Every port gets the home as the policy spells it.
    pub fn new(home: &Path, search_path: OsString) -> Result<Self, PortError> {
        let policy = policy_for(home)?;
        let home = policy.home.clone();
        let tools = Tools {
            home: home.clone(),
            search_path,
        };
        Ok(MacPlatform {
            paths: MacPaths { home: home.clone() },
            locator: MacLocator {
                home: home.clone(),
                tools: tools.clone(),
            },
            meter: MacMeter::default(),
            apps: Box::new(MacApps),
            prechecks: prechecks(&home),
            space: MacSpace { home, tools },
            account_home: account_home(),
            policy,
        })
    }

    /// For tests: a program that a rule names, such as `cargo`, may well run while they do.
    pub fn with_apps(mut self, apps: Box<dyn RunningApps>) -> Self {
        self.apps = apps;
        self
    }

    /// What the guard holds every path against.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The file that would be run for `program`, to be shown before it is.
    pub fn tool_path(&self, program: &str) -> Result<PathBuf, PortError> {
        self.locator.tools.resolve(program)
    }

    /// Everything that may change the disk, and the policy as it is now. To be called once the
    /// user has confirmed. Opens the log, which is made when it is missing.
    ///
    /// Refused when run as root. A debug build also refuses the home of the account, so that
    /// no run during development can remove anything of the user's.
    pub fn open_writers(&self) -> Result<Writers, PortError> {
        self.open_writers_as(effective_user())
    }

    /// [`MacPlatform::open_writers`] for a process that has the rights of `user`.
    fn open_writers_as(&self, user: u32) -> Result<Writers, PortError> {
        // Before anything is created: a log that root made could not be opened again.
        if user == 0 {
            let text = "desilt removes nothing when run as root; run it again without sudo";
            return Err(PortError::Other(text.to_owned()));
        }
        if cfg!(debug_assertions) {
            // Before anything is created.
            refuse_the_accounts_home(&self.policy.home, &self.account_home)?;
        }
        // Read again: what is protected may have changed since the scan.
        let policy = policy_for(&self.policy.home)?;
        let journal = FileJournal::open(&policy.home.join(LOG_FOLDER))?;
        Ok(Writers {
            policy,
            remover: FsRemover,
            tools: self.locator.tools.clone(),
            journal,
        })
    }

    /// What `survey` reads through.
    pub fn read_ports(&self) -> ReadPorts<'_> {
        ReadPorts {
            paths: &self.paths,
            locator: &self.locator,
            meter: &self.meter,
            apps: self.apps.as_ref(),
            space: &self.space,
            prechecks: &self.prechecks,
        }
    }
}

/// Fails unless `home` is surely another folder than the home of the account. The same folder
/// can have two canonical paths, one of them through `/System/Volumes/Data`, so the volume and
/// inode are compared as well.
#[cfg(target_os = "macos")]
fn refuse_the_accounts_home(
    home: &Path,
    account_home: &Result<PathBuf, PortError>,
) -> Result<(), PortError> {
    let place = |path: &Path| {
        let path = fs::canonicalize(path)?;
        let metadata = fs::metadata(&path)?;
        Ok::<_, io::Error>((path, metadata.dev(), metadata.ino()))
    };
    let account = account_home.as_ref().ok().and_then(|path| place(path).ok());
    let is_another = match (place(home), account) {
        (Ok((home, device, inode)), Some(account)) => {
            home != account.0 && (device, inode) != (account.1, account.2)
        }
        _ => false,
    };
    if is_another {
        return Ok(());
    }
    let text = "a debug build removes nothing from the home of your account";
    Err(PortError::Other(text.to_owned()))
}

/// What changes the disk for one home, and the policy to clean it by. Only
/// [`MacPlatform::open_writers`] makes one.
#[cfg(target_os = "macos")]
pub struct Writers {
    policy: Policy,
    remover: FsRemover,
    tools: Tools,
    journal: FileJournal,
}

#[cfg(target_os = "macos")]
impl Writers {
    /// What `clean::execute` writes through.
    pub fn ports(&self) -> WritePorts<'_> {
        WritePorts {
            remover: &self.remover,
            tools: &self.tools,
            journal: &self.journal,
        }
    }

    /// What the guard holds every path against, as it was read when these were opened.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }
}

#[cfg(target_os = "macos")]
fn prechecks(home: &Path) -> MacPrechecks {
    let link_mode = env::var_os("UV_LINK_MODE");
    let [config_home, config_dirs, config_file] =
        ["XDG_CONFIG_HOME", "XDG_CONFIG_DIRS", "UV_CONFIG_FILE"].map(env::var_os);
    MacPrechecks {
        env_link_mode: link_mode.map(|mode| mode.to_string_lossy().into_owned()),
        config_files: uv_config_files(
            home,
            config_home.as_deref(),
            config_dirs.as_deref(),
            config_file.as_deref(),
        ),
    }
}

/// A home in a temporary folder with three caches and fake tools, for the tests of this crate.
#[cfg(test)]
#[cfg(target_os = "macos")]
pub(crate) mod homes {
    use std::fs;
    use std::path::{Path, PathBuf};

    use desilt_core::plan::{Plan, Removal, build};
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Rule, RuleId};
    use desilt_core::survey::survey;

    use super::MacPlatform;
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

    /// Says its folder when asked with `question` among the first two arguments, and else
    /// leaves a mark in home. It names both by their full paths, never through `HOME`.
    fn fake_tool(fakes: &Fakes, name: &str, question: &str, folder: &str) {
        let home: &Path = &fakes.home;
        let folder = home.join(folder);
        let mark = home.join(format!("{name}-cleaned"));
        let body = format!(
            "case \"$1 $2\" in\n*{question}*) echo '{}' ;;\n*) echo \"$@\" > '{}' ;;\nesac",
            folder.display(),
            mark.display()
        );
        fakes.script(name, &body);
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use desilt_core::clean::{Status, execute};
    use desilt_core::plan::Removal;
    use desilt_core::ports::PortError;
    use serde_json::Value;

    use crate::homes::Home;

    const LOG: &str = "Library/Logs/desilt/operations.jsonl";

    #[test]
    fn writers_come_with_a_policy_read_after_the_scan() {
        let home = Home::new();
        let _scanned = home.plan(Removal::Permanent);
        let real = home.path("elsewhere/documents");
        fs::create_dir_all(&real).unwrap();
        symlink(&real, home.path("Documents")).unwrap();

        let writers = home.platform.open_writers().unwrap();

        assert!(writers.policy().protected.contains(&real));
        assert!(!home.platform.policy().protected.contains(&real));
    }

    #[test]
    fn writes_nothing_when_run_as_root() {
        let home = Home::new();

        let opened = home.platform.open_writers_as(0);

        let message = opened.err().unwrap().to_string();
        assert!(message.contains("without sudo"), "{message}");
        assert!(!home.path("Library/Logs").exists());
        assert!(home.platform.open_writers_as(501).is_ok());
    }

    // The account's home is the test's own, so that nothing is written to the real one if
    // this lock is broken.
    #[cfg(debug_assertions)]
    #[test]
    fn debug_builds_refuse_to_open_writers_for_the_real_home() {
        let mut home = Home::new();
        let own = home.fakes.home.clone();
        let link = home.fakes.temp.path().join("link");
        symlink(&own, &link).unwrap();
        // The same folder by the spelling of the volume that it is on, which stays as it is.
        let data = Path::new("/System/Volumes/Data").join(own.strip_prefix("/").unwrap());
        assert!(data.is_dir() && fs::canonicalize(&data).unwrap() != own);
        let accounts = [
            Ok(own.clone()),
            Ok(link),
            Ok(data),
            Ok(own.join("missing")),
            Err(PortError::Denied),
        ];
        for account in accounts {
            home.platform.account_home = account.clone();

            let opened = home.platform.open_writers();

            assert!(opened.is_err(), "{account:?}");
            assert!(!home.path("Library/Logs").exists(), "{account:?}");
        }
    }

    // One cache is deleted and two are cleaned by their fake tools, and all of it is logged.
    #[test]
    fn writers_reach_the_remover_the_tools_and_the_log() {
        let home = Home::new();
        let plan = home.plan(Removal::Permanent);
        let writers = home.platform.open_writers().unwrap();
        let read = home.platform.read_ports();

        let outcomes = execute(plan, writers.policy(), &read, &writers.ports());

        for outcome in &outcomes {
            assert_eq!(outcome.status, Status::Done, "{}", outcome.rule.0);
        }
        assert!(!home.path("Library/Caches/Test/entry").exists());
        let said = |mark: &str| fs::read_to_string(home.path(mark)).unwrap();
        assert_eq!(said("npm-cleaned"), "cache clean --force\n");
        assert_eq!(said("pnpm-cleaned"), "store prune\n");
        let log = fs::read_to_string(home.path(LOG)).unwrap();
        let events: Vec<(String, Value)> = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .map(|line| (line["event"].as_str().unwrap().to_owned(), line))
            .collect();
        let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["started", "finished"].repeat(3));
        assert_eq!(events[0].1["operation"], "delete");
        assert_eq!(events[1].1["status"], "done");
    }
}
