use crate::filesystem::{delete};
use super::create::{handle_create_commands, CreateArgs};
use super::delete::{handle_delete_commands, DeleteArgs};

use clap::{Parser, Subcommand};
use std::path::PathBuf;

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

#[derive(Subcommand)]
enum Commands {
    /// Create files or folders
    Create(CreateArgs),
    Delete(DeleteArgs),
}

pub fn run() {
    let cli = Cli::parse();

    if cli.verbose {
        println!("[DEBUG] verbose mode is on");
    }
    cli.get_app_context();

    match cli.command {
        Commands::Create(cmd) => handle_create_commands(cmd.action),
        Commands::Delete(cmd) => handle_delete_commands(cmd.action),
    }
}
