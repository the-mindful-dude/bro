use clap::{Args, Subcommand};
use std::path::PathBuf;
use crate::app::context::{AppContext};

use crate::filesystem::create::create_new_file;

#[derive(Args)]
pub(super) struct CreateArgs {
    #[command(subcommand)]
    pub(super) action: CreateCommands,
}

struct Manager {
    pub context: &AppContext
}

#[derive(Subcommand)]
pub enum CreateCommands {
    File {
        path: PathBuf,
    },
    Dir {
        path: PathBuf,
        #[arg(short, long)]
        recursive: bool,
    },
}

pub fn handle_create_commands(context: &AppContext, cmd: CreateArgs) {
    let mg = Manager{
        context
    };

    match cmd.action {
        CreateCommands::File { path } => {
            println!("create file path: {}", path.display());
            mg.create_file();
            // create_new_file(&path);
        }
        CreateCommands::Dir { path, recursive } => {
            println!("create dir path: {}", path.display());
        }
    };
}


impl Manager {
    pub fn create_file(&self)
    {
        println!("i am the manager");
    }
}


