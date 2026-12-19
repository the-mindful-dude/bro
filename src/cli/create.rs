use clap::{Args, Subcommand};
use std::path::PathBuf;

use crate::filesystem::create::{create_new_file};

#[derive(Args)]
pub(super) struct CreateArgs {
    #[command(subcommand)]
    pub(super) action: CreateCommands
}

#[derive(Subcommand)]
pub enum CreateCommands {
    File{
        path: PathBuf
    },
    Dir{
        path: PathBuf,
        #[arg(short, long)]
        recursive: bool
    }
}

pub fn handle_create_commands(cmd: CreateCommands) {

    match cmd {
        CreateCommands::File { path } => {
            println!("create file path: {}", path.display());
            create_new_file(&path);
        },
        CreateCommands::Dir { path, recursive } => {
            println!("create dir path: {}", path.display());
        }
    };
}

