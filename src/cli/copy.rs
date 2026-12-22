use crate::app::context::AppContext;
use crate::filesystem::copy::copy;

use anyhow::Context;
use clap::{Args, Subcommand};
use std::path::{Path, PathBuf};

/// Arguments accepted by `bro copy`.
///
/// Follow this pattern when adding another command group: an Args struct
/// owns a nested Subcommand enum.
#[derive(Debug, Args)]
pub(crate) struct CopyArgs {
    #[command(subcommand)]
    action: Option<CopyCommands>,

    /// Source file to copy.
    source: Option<PathBuf>,
    /// Destination path
    destination: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum CopyCommands {
    /// Copy a file to another file or directory. to be specific
    File {
        /// Source file to copy.
        source: PathBuf,
        /// Destination path
        destination: PathBuf,
    },

    /// Copy a directory to another directory. to be specific
    Dir {
        /// Directory source path to copy.
        source: PathBuf,
        /// Destination path
        destination: PathBuf,
    },
}

pub(crate) struct CopyManager;

impl CopyManager {
    pub(crate) fn execute(&self, context: &AppContext, args: CopyArgs) -> anyhow::Result<()> {
        match args.action {
            Some(CopyCommands::File {
                source,
                destination,
            }) => self.copy_file(context, source, destination),
            Some(CopyCommands::Dir {
                source,
                destination,
            }) => self.copy_dir(context, source, destination),
            _ => {
                if Some(&args.source).is_some() && Some(&args.destination).is_some() {
                    self.copy_all(&context, args.source, args.destination)?;
                    return Ok(());
                }
                Ok(())
            }
        }
    }

    fn copy_file(
        &self,
        context: &AppContext,
        source: PathBuf,
        destination: PathBuf,
    ) -> anyhow::Result<()> {
        let source = context.resolve_path(source);
        let destination = context.resolve_path(destination);

        if !source.try_exists()? {
            println!("Source file '{}' does not exist.", source.display());
            return Ok(());
        }

        if source.is_dir() {
            println!(
                "Expected a file for source but received '{}'",
                source.display()
            );
            return Ok(());
        }

        if context.dry_run {
            if !context.quiet {
                context.ui.info(format!(
                    "Starting copy: {:?} -> {:?} (force={})",
                    source, destination, context.force
                ));
            }
            return Ok(());
        }

        copy(&source, &destination, true)?;

        if !context.quiet {
            context.ui.success(format!(
                "Copied {} to {}",
                source.display(),
                destination.display()
            ));
        }

        Ok(())
    }

    fn copy_dir(
        &self,
        context: &AppContext,
        source: PathBuf,
        destination: PathBuf,
    ) -> anyhow::Result<()> {
        let source = context.resolve_path(source);
        let destination = context.resolve_path(destination);

        if !source.try_exists()? {
            context.ui.error(format!(
                "Source file '{}' does not exist.",
                source.display()
            ));
            return Ok(());
        }

        if source.is_file() {
            context.ui.error(format!(
                "Expected a directory for source but received '{}'",
                source.display()
            ));
            return Ok(());
        }

        if context.dry_run {
            if !context.quiet {
                context.ui.info(format!(
                    "Starting copy: {:?} -> {:?} (force={})",
                    source, destination, context.force
                ));
            }
            return Ok(());
        }

        let pb = context.ui.progress_bar(0, "Copying...");

        copy(&source, &destination, context.force).with_context(|| {
            format!(
                "\ncould not copy directory '{}' to destination '{}'",
                source.display(),
                destination.display()
            )
        })?;

        pb.finish_and_clear();

        if !context.quiet {
            context.ui.success(format!(
                "Copied {} to {}",
                source.display(),
                destination.display()
            ));
        }

        Ok(())
    }

    fn copy_all(
        &self,
        context: &AppContext,
        source: Option<PathBuf>,
        destination: Option<PathBuf>,
    ) -> anyhow::Result<()> {
        let source = context.resolve_path(source.expect("Target must be provided"));
        let destination = context.resolve_path(destination.expect("Destination must be provided"));

        if !source.try_exists()? {
            context.ui.error(format!(
                "Source file '{}' does not exist.",
                source.display()
            ));
            return Ok(());
        }

        copy(&source, &destination, context.force)?;

        if !context.quiet {
            context.ui.success(format!(
                "Copied {} to {}",
                source.display(),
                destination.display()
            ));
        }

        Ok(())
    }
}
