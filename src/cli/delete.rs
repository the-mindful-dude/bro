use crate::app::context::AppContext;
use crate::filesystem::delete::{delete_dir, delete_file};

use clap::{Args, Subcommand};
use std::path::PathBuf;
use anyhow::Context;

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
            DeleteCommands::File { path } => self.delete_file(context, path),
            DeleteCommands::Dir { path } => self.delete_dir(context, path),
        }.expect("Cannot perform operation");

        Ok(())
    }

    fn delete_file(
        &self,
        context: &AppContext,
        path: PathBuf
    ) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            if !context.quiet {
                println!("Would delete file: {}", path.display());
            }
            return Ok(());
        }

        delete_file(&path)
            .with_context(|| format!("\nError deleting file: {}", path.display()))?;

        if !context.quiet {
            println!("Deleted file: {}", path.display());
        }

        Ok(())
    }

    fn delete_dir(
        &self,
        context: &AppContext,
        path: PathBuf
    ) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            if !context.quiet {
                println!("Would delete directory: {}", path.display());
            }
            return Ok(());
        }

        delete_dir(&path, context.recursive)
            .with_context(|| format!("\nError deleting directory: {}", path.display()))?;

        if !context.quiet {
            println!("Deleted directory: {}", path.display());
        }

        Ok(())
    }
}
