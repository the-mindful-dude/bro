use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Args)]
pub(super) struct DeleteArgs {
    #[command(subcommand)]
    pub(super) action: DeleteCommands,
}

#[derive(Subcommand)]
pub enum DeleteCommands {
    File {
        path: PathBuf,
    },
    Dir {
        path: PathBuf,
        #[arg(short, long)]
        recursive: bool,
    },
}

pub fn handle_delete_commands(cmd: DeleteArgs) {
    match cmd.action {
        DeleteCommands::File { path } => {
            println!("delete file path: {}", path.display());
        }
        DeleteCommands::Dir { path, recursive } => {
            println!("delete dir path: {}", path.display());
        }
    };
}
