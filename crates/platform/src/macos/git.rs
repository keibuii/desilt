//! Asks Git about folders.

mod tracked;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use desilt_core::ports::{Git, InRepository, PortError};

use self::tracked::Folders;
use super::meter::MacMeter;
use super::port_error;
use crate::ahead::Ahead;
use crate::tools::{Question, Tools};

/// How long Git may take to answer one question.
const LIMIT: Duration = Duration::from_secs(10);
/// The longest answer to [`AT_THE_TOP`] that is read.
const ANSWER_LIMIT: usize = 1024;
/// The longest list of tracked files that is read.
const LIST_LIMIT: usize = 256 << 20;
/// What every question begins with, after `-C <repository>`. `core.fsmonitor` may name any
/// program in the settings of a repository, which Git would run. The pathspecs are literal, so
/// that `*` or `[` in a name is no pattern.
const COMMON: &[&str] = &["--literal-pathspecs", "-c", "core.fsmonitor=false"];
/// Is the repository folder the top of its work tree? `core.worktree` can set another one. Below
/// it, Git lists what it tracks by paths from elsewhere, and above it, Git cuts the list to the
/// names down to the folder, byte by byte. Both would read as nothing tracked.
const AT_THE_TOP: &[&str] = &["rev-parse", "--is-inside-work-tree", "--show-prefix"];
/// What Git prints for it then: it is inside, and no names lead down to the folder.
const YES: &[u8] = b"true\n\n";
/// Which files in the folders that follow are neither tracked nor ignored?
/// The setting is the one of [`TRACKED`]. When Git opens a sparse index, it also computes trees,
/// complains that it may not write them, and so gives no answer.
const UNTRACKED: &[&str] = &[
    "-c",
    "sparse.expectFilesOutsideOfPatterns=true",
    "ls-files",
    "-z",
    "--others",
    "--exclude-standard",
    "--directory",
    "--no-empty-directory",
    "--",
];
/// Which files are tracked, in the whole repository? Git is not asked about the folders, as it
/// compares paths byte by byte: see [`tracked`].
/// With `--sparse`, a folder that a sparse index did not open stays one entry. Without it Git
/// opens it, and when that fails, leaves it out and ends with success all the same. The setting
/// keeps Git from opening such a folder because it is on the disk too.
const TRACKED: &[&str] = &[
    "-c",
    "sparse.expectFilesOutsideOfPatterns=true",
    "ls-files",
    "-z",
    "--cached",
    "--stage",
    "--sparse",
];
/// Is there a branch, a tag or any other ref, or a commit that only `HEAD` leads to? Nothing is
/// tracked in a repository just made, which has none of them. One that has a ref and tracks
/// nothing has most likely lost its index, and with it the list of what is committed.
const ANY_REF: &[&str] = &["for-each-ref", "--include-root-refs", "--count=1"];
/// Git takes no lock to refresh its index, and does not fetch what a partial clone lacks, which
/// would run programs that the settings of the repository name. It gives no advice, which it would
/// write to stderr, where every word counts as a failure.
const VARIABLES: &[(&str, &str)] = &[
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ADVICE", "0"),
];
/// Folders, separated by `:`, above which Git does not look for a repository.
const CEILING: &str = "GIT_CEILING_DIRECTORIES";

/// The `git` that the search path leads to, or Apple's own where that only forwards to it. It
/// gets none of the `GIT_` variables that this program was started with, which could point it at
/// another repository or index. The settings of the user do count, as their ignore file does.
#[derive(Clone)]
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
        let below = paths_below(repository, folders)?;
        let git = Asked::about(repository, &self.tools)?;
        if git.read_all(AT_THE_TOP, ANSWER_LIMIT)? != YES {
            let text = "Git does not take the repository folder for the top of its work tree";
            return Err(PortError::Other(text.to_owned()));
        }
        let untracked = git.prints_anything(UNTRACKED, folders);
        if untracked == Ok(true) {
            return untracked;
        }
        let listed = git.read_all(TRACKED, LIST_LIMIT)?;
        if listed.is_empty() && git.prints_anything(ANY_REF, &[])? {
            let text = "Git tracks nothing in the repository, although it has a history";
            return Err(PortError::Other(text.to_owned()));
        }
        // A tracked file is a yes, also when the question before it got no answer.
        let tracked = Folders::new(below.into_iter()).holds_any(&listed)?;
        Ok(tracked || untracked?)
    }

    fn sees_any_of_each(&self, questions: &[InRepository]) -> Vec<Result<bool, PortError>> {
        let git = self.clone();
        let ask = move |asked: &InRepository| git.sees_any(&asked.repository, &asked.folders);
        let threads = MacMeter::default().threads;
        answers(questions, Ahead::start(questions.to_vec(), threads, ask))
    }
}

/// One for each of `questions`. Where a thread failed, it is an error.
fn answers(
    questions: &[InRepository],
    mut ahead: Ahead<InRepository, Result<bool, PortError>>,
) -> Vec<Result<bool, PortError>> {
    let lost = || Err(PortError::Other("a thread that asks Git failed".to_owned()));
    let answers = questions.iter().map(|asked| ahead.take(asked));
    answers.map(|answer| answer.unwrap_or_else(lost)).collect()
}

/// Git, asked about one repository. Each question fails when Git has anything to say on stderr:
/// it passes over what it cannot read, and still ends with success.
struct Asked<'a> {
    repository: &'a Path,
    tools: &'a Tools,
    without: Vec<OsString>,
    with: Vec<(&'a str, &'a OsStr)>,
}

impl<'a> Asked<'a> {
    fn about(repository: &'a Path, tools: &'a Tools) -> Result<Asked<'a>, PortError> {
        Ok(Asked {
            repository,
            tools,
            without: inherited_from_git(env::vars_os().map(|(name, _)| name)),
            with: variables(repository)?,
        })
    }

    /// Whether Git prints anything when it is asked `question` about `folders`. When it does, it
    /// may say on stderr what it likes.
    fn prints_anything(&self, question: &[&str], folders: &[PathBuf]) -> Result<bool, PortError> {
        let mut args = arguments(self.repository, question);
        args.extend(folders.iter().map(OsString::from));
        self.tools.prints_anything(&self.question(&args), LIMIT)
    }

    /// Everything that Git prints when it is asked `question`, up to `most` bytes.
    fn read_all(&self, question: &[&str], most: usize) -> Result<Vec<u8>, PortError> {
        let args = arguments(self.repository, question);
        self.tools.read_all(&self.question(&args), LIMIT, most)
    }

    fn question<'q>(&'q self, args: &'q [OsString]) -> Question<'q> {
        Question {
            program: "git",
            args,
            without: &self.without,
            with: &self.with,
        }
    }
}

/// The arguments of one question about `repository`.
fn arguments(repository: &Path, question: &[&str]) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-C".into(), repository.into()];
    args.extend(COMMON.iter().chain(question).map(OsString::from));
    args
}

/// What Git gets on top of the environment of this program.
fn variables(repository: &Path) -> Result<Vec<(&str, &OsStr)>, PortError> {
    let mut with: Vec<(&str, &OsStr)> = VARIABLES
        .iter()
        .map(|&(name, value)| (name, OsStr::new(value)))
        .collect();
    if let Some(above) = ceiling(repository)? {
        with.push((CEILING, above));
    }
    Ok(with)
}

/// The paths of `folders` below `repository`. Fails unless the repository and each folder are
/// spelled as the disk has them, with no link on the way, and each folder lies below the
/// repository. What Git prints is held against these paths, and another spelling of one would
/// find nothing.
fn paths_below<'a>(repository: &Path, folders: &'a [PathBuf]) -> Result<Vec<&'a Path>, PortError> {
    let as_on_disk = |path: &Path| {
        let real = fs::canonicalize(path).map_err(port_error)?;
        if real.as_os_str() == path.as_os_str() {
            return Ok(());
        }
        let text = "Git cannot be asked about a path that is spelled otherwise on the disk";
        Err(PortError::Other(text.to_owned()))
    };
    as_on_disk(repository)?;
    let below = |folder: &'a PathBuf| {
        as_on_disk(folder)?;
        let below = folder.strip_prefix(repository).ok();
        below
            .filter(|below| !below.as_os_str().is_empty())
            .ok_or_else(|| {
                let text = "Git cannot be asked about a folder that is not in the repository";
                PortError::Other(text.to_owned())
            })
    };
    folders.iter().map(below).collect()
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

        /// Runs `git` in `folder` to make what a test looks at, and returns what it prints.
        #[expect(clippy::disallowed_methods, reason = "a test makes its repository")]
        fn run(&self, folder: &Path, arguments: &[&str]) -> Vec<u8> {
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
            ran.stdout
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
    fn a_question_that_no_thread_asked_is_an_error() {
        let question = InRepository {
            repository: "/r".into(),
            folders: vec!["/r/target".into()],
        };
        let questions = [question];

        let nobody = Ahead::start(questions.to_vec(), 0, |_| Ok(false));

        assert!(matches!(answers(&questions, nobody)[..], [Err(_)]));
    }

    #[test]
    fn answers_about_each_repository_in_the_order_of_the_questions() {
        let fixture = Fixture::new();
        let ask = |name: &str, ignored: &str| {
            let repository = fixture.repository(name, ignored);
            write(&repository.join("target/debug/app"), "built");
            let folders = vec![repository.join("target")];
            InRepository {
                repository,
                folders,
            }
        };
        let mut questions = Vec::new();
        for number in 0..4 {
            questions.push(ask(&format!("ignores-{number}"), "target/\n"));
            questions.push(ask(&format!("sees-{number}"), ""));
        }
        questions.push(InRepository {
            repository: fixture.root.join("missing"),
            folders: vec![fixture.root.join("missing/target")],
        });

        let mut answers = fixture.git().sees_any_of_each(&questions);

        assert_eq!(answers.pop(), Some(Err(PortError::NotFound)));
        let expected: Vec<_> = (0..8).map(|number| Ok(number % 2 == 1)).collect();
        assert_eq!(answers, expected);
    }

    /// For a toolchain that it has not met, Apple's `/usr/bin/git` tries to write where it
    /// forwards to into a cache, and complains that the sandbox refuses.
    #[test]
    fn hears_nothing_from_the_file_that_forwards_to_git() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        let git = fixture.git();
        let mut asked = Asked::about(&repository, &git.tools).unwrap();
        asked.with.push(("TOOLCHAINS", OsStr::new("none.such")));

        let at_the_top = asked.read_all(AT_THE_TOP, ANSWER_LIMIT);
        assert_eq!(at_the_top, Ok(YES.to_vec()));
        assert_eq!(asked.prints_anything(UNTRACKED, &[target]), Ok(false));
        assert_eq!(asked.read_all(TRACKED, LIST_LIMIT), Ok(Vec::new()));
        assert_eq!(asked.prints_anything(ANY_REF, &[]), Ok(false));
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
            // A submodule names its work tree, which is its own folder.
            let listed = fixture.run(&repository, &["config", "--list"]);
            let names_one = String::from_utf8_lossy(&listed).contains("core.worktree=");
            assert_eq!(names_one, repository.ends_with("part"), "{repository:?}");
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

    /// Git's name for a file with nothing in it.
    const EMPTY: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

    /// A repository that ignores `dist` and tracks `<on_disk>/dist/kept`, which its index
    /// spells `<in_index>/dist/kept`, as after a rename that came in with a pull.
    fn spelled_otherwise(fixture: &Fixture, on_disk: &str, in_index: &str) -> (PathBuf, PathBuf) {
        let repository = fixture.repository("project", "dist/\n");
        let folder = repository.join(on_disk).join("dist");
        write(&folder.join("kept"), "");
        // With this on, Git would compose the names that it is given here.
        let exact = ["-c", "core.precomposeunicode=false"];
        let git = |arguments: &[&str]| fixture.run(&repository, &[&exact, arguments].concat());
        let (on_disk, in_index) = (
            format!("{on_disk}/dist/kept"),
            format!("{in_index}/dist/kept"),
        );
        git(&["add", "-f", &on_disk]);
        git(&["update-index", "--force-remove", &on_disk]);
        let entry = format!("100644,{EMPTY},{in_index}");
        git(&["update-index", "--add", "--cacheinfo", &entry]);
        git(&["add", ".gitignore"]);
        git(&["commit", "-qm", "renamed"]);
        let listed = git(&["ls-files", "-z"]);
        assert_eq!(listed, format!(".gitignore\0{in_index}\0").into_bytes());
        (repository, folder)
    }

    #[test]
    fn sees_a_tracked_file_that_the_index_spells_in_another_case() {
        let fixture = Fixture::new();
        let (repository, folder) = spelled_otherwise(&fixture, "Apps/web", "apps/web");
        let renamed = repository.join("apps/web/dist/kept");
        assert!(
            renamed.exists(),
            "this test needs a volume that ignores case"
        );

        assert!(fixture.sees(&repository, &[folder]));
    }

    #[test]
    fn sees_a_tracked_file_that_the_index_spells_in_the_other_unicode_form() {
        let (composed, decomposed) = ("donn\u{e9}es", "donne\u{301}es");
        for (on_disk, in_index) in [(composed, decomposed), (decomposed, composed)] {
            for precompose in ["true", "false"] {
                let fixture = Fixture::new();
                let (repository, folder) = spelled_otherwise(&fixture, on_disk, in_index);
                let setting = ["config", "core.precomposeunicode", precompose];
                fixture.run(&repository, &setting);

                let seen = fixture.git().sees_any(&repository, &[folder]);

                assert_eq!(seen, Ok(true), "{on_disk:?} on disk, {precompose}");
            }
        }
    }

    /// Git does not look below the entry of a submodule, also when nothing is checked out there.
    #[test]
    fn sees_a_folder_below_the_entry_of_a_submodule() {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "target/\n");
        let entry = format!("160000,{},part", "1".repeat(40));
        fixture.run(
            &repository,
            &["update-index", "--add", "--cacheinfo", &entry],
        );
        let target = repository.join("part/target");
        write(&target.join("app"), "built");

        let found = fixture.git().repository_of(&target).unwrap();

        assert_eq!(found, Some(repository.clone()));
        assert!(fixture.sees(&repository, &[target]));
    }

    /// A repository `p` whose work tree is `work_tree`, seen from its `.git`, with a committed
    /// file in the ignored folder `folder` of `p`.
    fn with_work_tree(fixture: &Fixture, work_tree: &str, folder: &str) -> (PathBuf, PathBuf) {
        let repository = fixture.repository("p", "");
        fixture.run(&repository, &["config", "core.worktree", work_tree]);
        let folder = repository.join(folder);
        write(&folder.parent().unwrap().join(".gitignore"), "dist/\n");
        let kept = folder.join("kept");
        write(&kept, "mine");
        fixture.run(&repository, &["add", "-f", kept.to_str().unwrap()]);
        fixture.run(&repository, &["commit", "-qm", "kept"]);
        (repository, folder)
    }

    /// Git then prints the paths of what it tracks from the work tree, not from the repository.
    #[test]
    fn fails_when_the_work_tree_is_inside_the_repository_folder() {
        let fixture = Fixture::new();
        fs::create_dir_all(fixture.root.join("p/app")).unwrap();
        let (repository, dist) = with_work_tree(&fixture, "../app", "app/dist");

        let answer = fixture.git().sees_any(&repository, &[dist]);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    /// Git cuts its list to the folder that it is asked from, byte by byte, so a work tree
    /// further up is not asked about at all.
    #[test]
    fn fails_for_a_work_tree_further_up() {
        let fixture = Fixture::new();
        // Seen from `p/.git`, the folder that `p` is in.
        let (repository, dist) = with_work_tree(&fixture, "../..", "dist");

        let answer = fixture.git().sees_any(&repository, &[dist]);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    #[test]
    fn fails_for_a_work_tree_further_up_whose_index_spells_the_folder_otherwise() {
        let fixture = Fixture::new();
        let repository = fixture.repository("p", "");
        fixture.run(&repository, &["config", "core.worktree", "../.."]);
        write(&fixture.root.join(".gitignore"), "dist/\n");
        write(&repository.join("dist/kept"), "");
        let entry = format!("100644,{EMPTY},P/dist/kept");
        fixture.run(
            &repository,
            &["update-index", "--add", "--cacheinfo", &entry],
        );

        let answer = fixture
            .git()
            .sees_any(&repository, &[repository.join("dist")]);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
    }

    /// A cone-mode sparse checkout of `b` with a sparse index, which holds `a` as one entry.
    /// `a/dist/kept` is tracked and put back on disk. `dist/` is ignored, also `b/dist`.
    fn sparse(fixture: &Fixture) -> PathBuf {
        let repository = fixture.repository("project", "dist/\n");
        for file in ["a/dist/kept", "a/source", "b/source"] {
            write(&repository.join(file), "mine");
        }
        fixture.run(&repository, &["add", "-f", "."]);
        fixture.run(&repository, &["commit", "-qm", "first"]);
        let cone = ["sparse-checkout", "set", "--cone", "--sparse-index", "b"];
        fixture.run(&repository, &cone);
        assert!(!repository.join("a").exists());
        let listed = fixture.run(&repository, &["ls-files", "--stage", "--sparse"]);
        let listed = String::from_utf8(listed).unwrap();
        assert!(
            listed.contains("040000 ") && listed.contains("\ta/\n"),
            "{listed}"
        );
        write(&repository.join("a/dist/kept"), "mine");
        write(&repository.join("b/dist/app"), "built");
        repository
    }

    /// As [`sparse`], without the tree of `a`, so that Git cannot open its entry. It then leaves
    /// that out of a list and ends with success.
    #[expect(
        clippy::disallowed_methods,
        reason = "damages the test's own repository"
    )]
    fn sparse_without_a_tree(fixture: &Fixture) -> PathBuf {
        let repository = sparse(fixture);
        let tree = fixture.run(&repository, &["rev-parse", "HEAD:a"]);
        let tree = String::from_utf8(tree).unwrap();
        let (start, rest) = tree.trim_end().split_at(2);
        fs::remove_file(repository.join(".git/objects").join(start).join(rest)).unwrap();
        repository
    }

    /// The list still holds the closed entry, although the question before it fails.
    #[test]
    fn sees_a_tracked_file_below_an_entry_that_git_cannot_open() {
        let fixture = Fixture::new();
        let repository = sparse_without_a_tree(&fixture);

        assert!(fixture.sees(&repository, &[repository.join("a/dist")]));
    }

    /// The text of an answer that is an error.
    fn reason(answer: Result<bool, PortError>) -> String {
        let Err(PortError::Other(text)) = answer else {
            panic!("{answer:?}");
        };
        text
    }

    /// Where Git does not take the index for a sparse one, it opens every entry on reading it,
    /// before `--sparse` counts.
    #[test]
    fn fails_when_git_leaves_an_entry_that_it_cannot_open_out_of_the_list() {
        let settings = [
            Some("index.sparse"),
            Some("core.sparseCheckoutCone"),
            // Patterns that are no cone.
            None,
        ];
        for setting in settings {
            let fixture = Fixture::new();
            let repository = sparse_without_a_tree(&fixture);
            match setting {
                Some(name) => {
                    fixture.run(&repository, &["config", "--worktree", name, "false"]);
                }
                None => write(&repository.join(".git/info/sparse-checkout"), "b/*\n"),
            }
            let listed = String::from_utf8(fixture.run(&repository, TRACKED)).unwrap();
            assert!(listed.contains("\tb/source\0"), "{setting:?}: {listed}");
            assert!(!listed.contains("\ta/"), "{setting:?}: {listed}");

            let answer = fixture
                .git()
                .sees_any(&repository, &[repository.join("a/dist")]);

            // Its last words are about what the sandbox keeps it from writing.
            let text = reason(answer);
            let said = text.starts_with("`git` failed: error: ");
            assert!(said, "{setting:?}: {text}");
        }
    }

    /// The answer for a folder that holds `file` and a folder that Git cannot open, in a
    /// repository that ignores `*.o`.
    fn seen_beside_a_closed_folder(file: &str) -> Result<bool, PortError> {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "*.o\n");
        let target = repository.join("target");
        write(&target.join(file), "");
        let closed = target.join("closed");
        write(&closed.join("notes"), "mine");
        fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();

        let answer = fixture.git().sees_any(&repository, &[target]);

        // So that the temporary folder can be removed.
        fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();
        answer
    }

    /// Git only warns of it, and ends with success.
    #[test]
    fn fails_when_git_cannot_open_a_folder_inside() {
        let text = reason(seen_beside_a_closed_folder("main.o"));

        assert!(text.contains("target/closed/"), "{text}");
    }

    #[test]
    fn sees_a_file_also_when_git_warns() {
        assert_eq!(seen_beside_a_closed_folder("notes"), Ok(true));
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "damages the test's own repository"
    )]
    fn lose_the_index(repository: &Path) {
        fs::remove_file(repository.join(".git/index")).unwrap();
    }

    #[test]
    fn fails_for_a_repository_that_lost_its_index() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        fixture.run(&repository, &["add", "-f", "target/debug/app"]);
        fixture.run(&repository, &["commit", "-qm", "kept"]);
        lose_the_index(&repository);

        let text = reason(fixture.git().sees_any(&repository, &[target]));

        assert!(text.contains("tracks nothing"), "{text}");
    }

    /// As after a checkout of `FETCH_HEAD` in a repository just made: no branch and no tag.
    #[test]
    fn fails_without_an_index_when_only_head_leads_to_a_commit() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        fixture.run(&repository, &["add", "-f", "target/debug/app"]);
        fixture.run(&repository, &["commit", "-qm", "kept"]);
        let branch = fixture.run(&repository, &["symbolic-ref", "--short", "HEAD"]);
        let branch = String::from_utf8(branch).unwrap();
        fixture.run(&repository, &["checkout", "-q", "--detach"]);
        fixture.run(&repository, &["branch", "-q", "-D", branch.trim_end()]);
        assert_eq!(fixture.run(&repository, &["for-each-ref"]), b"");
        lose_the_index(&repository);

        let text = reason(fixture.git().sees_any(&repository, &[target]));

        assert!(text.contains("tracks nothing"), "{text}");
    }

    #[test]
    fn sees_nothing_in_an_ignored_folder_of_a_repository_just_made() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        assert!(!repository.join(".git/index").exists());

        assert!(!fixture.sees(&repository, &[target]));
    }

    #[test]
    fn answers_for_a_sparse_checkout() {
        let fixture = Fixture::new();
        let repository = sparse(&fixture);

        assert!(fixture.sees(&repository, &[repository.join("a/dist")]));
        assert!(!fixture.sees(&repository, &[repository.join("b/dist")]));
    }

    /// Both names are outside of ASCII, so they have one key. A file has nothing below it.
    #[test]
    fn takes_no_tracked_file_for_a_folder_above() {
        let fixture = Fixture::new();
        let repository = fixture.repository("project", "dist/\n");
        write(&repository.join("\u{110}\u{1ec1} b\u{e0}i.docx"), "mine");
        fixture.run(&repository, &["add", "."]);
        let dist = repository.join("D\u{1ef1} \u{e1}n/dist");
        write(&dist.join("app"), "built");

        assert!(!fixture.sees(&repository, &[dist]));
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

    /// As [`answered_by`], where `body` answers every question.
    fn answered_by_all(body: &str) -> Result<bool, PortError> {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        scripted(&fixture, (&repository, &[target]), body)
    }

    /// As [`scripted`], for a `git` that says first that the repository is in its work tree.
    fn answered(
        fixture: &Fixture,
        asked: (&Path, &[PathBuf]),
        body: &str,
    ) -> Result<bool, PortError> {
        let inside = r#"case "$*" in *rev-parse*) echo true; echo; exit 0 ;; esac"#;
        scripted(fixture, asked, &format!("{inside}\n{body}"))
    }

    fn scripted(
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
        let common = format!("-C {r} --literal-pathspecs -c core.fsmonitor=false");
        let asked = format!("{common} -c sparse.expectFilesOutsideOfPatterns=true ls-files -z");
        let others = format!(
            "{asked} --others --exclude-standard --directory --no-empty-directory -- \
             {r}/a {r}/b c"
        );
        let says = |listed: &str| {
            format!(
                r#"[ "$GIT_OPTIONAL_LOCKS$GIT_NO_LAZY_FETCH$GIT_ADVICE" = 010 ] || exit 3
[ "$GIT_CEILING_DIRECTORIES" = "{root}" ] || exit 3
case "$*" in
"{common} rev-parse --is-inside-work-tree --show-prefix") [ "$#" = 8 ] && printf 'true\n\n' ;;
"{others}") [ "$#" = 16 ] || exit 3 ;;
"{asked} --cached --stage --sparse")
    [ "$#" = 12 ] && {listed} ;;
"{common} for-each-ref --include-root-refs --count=1") [ "$#" = 8 ] && echo ref ;;
*) exit 3 ;;
esac"#
            )
        };
        let answer = |listed| scripted(&fixture, (&repository, &folders), &says(listed));

        assert_eq!(answer(r"printf '100644 %040d 0\tb c/kept\0' 0"), Ok(true));
        assert_eq!(answer(r"printf '100644 %040d 0\td/kept\0' 0"), Ok(false));
        // Only an empty list leads to the last question.
        let text = reason(answer("true"));
        assert!(text.contains("tracks nothing"), "{text}");
    }

    /// The answer of a `git` that knows a repository just made, and runs `complaint` on top when
    /// its arguments hold `question`.
    fn with_complaint(question: &str, complaint: &str) -> Result<bool, PortError> {
        answered_by_all(&format!(
            r#"case "$*" in *"{question}"*) {complaint} ;; esac
case "$*" in *rev-parse*) echo true; echo ;; esac"#
        ))
    }

    #[test]
    fn takes_no_answer_to_any_question_with_a_message_beside_it() {
        assert_eq!(with_complaint("no such question", "exit 3"), Ok(false));
        for question in ["rev-parse", "--others", "--cached", "for-each-ref"] {
            let text = reason(with_complaint(question, "echo 'warning: odd' >&2"));
            assert_eq!(text, "`git` failed: warning: odd", "{question}");
        }
    }

    /// One that is too old for `--include-root-refs` ends so.
    #[test]
    fn needs_the_last_question_only_when_nothing_is_tracked() {
        let listed = |cached: &str| {
            answered_by(&format!(
                r#"case "$*" in
*--cached*) {cached} ;;
*for-each-ref*) echo "error: unknown option" >&2; exit 129 ;;
esac"#
            ))
        };

        let text = reason(listed("true"));
        assert_eq!(text, "`git` failed: error: unknown option");
        let elsewhere = listed(r"printf '100644 %040d 0\tsrc/x\0' 0");
        assert_eq!(elsewhere, Ok(false));
    }

    #[test]
    fn says_what_git_said_without_what_would_change_the_terminal() {
        let complaint = r"printf 'first\n\033[1;31mfatal:\033[0m bad\007 thing\r\n' >&2";

        let text = reason(with_complaint("--others", complaint));

        assert_eq!(text, "`git` failed: fatal: bad thing");
    }

    /// Answers the first question with nothing, and the second as `cached` says.
    fn listed_by(cached: &str) -> Result<bool, PortError> {
        answered_by(&format!(r#"case "$*" in *--cached*) {cached} ;; esac"#))
    }

    #[test]
    fn takes_no_list_that_git_did_not_finish_with_success() {
        let record = |path: &str| format!(r"printf '100644 %040d 0\t{path}\0' 0");
        assert_eq!(listed_by(&record("target/x")), Ok(true));
        assert_eq!(listed_by(&record("src/x")), Ok(false));
        let after_a_list = format!("{}; exit 3", record("src/x"));
        // Git that does not know `--sparse` ends as the first does.
        for cached in ["exit 129", &after_a_list, "printf x; kill $$", "echo src/x"] {
            let answer = listed_by(cached);
            assert!(
                matches!(answer, Err(PortError::Other(_))),
                "{cached}: {answer:?}"
            );
        }
    }

    #[test]
    fn asks_nothing_more_unless_git_says_it_is_at_the_top_of_the_work_tree() {
        let fixture = Fixture::new();
        let (repository, target) = with_target(&fixture);
        let says = |first: &str| {
            let body = format!(r#"case "$*" in *rev-parse*) {first} ;; *) echo seen ;; esac"#);
            scripted(
                &fixture,
                (&repository, std::slice::from_ref(&target)),
                &body,
            )
        };

        assert_eq!(says("printf 'true\\n\\n'"), Ok(true));
        let others = [
            "printf 'false\\n\\n'",
            "true",
            "echo true",
            "printf 'true\\np/\\n'",
            "printf 'true\\n\\n\\n'",
            "printf 'true\\n\\n'; exit 3",
        ];
        for first in others {
            let answer = says(first);
            assert!(
                matches!(answer, Err(PortError::Other(_))),
                "{first}: {answer:?}"
            );
        }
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
