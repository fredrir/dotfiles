use clap::{Args as ClapArgs, Subcommand};
use std::path::PathBuf;

#[derive(Debug, ClapArgs)]
#[command(about = "Keep private material out of the repository")]
pub struct Args {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Scan {
        paths: Vec<PathBuf>,
        #[arg(long, conflicts_with = "commits")]
        staged: bool,
        #[arg(long)]
        commits: Vec<String>,
        #[arg(long)]
        review: bool,
        #[arg(long)]
        no_canaries: bool,
        #[arg(long)]
        all: bool,
    },
    Init,
    Enroll {
        label: String,
        key: Option<String>,
        #[arg(long)]
        using: Option<PathBuf>,
    },
    Revoke {
        label: String,
        #[arg(long)]
        using: Option<PathBuf>,
    },
    Roll {
        label: String,
        key: Option<String>,
        #[arg(long)]
        using: Option<PathBuf>,
    },
    Rekey {
        #[arg(long)]
        using: Option<PathBuf>,
    },
    Keys,
    Sync {
        #[arg(long)]
        rewrap: bool,
        #[arg(long)]
        using: Option<PathBuf>,
    },
    Doctor {
        #[arg(long)]
        all: bool,
    },
    Add(AddArgs),
    Edit { path: PathBuf },
    Apply {
        #[arg(short = 'n', long)]
        dry_run: bool,
        #[arg(long)]
        force: bool,
    },
    Status,
    Vars {
        #[arg(long)]
        unused: bool,
    },
    Clean {
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    #[command(name = "__redact", hide = true)]
    Redact,
    #[command(name = "key-command", hide = true)]
    KeyCommand,
}

#[derive(Debug, ClapArgs)]
pub struct AddArgs {
    pub path: PathBuf,
    #[arg(long, default_value = "")]
    pub pkg: String,
    #[arg(long)]
    pub shared: bool,
    #[arg(long)]
    pub linux: bool,
    #[arg(long)]
    pub arch: bool,
    #[arg(long)]
    pub ubuntu: bool,
    #[arg(long)]
    pub kde: bool,
    #[arg(long)]
    pub hyprland: bool,
    #[arg(long)]
    pub macos: bool,
    #[arg(long, conflicts_with = "no_marker")]
    pub marker: bool,
    #[arg(long)]
    pub no_marker: bool,
}

impl Command {
    pub fn mutates(&self) -> bool {
        !matches!(
            self,
            Self::Scan { .. }
                | Self::Keys
                | Self::KeyCommand
                | Self::Doctor { .. }
                | Self::Status
                | Self::Vars { .. }
                | Self::Redact
                | Self::Apply { dry_run: true, .. }
                | Self::Clean { dry_run: true }
        )
    }
}
