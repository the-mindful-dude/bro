use clap::{Subcommand};
use std::path::PathBuf;

#[derive(subcommand)]
enum CreateCommands {
    File{
        path: PathBuf
    },
    Dir{
        path: PathBuf,
        #[arg(short, long)]
        recursive: bool
    }
}