use crate::app::context::AppContext;

use clap::{Args, Subcommand};
use std::path::PathBuf;

/// Arguments accepted by `bro delete`.
#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    #[command(subcommand)]
    action: DeleteCommands,
}

#[derive(Debug, Subcommand)]
enum DeleteCommands {
    /// Delete a file.
    File {
        /// File path to delete.
        path: PathBuf,
    },

    /// Delete a directory.
    Dir {
        /// Directory path to delete.
        path: PathBuf,
    },
}

pub(crate) struct DeleteManager;

impl DeleteManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: DeleteArgs,
    ) -> anyhow::Result<()> {
        match args.action {
            DeleteCommands::File { path } => {
                let path = context.resolve_path(path);
                println!("Delete file operation is not implemented yet: {}", path.display());
            }
            DeleteCommands::Dir { path } => {
                let path = context.resolve_path(path);
                if context.recursive {
                    println!("Recursive directory deletion is not implemented yet: {}", path.display());
                } else {
                    println!("Directory deletion is not implemented yet: {}", path.display());
                }
            }
        }

        Ok(())
    }
}
