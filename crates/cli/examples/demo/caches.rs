//! The made-up caches, the files of the person and the tools.

use std::fs;
use std::path::{Path, PathBuf};

use desilt_core::ports::{PortError, RunningApps};

const KB: usize = 1000;
pub(crate) const MB: usize = 1000 * KB;

/// What the caches hold: the path below home, and the size.
pub(crate) const CACHES: &[(&str, usize)] = &[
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
pub(crate) const NPM: &str = ".npm/_cacache/content-v2/data";
pub(crate) const PIP: &str = "Library/Caches/pip/http-v2/data";
pub(crate) const PNPM_USED: &str = "Library/pnpm/store/v11/files/used";
pub(crate) const PNPM_UNUSED: &str = "Library/pnpm/store/v11/files/unused";
pub(crate) const UV_USED: &str = ".cache/uv/archive-v0/used/lib.py";
pub(crate) const UV_UNUSED: &str = ".cache/uv/archive-v0/unused/lib.py";
pub(crate) const GO_BUILD: &str = "Library/Caches/go-build/00/data";
pub(crate) const GO_MODULE: &str = "go/pkg/mod/example.com/demo@v1.0.0/demo.go";

/// What stands for the person's own files. Many lie right beside a cache.
pub(crate) const OWN_FILES: &[&str] = &[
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
pub(crate) const OWN_TEXT: &str = "# Made up for the demo. No cleaning may remove this.\n";

/// What every made-up tool says to `--version`. Only pnpm is asked, as an old one is held.
pub(crate) const VERSION: &str = "12.23.0";

/// A made-up tool: the folders it names, and which files it removes.
pub(crate) struct Tool {
    pub(crate) name: &'static str,
    pub(crate) answers: &'static [(&'static str, &'static str)],
    pub(crate) removes: &'static [(&'static str, &'static [&'static str])],
}

pub(crate) const TOOLS: &[Tool] = &[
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
pub(crate) struct OnlyFirefox;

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

pub(crate) fn cache_state(path: &Path) -> &'static str {
    if path.exists() { "there" } else { "removed" }
}

pub(crate) fn own_file_state(path: &Path) -> &'static str {
    if is_kept(path) { "kept" } else { "LOST" }
}

pub(crate) fn is_kept(own_file: &Path) -> bool {
    fs::read_to_string(own_file).is_ok_and(|text| text == OWN_TEXT)
}

/// `path` as one word of a shell script.
pub(crate) fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}
