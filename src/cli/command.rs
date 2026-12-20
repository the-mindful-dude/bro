use super::create::{CreateArgs, handle_create_commands};
use super::delete::{DeleteArgs, handle_delete_commands};
use crate::app::context::{AppContext};
use crate::filesystem::delete;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use anyhow;

#[derive(Parser)]
#[command(name = "bro", version, about = "A filesystem management CLI.")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
    #[arg(short, long, global = true)]
    verbose: bool,
    #[arg(short, long, global = true)]
    force: bool,
}

struct CLIManager<'a, > {
    pub context: &'a AppContext
}

#[derive(Subcommand)]
enum Commands {
    /// Create files or folders
    Create(CreateArgs),
    Delete(DeleteArgs),
}

impl CLIManager {
    pub fn execute(&self) -> anyhow::Result<()> {
        let cli = Cli::parse();

        if cli.verbose {
            println!("[DEBUG] verbose mode is on");
        }

        match cli.command {
            Commands::Create(cmd) => Ok(handle_create_commands(&self.context, cmd)),
            Commands::Delete(cmd) => Ok(handle_delete_commands(cmd)),
        }
    }
}

pub fn run_cli(context: &AppContext) -> anyhow::Result<()> {
    CLIManager{
        context
    };

    Ok(())
}
