use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand};
use workstation::{Completable, Completions};

#[derive(Parser)]
#[command(
    name = "dot-code-server",
    version,
    disable_version_flag = true,
    about = "Language server behind the dot-code VS Code extension"
)]
pub struct Cli {
    #[arg(
        short = 'v',
        long = "version",
        action = ArgAction::Version,
        help = "Print the version and exit"
    )]
    version: (),

    #[arg(long, hide = true)]
    stdio: bool,

    #[command(subcommand)]
    pub command: Option<Command>,

    #[command(flatten)]
    completions: Completions,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "Print a file as markdown")]
    Markdown(Markdown),
}

#[derive(Args)]
pub struct Markdown {
    #[arg(help = "File to print")]
    pub file: PathBuf,

    #[arg(
        short = 'e',
        long = "error",
        help = "Include errors, warnings and hovers"
    )]
    pub error: bool,

    #[arg(
        long,
        value_name = "SECONDS",
        default_value_t = 60,
        help = "Limit for headless language servers"
    )]
    pub timeout: u64,
}

impl Completable for Cli {
    fn completions(&self) -> &Completions {
        &self.completions
    }
}
