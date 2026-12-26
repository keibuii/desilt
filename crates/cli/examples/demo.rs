//! Every command on a made-up home, to try the ones that remove something as well.
//! `scripts/demo.sh` runs it, and `docs/demo.md` says what to try.
//!
//! It can only remove what it made itself: the home is one fixed folder inside `target`, the
//! tools are made up too, and `clean` always deletes, as macOS would move the files to the real
//! Trash.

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
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    use clap::Parser;
    use desilt::args::{Args, Command};
    use desilt::prompt::Terminal;
    use desilt::{App, Console, render};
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
    /// Reads as an empty settings file too.
    const OWN_TEXT: &str = "# Made up for the demo. No cleaning may remove this.\n";

    /// A made-up tool: what it answers, and which files it removes.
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
    }

    /// The made-up home, and the folder with the made-up tools.
    struct Demo {
        home: PathBuf,
        bin: PathBuf,
    }

    impl Demo {
        /// In the folder `root`, which is made when it is missing. Fails when a link leads out
        /// of `within`.
        fn new(root: &Path, within: &Path) -> io::Result<Demo> {
            for name in ["home", "bin"] {
                fs::create_dir_all(root.join(name))?;
            }
            let within = fs::canonicalize(within)?;
            let real = fs::canonicalize(root)?;
            let demo = Demo {
                home: fs::canonicalize(root.join("home"))?,
                bin: fs::canonicalize(root.join("bin"))?,
            };
            let is_plain = demo.home == real.join("home") && demo.bin == real.join("bin");
            if real.starts_with(&within) && real != within && is_plain {
                return Ok(demo);
            }
            let text = format!("{} is a link to another place", root.display());
            Err(io::Error::other(text))
        }

        fn is_filled(&self) -> bool {
            OWN_FILES.iter().all(|path| self.home.join(path).exists())
        }

        /// Writes every made-up file and tool, also over an old one. Removes nothing.
        fn fill(&self) -> io::Result<()> {
            for (path, size) in CACHES {
                // Real bytes, as an empty file of that length would take no room.
                self.made(path)?.write_all(&vec![1; *size])?;
            }
            for path in OWN_FILES {
                self.made(path)?.write_all(OWN_TEXT.as_bytes())?;
            }
            TOOLS.iter().try_for_each(|tool| self.make_tool(tool))
        }

        fn made(&self, below_home: &str) -> io::Result<File> {
            let path = self.home.join(below_home);
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            File::create(path)
        }

        /// A script that names each file it removes by its whole path. It uses no variable, so
        /// it does the same to nothing else, whoever runs it and from wherever.
        fn make_tool(&self, tool: &Tool) -> io::Result<()> {
            let mut script = "#!/bin/sh\ncase \"$*\" in\n".to_owned();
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
            fs::write(&path, script)?;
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

        /// The real program, with the made-up home and tools and every rule unlocked.
        fn app(&self) -> Result<App, PortError> {
            let platform = MacPlatform::new(&self.home, self.bin.clone().into_os_string())?;
            Ok(App {
                rules: unlocked(),
                platform: platform.with_apps(Box::new(OnlyFirefox)),
            })
        }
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

    fn unlocked() -> Vec<Rule> {
        let mut rules = rule::embedded();
        for rule in &mut rules {
            rule.evidence.verified = Verified::On("not really, unlocked for the demo".to_owned());
        }
        rules
    }

    /// Makes `clean` delete: macOS moves files to the Trash of the account, whatever home this
    /// program was given.
    fn without_the_trash(mut args: Args) -> Args {
        if let Some(Command::Clean(clean)) = &mut args.command {
            clean.permanent = true;
        }
        args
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
        let demo = Demo::new(&Path::new(PROJECT).join("target/demo"), Path::new(PROJECT))?;
        let words: Vec<String> = env::args().skip(1).collect();
        let is = |word: &str| words == [word];
        if is("reset") || !demo.is_filled() {
            demo.fill()?;
            eprintln!(
                "DEMO: every made-up file is in place, in {}",
                demo.home.display()
            );
        }
        if is("reset") {
            return Ok(ExitCode::SUCCESS);
        }
        if is("check") {
            let all_kept = demo.check(&mut io::stdout().lock())?;
            return Ok(ExitCode::from(u8::from(!all_kept)));
        }
        run(&demo, &words)
    }

    fn run(demo: &Demo, words: &[String]) -> io::Result<ExitCode> {
        let words = std::iter::once("desilt").chain(words.iter().map(String::as_str));
        let args = match Args::try_parse_from(words) {
            Ok(args) => without_the_trash(args),
            Err(error) => {
                error.print()?;
                return Ok(ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2)));
            }
        };
        // Not on stdout, where `--json` prints.
        eprintln!(
            "DEMO: a made-up home, {}. Firefox counts as running. Files are deleted, not moved \
             to your Trash.\n",
            demo.home.display()
        );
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
            Ok(ExitCode::FAILURE)
        })
    }

    #[cfg(test)]
    mod tests {
        use std::os::unix::fs::symlink;

        use tempfile::TempDir;

        use super::*;

        fn filled() -> (TempDir, Demo) {
            let temp = TempDir::new().unwrap();
            let demo = Demo::new(&temp.path().join("demo"), temp.path()).unwrap();
            demo.fill().unwrap();
            (temp, demo)
        }

        /// What the program prints, and its exit code.
        fn output(demo: &Demo, words: &[&str]) -> (String, ExitCode) {
            let args = Args::parse_from([&["desilt"], words].concat());
            let mut out = Vec::new();
            let mut console = Console {
                out: &mut out,
                interactive: false,
                prompt: &mut Terminal,
            };
            let app = demo.app().unwrap();
            let code = desilt::run(without_the_trash(args), &app, &mut console).unwrap();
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
        fn the_light_rule_of_uv_keeps_what_is_used() {
            let (_temp, demo) = filled();

            let words = ["clean", "--yes", "--only", "uv-cache-unused"];
            let (printed, code) = output(&demo, &words);

            assert_eq!(code, ExitCode::SUCCESS, "{printed}");
            assert!(left(&demo).contains(&UV_USED));
            assert!(!left(&demo).contains(&UV_UNUSED));
            assert_eq!(left(&demo).len(), CACHES.len() - 1);
        }

        #[test]
        fn nothing_goes_to_the_trash() {
            for words in [&["clean"][..], &["clean", "--yes"], &["clean", "--dry-run"]] {
                let args = Args::parse_from([&["desilt"], words].concat());
                match without_the_trash(args).command {
                    Some(Command::Clean(clean)) => assert!(clean.permanent, "{words:?}"),
                    other => panic!("{other:?}"),
                }
            }
        }

        #[test]
        fn says_when_an_own_file_is_lost_or_changed() {
            let (_temp, demo) = filled();
            fs::write(demo.home.join(OWN_FILES[0]), "other").unwrap();
            let mut out = Vec::new();

            assert!(!demo.check(&mut out).unwrap());

            let printed = String::from_utf8(out).unwrap();
            assert_eq!(printed.matches("LOST").count(), 1, "{printed}");
        }

        #[test]
        fn refuses_a_folder_that_leads_elsewhere() {
            let temp = TempDir::new().unwrap();
            let (inside, outside) = (temp.path().join("in"), temp.path().join("out"));
            fs::create_dir_all(&inside).unwrap();
            fs::create_dir_all(outside.join("home")).unwrap();
            symlink(&outside, inside.join("demo")).unwrap();
            assert!(Demo::new(&inside.join("demo"), &inside).is_err());
            fs::create_dir(inside.join("other")).unwrap();
            symlink(outside.join("home"), inside.join("other/home")).unwrap();
            assert!(Demo::new(&inside.join("other"), &inside).is_err());
        }
    }
}
