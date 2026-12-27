//! Every command on a made-up home, to try the ones that remove something as well.
//! `scripts/demo.sh` runs it, and `docs/demo.md` says what to try.
//!
//! It removes nothing outside of that home, which is one fixed folder inside `target`. The tools
//! are made up too, and `clean` always deletes, as macOS would move the files to the real Trash.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    demo::main()
}

/// The program has nothing to show elsewhere yet.
#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "macos")]
mod demo {
    use std::env;
    use std::fs::{self, File, Permissions};
    use std::io::{self, IsTerminal, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    use clap::Parser;
    use desilt::args::{Args, Command};
    use desilt::prompt::Terminal;
    use desilt::{App, AppError, Console, render};
    use desilt_core::ports::{PortError, RunningApps};
    use desilt_core::rule::{self, Rule, Verified};
    use desilt_platform::MacPlatform;

    const PROJECT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    const KB: usize = 1000;
    const MB: usize = 1000 * KB;

    /// What the caches hold: the path below home, and the size.
    const CACHES: &[(&str, usize)] = &[
        (
            "Library/Caches/BraveSoftware/Brave-Browser/Default/Cache/data",
            4 * MB,
        ),
        ("Library/Caches/Google/Chrome/Default/Cache/data", 8 * MB),
        ("Library/Caches/Microsoft Edge/Default/Cache/data", 3 * MB),
        (
            "Library/Caches/Firefox/Profiles/demo.default/cache2/entries/data",
            5 * MB,
        ),
        ("Library/Caches/Homebrew/downloads/wget.tar.gz", 6 * MB),
        ("Library/Caches/Homebrew/api/formula.json", MB),
        (
            "Library/Caches/ms-playwright/chromium-1200/chrome-mac/chrome",
            5 * MB,
        ),
        (
            "Library/Developer/Xcode/DerivedData/Demo-abc/Build/Demo.o",
            9 * MB,
        ),
        (".cargo/registry/cache/index/serde.crate", 2 * MB),
        (".cargo/registry/src/index/serde/lib.rs", MB),
        (".cargo/git/db/demo/pack", 3 * MB),
        (".cargo/git/checkouts/demo/main/lib.rs", MB),
        (".gradle/caches/modules-2/demo.jar", 7 * MB),
        (".gradle/wrapper/dists/gradle-9/gradle.jar", 4 * MB),
        (NPM, 3 * MB),
        (PIP, 2 * MB),
        (PNPM_USED, 4 * MB),
        (PNPM_UNUSED, 2 * MB),
        (UV_USED, 6 * MB),
        (UV_UNUSED, 2 * MB),
        (GO_BUILD, 3 * MB),
        (GO_MODULE, 2 * MB),
        // No rule knows this one, so it is only shown.
        ("Library/Caches/Some Other App/data", 101 * MB),
    ];
    const NPM: &str = ".npm/_cacache/content-v2/data";
    const PIP: &str = "Library/Caches/pip/http-v2/data";
    const PNPM_USED: &str = "Library/pnpm/store/v11/files/used";
    const PNPM_UNUSED: &str = "Library/pnpm/store/v11/files/unused";
    const UV_USED: &str = ".cache/uv/archive-v0/used/lib.py";
    const UV_UNUSED: &str = ".cache/uv/archive-v0/unused/lib.py";
    const GO_BUILD: &str = "Library/Caches/go-build/00/data";
    const GO_MODULE: &str = "go/pkg/mod/example.com/demo@v1.0.0/demo.go";

    /// What stands for the person's own files. Many lie right beside a cache.
    const OWN_FILES: &[&str] = &[
        "Documents/thesis.txt",
        "Downloads/photo.txt",
        ".ssh/config",
        "Library/Application Support/Google/Chrome/Default/Bookmarks",
        "Library/Application Support/Firefox/Profiles/demo.default/logins.txt",
        "Library/Caches/Homebrew/Backup/bin/my-script",
        "Library/Developer/Xcode/Archives/Demo.xcarchive/Demo",
        ".cargo/bin/my-tool",
        ".gradle/gradle.properties",
        ".npmrc",
        ".config/uv/uv.toml",
        "go/bin/my-tool",
        "go/src/my-project/main.go",
    ];
    /// What the note says once everything is in place.
    const FILLED: &str = "filled\n";
    /// Reads as an empty settings file too.
    const OWN_TEXT: &str = "# Made up for the demo. No cleaning may remove this.\n";

    /// What every made-up tool says to `--version`. Only pnpm is asked, as an old one is held.
    const VERSION: &str = "12.23.0";

    /// A made-up tool: the folders it names, and which files it removes.
    struct Tool {
        name: &'static str,
        answers: &'static [(&'static str, &'static str)],
        removes: &'static [(&'static str, &'static [&'static str])],
    }

    const TOOLS: &[Tool] = &[
        Tool {
            name: "npm",
            answers: &[("config get cache", ".npm")],
            removes: &[("cache clean --force", &[NPM])],
        },
        Tool {
            name: "pip3",
            answers: &[("cache dir", "Library/Caches/pip")],
            removes: &[("cache purge", &[PIP])],
        },
        Tool {
            name: "pnpm",
            answers: &[("store path", "Library/pnpm/store/v11")],
            removes: &[("store prune", &[PNPM_UNUSED])],
        },
        Tool {
            name: "uv",
            answers: &[("cache dir", ".cache/uv")],
            removes: &[
                ("cache clean", &[UV_USED, UV_UNUSED]),
                ("cache prune", &[UV_UNUSED]),
            ],
        },
        Tool {
            name: "go",
            answers: &[
                ("env GOCACHE", "Library/Caches/go-build"),
                ("env GOMODCACHE", "go/pkg/mod"),
            ],
            removes: &[
                ("clean -cache", &[GO_BUILD]),
                ("clean -modcache", &[GO_MODULE]),
            ],
        },
    ];

    /// Only Firefox runs, whatever the Mac is doing, to show how a cache in use is skipped.
    struct OnlyFirefox;

    impl RunningApps for OnlyFirefox {
        fn any_running(&self, names: &[String]) -> Result<bool, PortError> {
            Ok(names.iter().any(|name| name.starts_with("Firefox")))
        }

        fn any_running_from(&self, _: &[PathBuf]) -> Result<bool, PortError> {
            Ok(false)
        }

        fn any_working_in(&self, _: &[String], _: &Path) -> Result<bool, PortError> {
            Ok(false)
        }
    }

    /// The made-up home, the folder with the made-up tools, and the note that both are complete.
    struct Demo {
        home: PathBuf,
        bin: PathBuf,
        note: PathBuf,
    }

    impl Demo {
        /// In `target/demo` of the project, which is made when it is missing.
        fn new(project: &Path) -> io::Result<Demo> {
            let root = make_folders(&fs::canonicalize(project)?, Path::new("target/demo"))?;
            Ok(Demo {
                home: make_folders(&root, Path::new("home"))?,
                bin: make_folders(&root, Path::new("bin"))?,
                note: root.join("filled"),
            })
        }

        /// Whether [`Demo::fill`] once came to its end. A file that is lost later does not count,
        /// or it would come back before anyone could see that.
        fn is_filled(&self) -> bool {
            fs::read_to_string(&self.note).is_ok_and(|text| text == FILLED)
        }

        /// Writes every made-up file and tool, also over an old one. Removes nothing.
        fn fill(&self) -> io::Result<()> {
            // Emptied first, so that it says nothing while this is unfinished.
            make_file(&self.note)?;
            for (path, size) in CACHES {
                // Real bytes, as an empty file of that length would take no room.
                self.made(path)?.write_all(&vec![1; *size])?;
            }
            for path in OWN_FILES {
                self.made(path)?.write_all(OWN_TEXT.as_bytes())?;
            }
            TOOLS.iter().try_for_each(|tool| self.make_tool(tool))?;
            make_file(&self.note)?.write_all(FILLED.as_bytes())
        }

        fn made(&self, below_home: &str) -> io::Result<File> {
            let below_home = Path::new(below_home);
            let folder = below_home.parent().unwrap_or(Path::new(""));
            make_folders(&self.home, folder)?;
            make_file(&self.home.join(below_home))
        }

        /// A script that names each file it removes by its whole path. It uses no variable, so
        /// it does the same to nothing else, whoever runs it and from wherever.
        fn make_tool(&self, tool: &Tool) -> io::Result<()> {
            let mut script = format!("#!/bin/sh\ncase \"$*\" in\n--version) echo {VERSION} ;;\n");
            for (question, folder) in tool.answers {
                let folder = quoted(&self.home.join(folder));
                script += &format!("'{question}') echo {folder} ;;\n");
            }
            for (command, files) in tool.removes {
                let files = files.iter().map(|file| quoted(&self.home.join(file)));
                let files = files.collect::<Vec<_>>().join(" ");
                script += &format!("'{command}') /bin/rm -f {files} ;;\n");
            }
            script += "*) exit 1 ;;\nesac\n";
            let path = self.bin.join(tool.name);
            make_file(&path)?.write_all(script.as_bytes())?;
            fs::set_permissions(&path, Permissions::from_mode(0o755))
        }

        /// Prints which caches are left, and whether every file of the person is as it was.
        fn check(&self, out: &mut dyn Write) -> io::Result<bool> {
            writeln!(out, "~ is the made-up home {}\n", self.home.display())?;
            writeln!(out, "Caches:")?;
            for (path, _) in CACHES {
                let state = cache_state(&self.home.join(path));
                writeln!(out, "  {state:<7}  ~/{path}")?;
            }
            writeln!(out, "\nYour own files, which nothing may remove:")?;
            for path in OWN_FILES {
                let state = own_file_state(&self.home.join(path));
                writeln!(out, "  {state:<7}  ~/{path}")?;
            }
            let mut own_files = OWN_FILES.iter();
            Ok(own_files.all(|path| is_kept(&self.home.join(path))))
        }

        /// The real program, with the made-up home and tools and no rule about caches locked.
        fn app(&self) -> Result<App, PortError> {
            let platform = MacPlatform::new(&self.home, self.bin.clone().into_os_string())?;
            Ok(App {
                rules: unlocked(),
                project_rules: rule::embedded_projects(),
                platform: platform.with_apps(Box::new(OnlyFirefox)),
            })
        }
    }

    /// The folder `below` inside `base`, each part of it made when it is missing. Fails at a link
    /// before anything is made behind it, as that could be anywhere.
    fn make_folders(base: &Path, below: &Path) -> io::Result<PathBuf> {
        let mut folder = base.to_owned();
        for part in below {
            folder.push(part);
            match fs::symlink_metadata(&folder) {
                Ok(found) if found.is_dir() => {}
                Ok(_) => return Err(not_made_here(&folder)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&folder)?,
                Err(error) => return Err(error),
            }
        }
        Ok(folder)
    }

    /// An empty file, also in place of an old one. Fails at a link of either kind: what is
    /// written there would change a file somewhere else.
    fn make_file(path: &Path) -> io::Result<File> {
        match fs::symlink_metadata(path) {
            Ok(found) if !found.is_file() || found.nlink() > 1 => Err(not_made_here(path)),
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            Ok(_) | Err(_) => File::create(path),
        }
    }

    fn not_made_here(path: &Path) -> io::Error {
        let path = path.display();
        io::Error::other(format!("{path} was not made by the demo, so it stops here"))
    }

    fn cache_state(path: &Path) -> &'static str {
        if path.exists() { "there" } else { "removed" }
    }

    fn own_file_state(path: &Path) -> &'static str {
        if is_kept(path) { "kept" } else { "LOST" }
    }

    fn is_kept(own_file: &Path) -> bool {
        fs::read_to_string(own_file).is_ok_and(|text| text == OWN_TEXT)
    }

    /// `path` as one word of a shell script.
    fn quoted(path: &Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
    }

    /// Every rule. One that was not tried yet is unlocked, and the others keep what they say.
    fn unlocked() -> Vec<Rule> {
        let mut rules = rule::embedded();
        for rule in &mut rules {
            if rule.evidence.verified == Verified::Pending {
                let text = "not really, unlocked for the demo";
                rule.evidence.verified = Verified::On(text.to_owned());
            }
        }
        rules
    }

    /// The arguments of the real program, except that `clean` always deletes: macOS moves files
    /// to the Trash of the account, whatever home this program was given.
    fn parsed(words: &[&str]) -> Result<Args, clap::Error> {
        let mut args = Args::try_parse_from([&["desilt"], words].concat())?;
        if let Some(Command::Clean(clean)) = &mut args.command {
            clean.permanent = true;
        }
        Ok(args)
    }

    pub(super) fn main() -> ExitCode {
        start().unwrap_or_else(|error| {
            eprintln!("demo: {error}");
            ExitCode::FAILURE
        })
    }

    fn start() -> io::Result<ExitCode> {
        // Such a build would lack the check that keeps it out of the home of the account.
        if !cfg!(debug_assertions) {
            return Err(io::Error::other("only a debug build may run the demo"));
        }
        let demo = Demo::new(Path::new(PROJECT))?;
        let words: Vec<String> = env::args().skip(1).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["reset"] => fill(&demo).map(|()| ExitCode::SUCCESS),
            ["check"] => check(&demo, &mut io::stdout().lock()),
            _ => run(&demo, &words),
        }
    }

    fn fill(demo: &Demo) -> io::Result<()> {
        demo.fill()?;
        eprintln!(
            "DEMO: every made-up file is in place, in {}",
            demo.home.display()
        );
        Ok(())
    }

    /// Never fills the home: that would hide what is lost.
    fn check(demo: &Demo, out: &mut dyn Write) -> io::Result<ExitCode> {
        if !demo.is_filled() {
            return Err(io::Error::other(
                "the made-up home is not complete; run `reset` first",
            ));
        }
        let all_kept = demo.check(out)?;
        Ok(ExitCode::from(u8::from(!all_kept)))
    }

    fn run(demo: &Demo, words: &[&str]) -> io::Result<ExitCode> {
        let args = match parsed(words) {
            Ok(args) => args,
            Err(error) => {
                error.print()?;
                return Ok(ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2)));
            }
        };
        if !demo.is_filled() {
            fill(demo)?;
        }
        // Not on stdout, where `--json` prints.
        eprintln!("{}\n", banner(demo));
        let app = demo
            .app()
            .map_err(|error| io::Error::other(format!("{error:?}")))?;
        let mut console = Console {
            interactive: io::stdin().is_terminal() && io::stdout().is_terminal(),
            out: &mut io::stdout().lock(),
            prompt: &mut Terminal,
        };
        desilt::run(args, &app, &mut console).or_else(|error| {
            render::error(&mut io::stderr(), &error)?;
            let is_usage = matches!(error, AppError::Usage(_));
            Ok(ExitCode::from(if is_usage { 2 } else { 1 }))
        })
    }

    fn banner(demo: &Demo) -> String {
        format!(
            "DEMO: a made-up home, {}. Firefox counts as running.\n\
             Files are deleted, not moved to your Trash, whatever `explain` says of the real \
             program.\n\
             Where the text says `desilt`, type `scripts/demo.sh`.",
            demo.home.display()
        )
    }

    #[cfg(test)]
    mod tests {
        use std::os::unix::fs::symlink;

        use tempfile::TempDir;

        use super::*;

        fn filled() -> (TempDir, Demo) {
            let temp = TempDir::new().unwrap();
            let demo = Demo::new(temp.path()).unwrap();
            demo.fill().unwrap();
            (temp, demo)
        }

        /// What the program prints, and its exit code.
        fn output(demo: &Demo, words: &[&str]) -> (String, ExitCode) {
            let args = parsed(words).unwrap();
            let mut out = Vec::new();
            let mut console = Console {
                out: &mut out,
                interactive: false,
                prompt: &mut Terminal,
            };
            let app = demo.app().unwrap();
            let code = desilt::run(args, &app, &mut console).unwrap();
            (String::from_utf8(out).unwrap(), code)
        }

        fn left(demo: &Demo) -> Vec<&'static str> {
            let paths = CACHES.iter().map(|(path, _)| *path);
            paths.filter(|path| demo.home.join(path).exists()).collect()
        }

        #[test]
        fn shows_every_rule_and_holds_only_firefox() {
            let (_temp, demo) = filled();

            let (printed, code) = output(&demo, &["scan"]);

            assert_eq!(code, ExitCode::SUCCESS);

            for rule in unlocked() {
                let mut lines = printed.lines();
                let line = lines.find(|line| line.contains(&rule.text.name));
                let line = line.unwrap_or_else(|| panic!("{}:\n{printed}", rule.id.0));
                let is_firefox = rule.id.0 == "firefox-cache";
                assert_eq!(line.contains("skipped"), is_firefox, "{line}");
            }
            assert!(printed.contains("Some Other App"), "{printed}");
            assert!(!printed.contains("not installed"), "{printed}");
        }

        #[test]
        fn cleaning_everything_keeps_every_own_file() {
            let (_temp, demo) = filled();
            let all: Vec<String> = unlocked().into_iter().map(|rule| rule.id.0).collect();

            let named = all.join(",");
            let (printed, code) = output(&demo, &["clean", "--yes", "--only", &named]);

            // Firefox was named, and is held.
            assert_eq!(code, ExitCode::from(3), "{printed}");
            let expected = [
                "Library/Caches/Firefox/Profiles/demo.default/cache2/entries/data",
                // `pnpm store prune` keeps what is in use.
                PNPM_USED,
                "Library/Caches/Some Other App/data",
            ];
            assert_eq!(left(&demo), expected);
            assert!(demo.check(&mut Vec::new()).unwrap());
            demo.fill().unwrap();
            assert_eq!(left(&demo).len(), CACHES.len());
        }

        #[test]
        fn cleaning_without_names_leaves_what_may_need_a_command() {
            let (_temp, demo) = filled();

            let (printed, code) = output(&demo, &["clean", "--yes"]);

            assert_eq!(code, ExitCode::SUCCESS, "{printed}");
            assert!(!left(&demo).contains(&NPM));
            // Some projects need `pnpm install` once that is gone.
            assert!(left(&demo).contains(&PNPM_UNUSED), "{printed}");
        }

        #[test]
        fn the_light_rule_of_uv_keeps_what_is_used() {
            let (_temp, demo) = filled();

            let words = ["clean", "--yes", "--only", "uv-cache-unused"];
            let (printed, code) = output(&demo, &words);

            assert_eq!(code, ExitCode::SUCCESS, "{printed}");
            assert!(left(&demo).contains(&UV_USED));
            assert!(!left(&demo).contains(&UV_UNUSED));
            assert_eq!(left(&demo).len(), CACHES.len() - 1);
            assert!(demo.check(&mut Vec::new()).unwrap());
        }

        #[test]
        fn nothing_goes_to_the_trash() {
            for words in [&["clean"][..], &["clean", "--yes"], &["clean", "--dry-run"]] {
                match parsed(words).unwrap().command {
                    Some(Command::Clean(clean)) => assert!(clean.permanent, "{words:?}"),
                    other => panic!("{other:?}"),
                }
            }
        }

        #[test]
        #[expect(clippy::disallowed_methods, reason = "loses a file of its own")]
        fn says_when_an_own_file_is_lost_or_changed() {
            let (_temp, demo) = filled();
            fs::write(demo.home.join(OWN_FILES[0]), "other").unwrap();
            fs::remove_file(demo.home.join(OWN_FILES[1])).unwrap();
            let mut out = Vec::new();

            let code = check(&demo, &mut out).unwrap();

            assert_eq!(code, ExitCode::FAILURE);
            let printed = String::from_utf8(out).unwrap();
            assert_eq!(printed.matches("LOST").count(), 2, "{printed}");
            assert!(!demo.home.join(OWN_FILES[1]).exists());
            assert!(demo.is_filled());
        }

        #[test]
        fn checks_nothing_before_the_home_is_complete() {
            let temp = TempDir::new().unwrap();
            let demo = Demo::new(temp.path()).unwrap();

            assert!(check(&demo, &mut Vec::new()).is_err());

            assert!(!demo.home.join(OWN_FILES[0]).exists());
        }

        #[test]
        fn makes_nothing_behind_a_link() {
            for link in [
                "target",
                "target/demo",
                "target/demo/home",
                "target/demo/bin",
            ] {
                let temp = TempDir::new().unwrap();
                let (project, outside) = (temp.path().join("in"), temp.path().join("out"));
                fs::create_dir(&outside).unwrap();
                fs::create_dir_all(project.join(link).parent().unwrap()).unwrap();
                symlink(&outside, project.join(link)).unwrap();

                assert!(Demo::new(&project).is_err(), "{link}");

                assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{link}");
            }
        }

        /// `link` gets a folder with a `config` of somebody else, and the made-up home.
        #[track_caller]
        fn stops_at(link: impl Fn(&Path, &Path) -> io::Result<()>) {
            let temp = TempDir::new().unwrap();
            let real = temp.path().join("real");
            fs::create_dir(&real).unwrap();
            fs::write(real.join("config"), "mine").unwrap();
            let demo = Demo::new(temp.path()).unwrap();
            link(&real, &demo.home).unwrap();

            assert!(demo.fill().is_err());

            assert_eq!(fs::read_to_string(real.join("config")).unwrap(), "mine");
            assert!(!demo.is_filled());
        }

        #[test]
        fn writes_over_no_file_that_a_link_leads_to() {
            stops_at(|real, home| symlink(real, home.join(".ssh")));
            stops_at(|real, home| {
                fs::create_dir(home.join(".ssh"))?;
                symlink(real.join("config"), home.join(".ssh/config"))
            });
            stops_at(|real, home| {
                fs::create_dir(home.join(".ssh"))?;
                fs::hard_link(real.join("config"), home.join(".ssh/config"))
            });
        }
    }
}
