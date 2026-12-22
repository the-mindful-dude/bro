use super::copy::CopyArgs;
use super::create::CreateArgs;
use super::delete::DeleteArgs;
use crate::app::{application::Application, context::AppContext};

use crate::utils::ui::Ui;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// bro command-line arguments.
///
/// Keep application-wide options here. Command-specific options belong in
/// the corresponding command module.
#[derive(Debug, Parser)]
#[command(name = "bro", version, about = "A filesystem management CLI.")]
pub(crate) struct Cli {
    #[command(subcommand)]
    command: Commands,

    #[arg(short, long, global = true)]
    force: bool,

    #[arg(short, long, global = true)]
    recursive: bool,

    #[arg(short, long, global = true, conflicts_with = "quiet")]
    verbose: bool,

    #[arg(short, long, global = true, conflicts_with = "verbose")]
    quiet: bool,

    #[arg(short, long, global = true)]
    yes: bool,

    #[arg(long, global = true)]
    json: bool,

    #[arg(long, global = true)]
    dry_run: bool,

    #[arg(long, value_name = "DIR", global = true)]
    cwd: Option<PathBuf>,

    #[arg(long, value_name = "FILE", global = true)]
    config: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Create files or directories.
    Create(CreateArgs),

    /// Delete files or directories.
    Delete(DeleteArgs),

    /// Copy file and directory
    Copy(CopyArgs),
}

pub(crate) fn run_cli() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let ui = Ui::new(cli.quiet, cli.verbose);

    let process_cwd = std::env::current_dir()?;
    let cwd = cli
        .cwd
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                process_cwd.join(path)
            }
        })
        .unwrap_or(process_cwd);

    let context = AppContext {
        cwd,
        config_path: cli.config,
        verbose: cli.verbose,
        quiet: cli.quiet,
        force: cli.force,
        recursive: cli.recursive,
        yes: cli.yes,
        json: cli.json,
        dry_run: cli.dry_run,
        ui,
    };

    Application::new(context).execute(cli.command)
}
