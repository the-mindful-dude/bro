use crate::app::context::AppContext;
use crate::filesystem::{copy::copy, create::create_new_file};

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
    action: CopyCommands,
}

#[derive(Debug, Subcommand)]
enum CopyCommands {
    /// Copy a file to another file or directory.
    File {
        /// Source file to copy.
        source: PathBuf,
        /// Destination path
        destination: PathBuf,
    },

    /// Copy a directory to another directory.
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
            CopyCommands::File {
                source,
                destination,
            } => self.copy_file(context, source, destination),
            CopyCommands::Dir {
                source,
                destination,
            } => self.copy_dir(context, source, destination),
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
        } else if source.try_exists()? && !source.is_file() {
            println!(
                "Expected a file for source, but received a directory instead, '{}'",
                source.display()
            );
            return Ok(());
        }

        if destination.try_exists()? {
            if context.dry_run {
                if !context.quiet {
                    println!(
                        "Would copy file: '{}' to '{}'",
                        source.display(),
                        destination.display()
                    );
                }
                return Ok(());
            }

            if destination.is_dir() {
                let path = &destination;
                let file_name = source.file_name();
                match file_name {
                    Some(file) => {
                        let path = path.join(file);
                        create_new_file((&path).as_ref(), context.force)
                            .with_context(|| format!("Cannot create file '{}'", path.display()))?;

                        copy(&source, &path).with_context(|| {
                            format!(
                                "\ncould not copy file '{}' to destination '{}'",
                                source.display(),
                                path.display()
                            )
                        })?;

                        if !context.quiet {
                            println!(
                                "Copied file: '{}' to '{}'",
                                source.display(),
                                path.display()
                            );
                        }
                    }
                    None => {}
                }
            } else {
                copy(&source, &destination).with_context(|| {
                    format!(
                        "\ncould not copy file '{}' to destination '{}'",
                        source.display(),
                        destination.display()
                    )
                })?;

                if !context.quiet {
                    println!(
                        "Copied file: '{}' to '{}'",
                        source.display(),
                        destination.display()
                    );
                }
            }

            return Ok(());
        }

        copy(&source, &destination).with_context(|| {
            format!(
                "\ncould not copy file '{}' to destination '{}'",
                source.display(),
                destination.display()
            )
        })?;

        if !context.quiet {
            println!(
                "Copied file: '{}' to '{}'",
                source.display(),
                destination.display()
            );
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

        if context.dry_run {
            if !context.quiet {
                println!(
                    "Would copy directory: '{}' to '{}'",
                    source.display(),
                    destination.display()
                );
            }
            return Ok(());
        }

        copy(&source, &destination).with_context(|| {
            format!(
                "\ncould not copy directory '{}' to destination '{}'",
                source.display(),
                destination.display()
            )
        })?;

        if !context.quiet {
            println!(
                "Copied directory: '{}' to '{}'",
                source.display(),
                destination.display()
            );
        }

        Ok(())
    }
}
