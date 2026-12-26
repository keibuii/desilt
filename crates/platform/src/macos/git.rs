//! Asks Git about folders.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use desilt_core::ports::{Git, PortError};

use super::port_error;
use crate::tools::{Question, Tools};

/// How long Git may take to answer.
const LIMIT: Duration = Duration::from_secs(10);
/// What Git is asked, after `-C <repository>` and before the folders: the command of section 4.3
/// of the design. `core.fsmonitor` may name any program in the settings of a repository, which
/// Git would run. The pathspecs are literal, so that `*` or `[` in a name is no pattern.
const LS_FILES: &[&str] = &[
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "ls-files",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
    "--directory",
    "--no-empty-directory",
    "--",
];
/// Git takes no lock to refresh its index, and does not fetch what a partial clone lacks, which
/// would run programs that the settings of the repository name.
const VARIABLES: &[(&str, &str)] = &[("GIT_OPTIONAL_LOCKS", "0"), ("GIT_NO_LAZY_FETCH", "1")];
/// Folders, separated by `:`, above which Git does not look for a repository.
const CEILING: &str = "GIT_CEILING_DIRECTORIES";

/// The `git` that the search path leads to. It gets none of the `GIT_` variables that this
/// program was started with, which could point it at another repository or index. The settings
/// of the user do count, as their ignore file does.
pub struct MacGit {
    pub tools: Tools,
}

impl Git for MacGit {
    fn repository_of(&self, folder: &Path) -> Result<Option<PathBuf>, PortError> {
        for around in folder.ancestors().skip(1) {
            match fs::symlink_metadata(around.join(".git")) {
                Ok(_) => return Ok(Some(around.to_owned())),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(port_error(error)),
            }
        }
        Ok(None)
    }

    fn sees_any(&self, repository: &Path, folders: &[PathBuf]) -> Result<bool, PortError> {
        // Without a folder, Git would answer for the whole repository.
        if folders.is_empty() {
            return Ok(false);
        }
        check_spelling(repository, folders)?;
        let mut args: Vec<OsString> = vec!["-C".into(), repository.into()];
        args.extend(LS_FILES.iter().map(OsString::from));
        args.extend(folders.iter().map(OsString::from));
        let mut with: Vec<(&str, &OsStr)> = VARIABLES
            .iter()
            .map(|&(name, value)| (name, OsStr::new(value)))
            .collect();
        if let Some(above) = ceiling(repository)? {
            with.push((CEILING, above));
        }
        let question = Question {
            program: "git",
            args: &args,
            without: &inherited_from_git(env::vars_os().map(|(name, _)| name)),
            with: &with,
        };
        self.tools.prints_anything(&question, LIMIT)
    }
}

/// Fails unless the repository and each folder are spelled as the disk has them, with no link
/// on the way, and each folder lies below the repository. What Git prints is held against these
/// paths, and another spelling of one would find nothing.
fn check_spelling(repository: &Path, folders: &[PathBuf]) -> Result<(), PortError> {
    let as_on_disk = |path: &Path| {
        let real = fs::canonicalize(path).map_err(port_error)?;
        if real.as_os_str() == path.as_os_str() {
            return Ok(());
        }
        let text = "Git cannot be asked about a path that is spelled otherwise on the disk";
        Err(PortError::Other(text.to_owned()))
    };
    as_on_disk(repository)?;
    for folder in folders {
        as_on_disk(folder)?;
        if folder == repository || !folder.starts_with(repository) {
            let text = "Git cannot be asked about a folder that is not in the repository";
            return Err(PortError::Other(text.to_owned()));
        }
    }
    Ok(())
}

/// Where Git is to stop, so that it answers for `repository` or not at all: it passes over a
/// `.git` that is no repository, and would then answer from one further up. `None` for `/`, with
/// nothing above it.
fn ceiling(repository: &Path) -> Result<Option<&OsStr>, PortError> {
    let above = repository.parent().map(Path::as_os_str);
    if above.is_some_and(|above| above.as_bytes().contains(&b':')) {
        let text = "Git cannot be kept to a repository below a folder with `:` in its name";
        return Err(PortError::Other(text.to_owned()));
    }
    Ok(above)
}

/// Which of `names`, the variables of this process, Git is not to get.
fn inherited_from_git(names: impl Iterator<Item = OsString>) -> Vec<OsString> {
    names
        .filter(|name| name.as_bytes().starts_with(b"GIT_"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use desilt_core::ports::{Git, PortError};

    use super::*;

    /// A made-up home, a place for repositories and the `git` of this Mac, apart from any
    /// settings of the user.
    struct Fixture {
        _temp: TempDir,
        root: PathBuf,
        home: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(temp.path()).unwrap();
            let home = root.join("home");
            fs::create_dir(&home).unwrap();
            Self {
                _temp: temp,
                root,
                home,
            }
        }

        fn git(&self) -> MacGit {
            MacGit {
                tools: Tools {
                    home: self.home.clone(),
                    search_path: "/usr/bin:/bin".into(),
                },
            }
        }

        /// Runs `git` in `folder` to make what a test looks at.
        #[expect(clippy::disallowed_methods, reason = "a test makes its repository")]
        fn run(&self, folder: &Path, arguments: &[&str]) {
            let mut git = Command::new("/usr/bin/git");
            git.current_dir(folder)
                .env_clear()
                .env("HOME", &self.home)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["-c", "user.name=Example"])
                .args(["-c", "user.email=example@example.com"])
                .args(["-c", "protocol.file.allow=always"])
                .args(arguments);
            let ran = git.output().unwrap();
            let errors = String::from_utf8_lossy(&ran.stderr);
            assert!(ran.status.success(), "git {arguments:?}: {errors}");
        }

        /// A new repository named `name` that ignores what `ignored` says.
        fn repository(&self, name: &str, ignored: &str) -> PathBuf {
            let repository = self.root.join(name);
            fs::create_dir_all(&repository).unwrap();
            self.run(&repository, &["init", "-q"]);
            write(&repository.join(".gitignore"), ignored);
            repository
        }

        fn sees(&self, repository: &Path, folders: &[PathBuf]) -> bool {
            self.git().sees_any(repository, folders).unwrap()
        }
    }

    fn write(file: &Path, content: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    /// A repository that ignores `target`, with a file in it.
    fn with_target(fixture: &Fixture) -> (PathBuf, PathBuf) {
        let repository = fixture.repository("project", "target/\n");
        let target = repository.join("target");
        write(&target.join("debug/app"), "built");
        (repository, target)
    }

    #[test]
    fn sees_nothing_in_an_ignored_folder() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);

        assert!(!fixture.sees(&repository, &[target]));
    }

    #[test]
    fn sees_a_file_that_is_not_ignored() {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "");
        write(&repository.join("target/notes"), "mine");

        assert!(fixture.sees(&repository, &[repository.join("target")]));
    }

    #[test]
    fn sees_a_committed_file_in_an_ignored_folder() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        fixture.run(&repository, &["add", "-f", "target/debug/app"]);
        fixture.run(&repository, &["commit", "-qm", "kept"]);

        assert!(fixture.sees(&repository, &[target]));
    }

    /// As `venv` of Python 3.13 makes an environment.
    #[test]
    fn sees_nothing_in_a_folder_that_ignores_itself() {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "");
        write(&repository.join("venv/.gitignore"), "*\n");
        write(&repository.join("venv/bin/python"), "");

        assert!(!fixture.sees(&repository, &[repository.join("venv")]));
    }

    #[test]
    fn sees_nothing_in_an_empty_folder() {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "");
        fs::create_dir_all(repository.join("target/debug")).unwrap();

        assert!(!fixture.sees(&repository, &[repository.join("target")]));
    }

    /// Each name is asked about beside folders that it would match as a pattern.
    #[test]
    fn asks_about_the_folder_of_exactly_this_name() {
        let fixture = Fixture::new();
        let names = ["a b", "*", "[a]", ":(top)", "line\nbreak"];
        for (number, name) in names.into_iter().enumerate() {
            let repository = fixture.repository(&format!("project{number}"), "");
            let ignored = repository.join("ignored").join(name);
            write(&ignored.join(".gitignore"), "*\n");
            write(&repository.join("ignored/a/seen"), "");
            let plain = repository.join("plain").join(name);
            write(&plain.join("seen"), "");

            assert!(!fixture.sees(&repository, &[ignored]), "{name:?}");
            assert!(fixture.sees(&repository, &[plain]), "{name:?}");
        }
    }

    #[test]
    fn sees_a_file_in_any_of_the_folders() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        write(&repository.join("other/notes"), "mine");

        assert!(fixture.sees(&repository, &[target, repository.join("other")]));
    }

    #[test]
    fn sees_more_names_than_an_answer_may_hold() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        for number in 0..700 {
            write(&target.join(format!("{number:0100}")), "");
        }
        fixture.run(&repository, &["add", "-f", "target"]);
        fixture.run(&repository, &["commit", "-qm", "kept"]);

        assert!(fixture.sees(&repository, &[target]));
    }

    #[test]
    fn asks_git_nothing_about_no_folders() {
        let fixture = Fixture::new();
        let git = MacGit {
            tools: Tools {
                home: fixture.home.clone(),
                search_path: "".into(),
            },
        };

        assert_eq!(git.sees_any(&fixture.root, &[]), Ok(false));
        let folders = [fixture.root.join("target")];
        fs::create_dir(&folders[0]).unwrap();
        let missing = Err(PortError::ToolMissing("git".to_owned()));
        assert_eq!(git.sees_any(&fixture.root, &folders), missing);
    }

    #[test]
    fn fails_when_git_cannot_answer() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.root.join("target")).unwrap();

        let answer = fixture
            .git()
            .sees_any(&fixture.root, &[fixture.root.join("target")]);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    #[test]
    fn finds_the_nearest_repository_around_a_folder() {
        let fixture = Fixture::new();
        let outer = fixture.repository("outer", "");
        let inner = fixture.repository("outer/inner", "");
        let git = fixture.git();

        let around = |folder: PathBuf| git.repository_of(&folder).unwrap();

        assert_eq!(around(inner.join("target")), Some(inner.clone()));
        assert_eq!(around(outer.join("a/b/target")), Some(outer.clone()));
        // The folder itself does not count.
        assert_eq!(around(inner), Some(outer));
        assert_eq!(around(fixture.root.join("plain/target")), None);
    }

    #[test]
    fn takes_the_repository_at_home_for_a_project_without_one() {
        let fixture = Fixture::new();
        fixture.run(&fixture.home, &["init", "-q"]);
        let target = fixture.home.join("code/project/target");
        fs::create_dir_all(&target).unwrap();

        let found = fixture.git().repository_of(&target).unwrap();

        assert_eq!(found, Some(fixture.home.clone()));
    }

    /// Where `.git` is a file, not a folder.
    #[test]
    fn takes_a_worktree_and_a_submodule_for_repositories() {
        let fixture = Fixture::new();
        let library = fixture.repository("library", "target/\n");
        fixture.run(&library, &["add", ".gitignore"]);
        fixture.run(&library, &["commit", "-qm", "first"]);
        let worktree = fixture.root.join("worktree");
        fixture.run(&library, &["worktree", "add", "-q", "../worktree"]);
        let whole = fixture.repository("whole", "");
        fixture.run(
            &whole,
            &["submodule", "--quiet", "add", "../library", "part"],
        );

        for repository in [worktree, whole.join("part")] {
            assert!(repository.join(".git").is_file(), "{repository:?}");
            let target = repository.join("target");
            write(&target.join("app"), "built");
            let found = fixture.git().repository_of(&target).unwrap();
            assert_eq!(found, Some(repository.clone()));
            assert!(!fixture.sees(&repository, &[target]), "{repository:?}");
        }
    }

    #[test]
    fn fails_when_a_folder_on_the_way_up_cannot_be_looked_into() {
        let fixture = Fixture::new();
        let closed = fixture.root.join("closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();

        let found = fixture.git().repository_of(&closed.join("target"));

        // So that the temporary folder can be removed.
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();
        assert_eq!(found, Err(PortError::Denied));
    }

    #[test]
    fn leaves_out_every_variable_of_git_that_it_was_given() {
        let names = [
            "GIT_DIR",
            "HOME",
            "GIT_INDEX_FILE",
            "PATH",
            "GITHUB_TOKEN",
            "GIT_",
        ];

        let left_out = inherited_from_git(names.into_iter().map(Into::into));

        assert_eq!(left_out, ["GIT_DIR", "GIT_INDEX_FILE", "GIT_"]);
    }

    /// The comparison with what Git tracks takes each name as the disk has it.
    #[test]
    fn refuses_a_path_that_is_not_spelled_as_on_the_disk() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        let other_case = fixture.root.join("Project");
        assert!(
            other_case.exists(),
            "this test needs a volume that ignores case"
        );
        let link = fixture.root.join("link");
        symlink(&repository, &link).unwrap();
        let asked = [
            (&repository, repository.join("TARGET")),
            (&other_case, target.clone()),
            (&other_case, other_case.join("target")),
            (&repository, link.join("target")),
            (&repository, repository.join("target/../target")),
            // Not below the repository.
            (&repository, repository.clone()),
            (&repository, fixture.home.clone()),
        ];

        for (around, folder) in asked {
            let answer = fixture
                .git()
                .sees_any(around, std::slice::from_ref(&folder));
            assert!(
                matches!(answer, Err(PortError::Other(_))),
                "{around:?} {folder:?}: {answer:?}"
            );
        }
    }

    /// Names the repository for the run of this test that asks with `GIT_DIR` set.
    const ASKED: &str = "DC_TEST_REPOSITORY";

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "runs this test again, to set GIT_DIR"
    )]
    fn is_not_led_elsewhere_by_the_variables_it_was_started_with() {
        let fixture = Fixture::new();
        if let Some(repository) = std::env::var_os(ASKED).map(PathBuf::from) {
            assert!(!fixture.sees(&repository, &[repository.join("target")]));
            assert!(fixture.sees(&repository, &[repository.join("kept")]));
            return;
        }
        let (repository, _) = with_target(&fixture);
        write(&repository.join("kept/notes"), "mine");
        // Its index has a file where the folder that is asked about has one.
        let elsewhere = fixture.repository("elsewhere", "");
        write(&elsewhere.join("target/debug/app"), "committed");
        fixture.run(&elsewhere, &["add", "target"]);
        let name = "macos::git::tests::is_not_led_elsewhere_by_the_variables_it_was_started_with";
        let ran = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env(ASKED, &repository)
            .env("GIT_DIR", elsewhere.join(".git"))
            .env("GIT_INDEX_FILE", elsewhere.join(".git/index"))
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success(), "{printed}");
        assert!(printed.contains("1 passed"), "{printed}");
    }

    /// Git passes over a `.git` that is no repository, and would answer from one further up.
    #[test]
    fn does_not_answer_from_a_repository_further_up() {
        let fixture = Fixture::new();
        let outer = fixture.repository("outer", "*\n");
        let project = outer.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        write(&project.join("target/notes"), "mine");
        let target = project.join("target");

        let found = fixture.git().repository_of(&target).unwrap();
        let answer = fixture.git().sees_any(&project, &[target]);

        assert_eq!(found, Some(project));
        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    /// `:` separates the folders above which Git is not to look.
    #[test]
    fn fails_when_git_cannot_be_kept_to_the_repository() {
        let fixture = Fixture::new();
        let repository = fixture.repository("a:b/project", "");
        fs::create_dir(repository.join("target")).unwrap();

        let answer = fixture
            .git()
            .sees_any(&repository, &[repository.join("target")]);

        let Err(PortError::Other(text)) = &answer else {
            panic!("{answer:?}");
        };
        assert!(text.contains("`:`"), "{text}");
    }

    #[test]
    fn needs_no_limit_for_a_repository_at_the_root() {
        let fixture = Fixture::new();
        let folders = [fixture.root.join("a")];
        fs::create_dir(&folders[0]).unwrap();
        let body = r#"[ -z "${GIT_CEILING_DIRECTORIES+set}" ] && echo yes"#;

        let answer = answered(&fixture, (Path::new("/"), &folders), body);

        assert_eq!(answer, Ok(true));
    }

    /// Runs a `git` of the test's own, which `body` makes up.
    fn answered_by(body: &str) -> Result<bool, PortError> {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        answered(&fixture, (&repository, &[target]), body)
    }

    fn answered(
        fixture: &Fixture,
        (repository, folders): (&Path, &[PathBuf]),
        body: &str,
    ) -> Result<bool, PortError> {
        let script = fixture.root.join("bin/git");
        write(&script, &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(&script, Permissions::from_mode(0o755)).unwrap();
        let git = MacGit {
            tools: Tools {
                home: fixture.home.clone(),
                search_path: fixture.root.join("bin").into(),
            },
        };
        git.sees_any(repository, folders)
    }

    /// The command of section 4.3 of the design, and nothing that could make Git write, fetch
    /// or take another repository for this one.
    #[test]
    fn asks_git_in_exactly_these_words() {
        let fixture = Fixture::new();
        let repository = fixture.repository("r", "");
        let folders = [repository.join("a"), repository.join("b c")];
        folders.iter().for_each(|one| fs::create_dir(one).unwrap());
        let (r, root) = (repository.display(), fixture.root.display());
        let words = format!(
            "-C {r} --literal-pathspecs -c core.fsmonitor=false ls-files -z --cached --others \
             --exclude-standard --directory --no-empty-directory -- {r}/a {r}/b c"
        );
        let body = format!(
            r#"[ "$*" = "{words}" ] || exit 3
[ "$#" = 15 ] || exit 3
[ "$GIT_OPTIONAL_LOCKS$GIT_NO_LAZY_FETCH" = 01 ] || exit 3
[ "$GIT_CEILING_DIRECTORIES" = "{root}" ] && echo yes"#
        );

        assert_eq!(answered(&fixture, (&repository, &folders), &body), Ok(true));
    }

    #[test]
    fn takes_anything_printed_for_a_file_however_git_ends() {
        assert_eq!(answered_by("printf x; exit 3"), Ok(true));
        assert_eq!(answered_by("true"), Ok(false));
        assert!(matches!(answered_by("exit 3"), Err(PortError::Other(_))));
    }

    /// A repository of a stranger may name a program for Git to run.
    #[test]
    fn does_not_run_the_monitor_of_a_repository() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        let monitor = fixture.root.join("monitor");
        write(&monitor, "#!/bin/sh\nexec /bin/sleep 30\n");
        fs::set_permissions(&monitor, Permissions::from_mode(0o755)).unwrap();
        let named = monitor.to_str().unwrap();
        fixture.run(&repository, &["config", "core.fsmonitor", named]);
        let asked = Instant::now();

        let answer = fixture.git().sees_any(&repository, &[target]);

        assert_eq!(answer, Ok(false));
        assert!(asked.elapsed() < Duration::from_secs(5));
    }
}
