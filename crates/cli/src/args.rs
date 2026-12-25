//! The command line.

/// Finds caches on this Mac and says what removing them would free.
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
}

#[derive(Debug, clap::Args)]
pub struct ExplainArgs {
    /// The id of a rule, as `scan --json` shows it
    pub id: String,
}
