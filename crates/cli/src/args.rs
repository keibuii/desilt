//! The command line.

use std::path::PathBuf;

/// Finds caches on this Mac and removes the ones you choose.
#[derive(Debug, clap::Parser)]
#[command(name = desilt_core::APP_NAME, version)]
pub struct Args {
    /// `None` means `scan`.
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Show what can be cleaned. Only reads (the default)
    Scan(ScanArgs),
    /// Remove caches, or build folders in your projects, after showing the plan. What a tool
    /// cleans is gone for good
    ///
    /// Everything else goes to the Trash, and takes up space until you empty it. With
    /// --permanent it is gone for good too. The plan says what will happen to each folder.
    Clean(CleanArgs),
    /// Show everything about one rule, with its source
    Explain(ExplainArgs),
}

#[derive(Debug, Default, clap::Args)]
pub struct ScanArgs {
    /// Print JSON, with sizes in bytes
    #[arg(long)]
    pub json: bool,
    /// Also show the size of Downloads and Trash, which macOS may ask you to allow
    #[arg(long, conflicts_with_all = ["named", "projects"])]
    pub personal: bool,
    #[command(flatten)]
    pub folders: Folders,
}

#[derive(Debug, clap::Args)]
pub struct CleanArgs {
    /// Show what would be done, and change nothing. With a folder, for all that can be chosen
    #[arg(long)]
    pub dry_run: bool,
    /// Take only these rules, by id, separated by commas. `scan --json` lists the ids. With a
    /// folder, these are the only kinds to choose from
    #[arg(long, value_name = "ID", value_delimiter = ',')]
    pub only: Vec<String>,
    /// Do not ask. Without --only, take what `scan` marks with [x]. With a folder, --only is
    /// needed, and everything of these kinds that can be chosen is taken
    #[arg(long)]
    pub yes: bool,
    /// Delete instead of moving to the Trash. This cannot be undone
    #[arg(long)]
    pub permanent: bool,
    #[command(flatten)]
    pub folders: Folders,
}

// Not a doc comment, which clap would print as what the command does.
// Where to look for build folders. When none is named, the command is about caches.
#[derive(Debug, Default, clap::Args)]
pub struct Folders {
    /// Look for build folders below this folder instead of caches. None is chosen for you. Can be
    /// given more than once
    #[arg(value_name = "FOLDER")]
    named: Vec<PathBuf>,
    /// How a folder had to be named at first. It goes on working for those who wrote it down.
    #[arg(long, value_name = "FOLDER", hide = true)]
    projects: Vec<PathBuf>,
}

impl Folders {
    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.projects.is_empty()
    }

    /// All of them, as the user wrote them.
    pub fn typed(&self) -> Vec<PathBuf> {
        [&self.named[..], &self.projects].concat()
    }
}

#[derive(Debug, clap::Args)]
pub struct ExplainArgs {
    /// The id of a rule, as `scan --json` shows it
    pub id: String,
}
