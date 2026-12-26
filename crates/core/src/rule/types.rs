//! What a rule is made of, and the only commands one may name.

/// A tool that may report and clean its own cache, with the only arguments it may get. A tool
/// with several caches, or several ways to clean one, has one entry for each, and a rule
/// matches the entry that has both its `ask` and its `clean`.
#[derive(Debug, Clone, Copy)]
pub struct OwnerTool {
    pub program: &'static str,
    pub ask: &'static [&'static str],
    pub clean: &'static [&'static str],
    /// What a rule for this tool must declare, because cleaning is not safe without it.
    pub precheck: Option<Precheck>,
    /// The folder to clean inside the one `ask` reports.
    pub subdir: Option<&'static str>,
    /// Whether `clean` keeps part of the cache.
    pub partial: bool,
    /// Where the tool keeps its cache by default. A trash rule may not reach into these.
    pub folders: &'static [&'static str],
}

/// Everything a rule can make this program execute. A rule file cannot extend it.
pub const OWNER_TOOLS: [OwnerTool; 7] = [
    OwnerTool {
        program: "uv",
        ask: &["cache", "dir"],
        clean: &["cache", "clean"],
        precheck: Some(Precheck::UvLinkModeNotSymlink),
        subdir: None,
        partial: false,
        folders: &["{home}/.cache/uv"],
    },
    OwnerTool {
        program: "uv",
        ask: &["cache", "dir"],
        clean: &["cache", "prune"],
        precheck: Some(Precheck::UvLinkModeNotSymlink),
        subdir: None,
        partial: true,
        folders: &["{home}/.cache/uv"],
    },
    OwnerTool {
        program: "npm",
        ask: &["config", "get", "cache"],
        clean: &["cache", "clean", "--force"],
        precheck: None,
        subdir: Some("_cacache"),
        partial: false,
        folders: &["{home}/.npm"],
    },
    OwnerTool {
        program: "pip3",
        ask: &["cache", "dir"],
        clean: &["cache", "purge"],
        precheck: None,
        subdir: None,
        partial: false,
        folders: &["{user_caches}/pip", "{home}/.cache/pip"],
    },
    OwnerTool {
        program: "pnpm",
        ask: &["store", "path"],
        clean: &["store", "prune"],
        precheck: Some(Precheck::Pnpm12_23OrLater),
        subdir: None,
        partial: true,
        folders: &["{home}/Library/pnpm"],
    },
    OwnerTool {
        program: "go",
        ask: &["env", "GOCACHE"],
        clean: &["clean", "-cache"],
        precheck: Some(Precheck::NoGoFuzzInputs),
        subdir: None,
        partial: false,
        folders: &["{user_caches}/go-build"],
    },
    OwnerTool {
        program: "go",
        ask: &["env", "GOMODCACHE"],
        clean: &["clean", "-modcache"],
        precheck: None,
        subdir: None,
        partial: false,
        folders: &["{home}/go/pkg/mod"],
    },
];

/// Whether `command` is how one of [`OWNER_TOOLS`] cleans its cache, program and arguments
/// exactly. Nothing else may be run to change a disk.
pub fn is_cleaning_command(command: &OwnerCommand) -> bool {
    OWNER_TOOLS
        .iter()
        .any(|tool| tool.program == command.program && command.args == tool.clean)
}

/// The name of a rule, which is also the name of its folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuleId(pub String);

/// What removing a cache costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// The application fills it again by itself.
    Safe,
    /// The user has to download or build something again.
    Rebuild,
}

/// A program and its fixed arguments, run without a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// Where the cache is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// Fixed patterns, each starting with `{home}/` or `{user_caches}/`.
    Paths(Vec<String>),
    /// The tool that owns the cache is asked for its folder.
    Ask {
        command: OwnerCommand,
        subdir: Option<String>,
    },
}

/// How the cache is cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Trash,
    /// The tool that owns the cache cleans it. `partial` when it keeps part of the folder.
    Command {
        command: OwnerCommand,
        partial: bool,
    },
}

/// A check written in code that must pass before a rule may clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precheck {
    UvLinkModeNotSymlink,
    /// `go clean -cache` keeps the fuzzing inputs, so a cache that holds some would free less
    /// than it was said to.
    NoGoFuzzInputs,
    /// Until 12.23.0 `pnpm store prune` also removed files that projects still used, and that
    /// version fixed the last such fault that pnpm's changelog names:
    /// <https://github.com/pnpm/pnpm/releases/tag/v12.23.0>
    Pnpm12_23OrLater,
}

/// Whether removing the cache has been tried for real.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verified {
    Pending,
    /// The versions and date of the trial: `<app> <version>, macOS <version>, <YYYY-MM-DD>`.
    On(String),
}

/// What holds a rule back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Safety {
    /// `.app` bundle names or executable names that must not be running.
    pub running: Vec<String>,
    /// Why this cache may hold Git repositories and still be removed.
    pub allow_git: Option<String>,
    pub precheck: Option<Precheck>,
}

/// What the user reads about a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleText {
    pub name: String,
    pub recreated_by: String,
    pub cost: String,
    pub after: Option<String>,
}

/// Why the cache is safe to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The official document, as an `https://` address.
    pub source: String,
    pub verified: Verified,
}

/// One cleaning rule that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub tier: Tier,
    pub location: Location,
    pub action: Action,
    pub safety: Safety,
    pub text: RuleText,
    pub evidence: Evidence,
}
