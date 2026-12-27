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
    /// Remove caches, or build folders in your projects, after showing the plan
    ///
    /// What is removed goes to the Trash, and takes up space until you empty it. It is gone for
    /// good with --permanent, and when a tool cleans its own cache, as the plan then says.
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
    #[arg(long)]
    pub personal: bool,
    /// Look for build folders below this folder instead of caches. Can be given more than once
    #[arg(long, value_name = "FOLDER", conflicts_with = "personal")]
    pub projects: Vec<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct CleanArgs {
    /// Show what would be done, and change nothing. With --projects, for all that can be chosen
    #[arg(long)]
    pub dry_run: bool,
    /// Take only these rules, by id, separated by commas. `scan --json` lists the ids. With
    /// --projects, these are the only kinds to choose from
    #[arg(long, value_name = "ID", value_delimiter = ',')]
    pub only: Vec<String>,
    /// Do not ask. Without --only, take what `scan` marks with [x]. With --projects, --only is
    /// needed, and everything of these kinds that can be chosen is taken
    #[arg(long)]
    pub yes: bool,
    /// Delete instead of moving to the Trash. This cannot be undone
    #[arg(long)]
    pub permanent: bool,
    /// Remove build folders below this folder instead of caches. None is chosen for you. Can be
    /// given more than once
    #[arg(long, value_name = "FOLDER")]
    pub projects: Vec<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct ExplainArgs {
    /// The id of a rule, as `scan --json` shows it
    pub id: String,
}
