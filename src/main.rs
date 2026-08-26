use anyhow::Result;
use clap::{Parser, Subcommand};

mod commands;
mod config;
mod jj;
mod ui;

use config::Config;

#[derive(Parser)]
#[command(name = "jf")]
#[command(version, about = "Beautiful workflow tool for Jujutsu VCS", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize jflow in the current repository
    Init {
        /// Skip interactive prompts and use defaults
        #[arg(short, long)]
        defaults: bool,

        /// Create a GitHub repository (uses gh CLI)
        #[arg(long)]
        github: bool,

        /// Force creating local .jflow.toml even if global config exists
        #[arg(short, long)]
        local: bool,
    },

    /// Show your stack with PR status
    Status,

    /// Push changes to GitHub, creating or updating PRs
    Push {
        /// Revset of changes to push (default: entire stack)
        #[arg(short, long)]
        revision: Option<String>,

        /// Push only this bookmark
        #[arg(short, long)]
        bookmark: Option<String>,

        /// Dry run - show what would be done
        #[arg(short = 'n', long)]
        dry_run: bool,
    },

    /// Clean up after PRs are merged
    Prune {
        /// Specific bookmark to prune (default: auto-detect merged)
        bookmark: Option<String>,

        /// Dry run - show what would be done
        #[arg(short = 'n', long)]
        dry_run: bool,
    },

}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Init { defaults, github, local }) => {
            // Init doesn't need existing config
            commands::init::run(defaults, github, local)?
        }
        None => {
            // No command = run status
            let config = Config::load_or_default()?;
            commands::status::run(&config)?
        }
        Some(cmd) => {
            // Other commands load config normally
            let config = Config::load_or_default()?;

            match cmd {
                Commands::Init { .. } => unreachable!(),
                Commands::Status => commands::status::run(&config)?,
                Commands::Push {
                    revision,
                    bookmark,
                    dry_run,
                } => commands::push::run(&config, revision.as_deref(), bookmark.as_deref(), dry_run)?,
                Commands::Prune { bookmark, dry_run } => {
                    commands::prune::run(&config, bookmark.as_deref(), dry_run)?
                }
            }
        }
    }

    Ok(())
}
