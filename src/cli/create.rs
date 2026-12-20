use crate::app::context::AppContext;
use crate::filesystem::create::{create_new_dir, create_new_file};

use anyhow::Context;
use clap::{Args, Subcommand};
use std::path::PathBuf;

/// Arguments accepted by `bro create`.
///
/// Follow this pattern when adding another command group: an Args struct
/// owns a nested Subcommand enum.
#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    #[command(subcommand)]
    action: CreateCommands,
}

#[derive(Debug, Subcommand)]
enum CreateCommands {
    /// Create a file.
    File {
        /// File path to create.
        path: PathBuf,
    },

    /// Create a directory, including missing parent directories.
    Dir {
        /// Directory path to create.
        path: PathBuf,
    },
}

pub(crate) struct CreateManager;

impl CreateManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: CreateArgs,
    ) -> anyhow::Result<()> {
        match args.action {
            CreateCommands::File { path } => self.create_file(context, path),
            CreateCommands::Dir { path } => self.create_dir(context, path),
        }
    }

    fn create_file(
        &self,
        context: &AppContext,
        path: PathBuf,
    ) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            if !context.quiet {
                println!("Would create file: {}", path.display());
            }
            return Ok(());
        }

        create_new_file(&path, context.force)
            .with_context(|| format!("could not create file '{}'", path.display()))?;

        if !context.quiet {
            println!("Created file: {}", path.display());
        }

        Ok(())
    }

    fn create_dir(
        &self,
        context: &AppContext,
        path: PathBuf,
    ) -> anyhow::Result<()> {
        let path = context.resolve_path(path);

        if context.dry_run {
            if !context.quiet {
                println!("Would create directory: {}", path.display());
            }
            return Ok(());
        }

        create_new_dir(&path)
            .with_context(|| format!("could not create directory '{}'", path.display()))?;

        if !context.quiet {
            println!("Created directory: {}", path.display());
        }

        Ok(())
    }
}
