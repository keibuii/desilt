//! Talks to the operating system. Never decides what may be removed.

#![deny(clippy::print_stdout, clippy::print_stderr)]

#[cfg(test)]
#[cfg(target_os = "macos")]
pub(crate) mod homes;
#[cfg(target_os = "macos")]
pub(crate) mod journal;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod remover;
#[cfg(target_os = "macos")]
pub(crate) mod tools;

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
use desilt_core::APP_NAME;
#[cfg(target_os = "macos")]
use desilt_core::guard::{Policy, Refusal, check_project_root};
#[cfg(target_os = "macos")]
use desilt_core::ports::{PathInspector, PortError, ReadPorts, RunningApps, WritePorts};

#[cfg(target_os = "macos")]
use crate::journal::FileJournal;
#[cfg(target_os = "macos")]
use crate::macos::{
    account::account_home,
    apps::MacApps,
    git::MacGit,
    locator::MacLocator,
    meter::MacMeter,
    paths::{MacPaths, effective_user, policy_for},
    port_error,
    prechecks::{MacPrechecks, go_cache, uv_config_files},
    projects::MacProjects,
    space::MacSpace,
};
#[cfg(target_os = "macos")]
use crate::remover::FsRemover;
#[cfg(target_os = "macos")]
use crate::tools::Tools;

/// The folder for logs, below home. The log of removals is in one named after the program.
#[cfg(target_os = "macos")]
const LOGS: &str = "Library/Logs";

/// The ports that only read, and that nothing swaps.
#[cfg(target_os = "macos")]
struct Readers {
    paths: MacPaths,
    locator: MacLocator,
    projects: MacProjects,
    meter: MacMeter,
    space: MacSpace,
    prechecks: MacPrechecks,
    git: MacGit,
}

/// Why build folders cannot be looked for in a folder that the user named. Each has the path as
/// it was typed.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootError {
    /// It is not there, is not a folder, or cannot be looked at.
    Unreadable(PathBuf, PortError),
    /// The guard keeps it out.
    Refused(PathBuf, Refusal),
}

/// Every port of one home folder on this Mac, and the policy that goes with them.
#[cfg(target_os = "macos")]
pub struct MacPlatform {
    policy: Policy,
    readers: Readers,
    apps: Box<dyn RunningApps>,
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
        let readers = Readers {
            paths: MacPaths { home: home.clone() },
            locator: MacLocator {
                home: home.clone(),
                tools: tools.clone(),
            },
            projects: MacProjects::default(),
            meter: MacMeter::default(),
            prechecks: prechecks(&home, tools.clone()),
            git: MacGit {
                tools: tools.clone(),
            },
            space: MacSpace { home, tools },
        };
        Ok(MacPlatform {
            readers,
            apps: Box::new(MacApps),
            account_home: account_home(),
            policy,
        })
    }

    /// For tests: a program that a rule names, such as `cargo`, may well run while they do.
    pub fn with_apps(mut self, apps: Box<dyn RunningApps>) -> Self {
        self.apps = apps;
        self
    }

    /// What the guard holds every path against during the scan. Cleaning takes
    /// [`Writers::policy`], which is read again.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The policy with these folders as project roots, each as the disk spells it. A relative
    /// one is taken from the current folder.
    pub fn policy_with_projects(&self, typed: &[PathBuf]) -> Result<Policy, RootError> {
        let roots = typed.iter().map(|typed| self.project_root(typed));
        Ok(Policy {
            project_roots: roots.collect::<Result<_, _>>()?,
            ..self.policy.clone()
        })
    }

    /// The folder that `typed` leads to, when build folders may be looked for in it.
    fn project_root(&self, typed: &Path) -> Result<PathBuf, RootError> {
        let unreadable = |error| RootError::Unreadable(typed.to_owned(), error);
        // The guard refuses a link. This one was named by the user, so what counts is the
        // folder that it leads to, wherever that is.
        let real = fs::canonicalize(typed).map_err(|error| unreadable(port_error(error)))?;
        if !real.is_dir() {
            let text = "it is not a folder";
            return Err(unreadable(PortError::Other(text.to_owned())));
        }
        let facts = self.readers.paths.facts(&real).map_err(unreadable)?;
        check_project_root(&facts, &self.policy)
            .map_err(|refusal| RootError::Refused(typed.to_owned(), refusal))?;
        Ok(facts.path)
    }

    /// The file that would be run for `program`, to be shown before it is.
    pub fn tool_path(&self, program: &str) -> Result<PathBuf, PortError> {
        self.readers.locator.tools.resolve(program)
    }

    /// Everything that may change the disk, and the policy as it is now. To be called once the
    /// user has confirmed. Opens the log, which is made when it is missing.
    ///
    /// Refused when run as root. A debug build also refuses the home of the account, so that
    /// no run during development can remove anything of the user's.
    pub fn open_writers(&self) -> Result<Writers, PortError> {
        self.open_writers_as(effective_user(), &[])
    }

    /// Like [`MacPlatform::open_writers`], with the roots of a policy that
    /// [`MacPlatform::policy_with_projects`] made. Refused when one of them may not be a root
    /// any more.
    pub fn open_project_writers(&self, roots: &[PathBuf]) -> Result<Writers, PortError> {
        self.open_writers_as(effective_user(), roots)
    }

    /// [`MacPlatform::open_writers`] for a process that has the rights of `user`.
    fn open_writers_as(&self, user: u32, roots: &[PathBuf]) -> Result<Writers, PortError> {
        // Before anything is created: a log that root made could not be opened again.
        if user == 0 {
            let text = format!("{APP_NAME} removes nothing when run as root; run it without sudo");
            return Err(PortError::Other(text));
        }
        if cfg!(debug_assertions) {
            // Before anything is created.
            refuse_the_accounts_home(&self.policy.home, &self.account_home)?;
        }
        // Read again: what is protected may have changed since the scan.
        let mut policy = policy_for(&self.policy.home)?;
        policy.project_roots = self.roots_checked_again(roots, &policy)?;
        let journal = FileJournal::open(&policy.home.join(LOGS).join(APP_NAME))?;
        Ok(Writers {
            policy,
            remover: FsRemover,
            tools: self.readers.locator.tools.clone(),
            journal,
        })
    }

    /// The roots, held against the policy as it is now. They are spelled as the disk had them,
    /// so one that is reached through a link has been replaced.
    fn roots_checked_again(
        &self,
        roots: &[PathBuf],
        policy: &Policy,
    ) -> Result<Vec<PathBuf>, PortError> {
        let check = |root: &PathBuf| {
            let refused = |reason: &str| {
                let text = format!("nothing was removed, as `{}` {reason}", root.display());
                PortError::Other(text)
            };
            let facts = self.readers.paths.facts(root);
            let facts = facts.map_err(|error| refused(&format!("cannot be checked: {error}")))?;
            check_project_root(&facts, policy)
                .map_err(|_| refused("may not be searched for build folders any more"))?;
            Ok(facts.path)
        };
        roots.iter().map(check).collect()
    }

    /// What `survey` reads through.
    pub fn read_ports(&self) -> ReadPorts<'_> {
        ReadPorts {
            paths: &self.readers.paths,
            locator: &self.readers.locator,
            projects: &self.readers.projects,
            meter: &self.readers.meter,
            apps: self.apps.as_ref(),
            space: &self.readers.space,
            prechecks: &self.readers.prechecks,
            git: &self.readers.git,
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
/// [`MacPlatform::open_writers`] and [`MacPlatform::open_project_writers`] make one.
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
fn prechecks(home: &Path, tools: Tools) -> MacPrechecks {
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
        go_cache: go_cache(home, env::var_os("GOCACHE").as_deref()),
        tools,
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use desilt_core::clean::{Status, execute};
    use desilt_core::guard::Policy;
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

        let opened = home.platform.open_writers_as(0, &[]);

        let message = opened.err().unwrap().to_string();
        assert!(message.contains("without sudo"), "{message}");
        assert!(!home.path("Library/Logs").exists());
        assert!(home.platform.open_writers_as(501, &[]).is_ok());
    }

    /// A home with a project in `code`, and the policy of a search there.
    fn with_projects() -> (Home, Policy) {
        let home = Home::new();
        fs::create_dir_all(home.path("code/app")).unwrap();
        let typed = [home.path("code")];
        let policy = home.platform.policy_with_projects(&typed).unwrap();
        (home, policy)
    }

    #[test]
    fn project_writers_come_with_the_roots_in_a_policy_read_after_the_scan() {
        let (home, scanned) = with_projects();
        let real = home.path("elsewhere/documents");
        fs::create_dir_all(&real).unwrap();
        symlink(&real, home.path("Documents")).unwrap();

        let roots = &scanned.project_roots;
        let writers = home.platform.open_project_writers(roots).unwrap();

        assert_eq!(writers.policy().project_roots, [home.path("code")]);
        assert!(writers.policy().protected.contains(&real));
        assert!(home.path(LOG).exists());
        let for_caches = home.platform.open_writers().unwrap();
        assert!(for_caches.policy().project_roots.is_empty());
    }

    /// Project writers are refused after `change`, naming the root, and no log is made.
    fn assert_root_refused(change: impl Fn(&Home)) {
        let (home, scanned) = with_projects();
        change(&home);

        let opened = home.platform.open_project_writers(&scanned.project_roots);

        let message = opened.err().unwrap().to_string();
        let root = home.path("code").display().to_string();
        assert!(message.contains(&root), "{message}");
        assert!(!home.path("Library/Logs").exists());
    }

    #[expect(clippy::disallowed_methods, reason = "moves the test's own folder")]
    fn move_code_away(home: &Home) {
        fs::rename(home.path("code"), home.path("moved")).unwrap();
    }

    #[test]
    fn checks_the_roots_again_before_project_writers_are_opened() {
        // A link in the place of the root, even to the very folder that was searched.
        assert_root_refused(|home| {
            move_code_away(home);
            symlink(home.path("moved"), home.path("code")).unwrap();
        });
        assert_root_refused(move_code_away);
        // The user's documents are in there now.
        assert_root_refused(|home| symlink(home.path("code"), home.path("Documents")).unwrap());
    }

    #[test]
    fn checks_every_root_again() {
        let (home, _) = with_projects();
        let roots = [home.path("code"), home.path("Library/Keychains")];
        fs::create_dir_all(&roots[1]).unwrap();

        assert!(home.platform.open_project_writers(&roots).is_err());

        assert!(home.platform.open_project_writers(&roots[..1]).is_ok());
    }

    #[test]
    fn opens_no_project_writers_as_root() {
        let (home, scanned) = with_projects();

        let opened = home.platform.open_writers_as(0, &scanned.project_roots);

        let message = opened.err().unwrap().to_string();
        assert!(message.contains("without sudo"), "{message}");
        assert!(!home.path("Library/Logs").exists());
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
            let for_projects = home.platform.open_project_writers(&[]);

            assert!(opened.is_err() && for_projects.is_err(), "{account:?}");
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
