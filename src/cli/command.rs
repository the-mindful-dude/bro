use clap::{Parser, Subcommand};
use std::path::PathBuf;
use crate::filesystem::{create, delete};


#[derive(Parser)]
#[command(name = "bro", version, about= "A filesystem management CLI.")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
    #[arg(short, long, global=true)]
    verbose: bool,
    #[arg(short, long, global=true)]
    force: bool
}

#[derive(Subcommand)]
enum Commands {
    Create{
        path: PathBuf
    },
    Delete{
        path: PathBuf,
        #[arg(short, long)]
        recursive: bool
    }
}

pub fn run() {
    let cli = Cli::parse();

    if cli.verbose {
        println!("[DEBUG] verbose mode is on");
    }

    match cli.command {
        Commands::Create { path } => {
            println!("received path: {}", path.display());
            create::create()
        },
        Commands::Delete { path, recursive } => {
            println!("received path and recursive: {}, {}", path.display(), recursive);
            delete::delete()
        }
    }
}
