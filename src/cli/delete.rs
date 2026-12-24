use crate::app::context::AppContext;
use crate::filesystem::delete::{delete_dir, delete_file};

use anyhow::Context;
use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    #[command(subcommand)]
    action: DeleteCommands,
}

#[derive(Debug, Subcommand)]
enum DeleteCommands {
    /// Delete a file.
    File {
        path: PathBuf,
    },

    /// Delete a directory.
    Dir {
        path: PathBuf,
    },
}

pub(crate) struct DeleteManager;

impl DeleteManager {
    pub(crate) fn execute(&self, context: &AppContext, args: DeleteArgs) -> anyhow::Result<()> {
        match args.action {
            DeleteCommands::File { path } => self.delete_file(context, path),
            DeleteCommands::Dir { path } => self.delete_dir(context, path),
        }
    }

    fn delete_file(&self, context: &AppContext, path: PathBuf) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            context.ui.info(format!("Would delete file: {}", path.display()));
            return Ok(());
        }

        delete_file(&path).with_context(|| format!("could not delete file '{}'", path.display()))?;
        context.ui.success(format!("Deleted file: {}", path.display()));
        Ok(())
    }

    fn delete_dir(&self, context: &AppContext, path: PathBuf) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            context.ui.info(format!("Would delete directory: {}", path.display()));
            return Ok(());
        }

        delete_dir(&path, context.recursive)
            .with_context(|| format!("could not delete directory '{}'", path.display()))?;

        context.ui.success(format!("Deleted directory: {}", path.display()));
        Ok(())
    }
}
