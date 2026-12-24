use crate::app::context::AppContext;
use crate::filesystem::create::{create_new_dir, create_new_file};

use anyhow::Context;
use clap::{Args, Subcommand};
use std::path::{Path, PathBuf};

/// Arguments accepted by `bro create`.
///
/// Follow this pattern when adding another command group: an Args struct
/// owns a nested Subcommand enum.
#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    #[command(subcommand)]
    action: Option<CreateCommands>,

    paths: Option<Vec<PathBuf>>,
}

#[derive(Debug, Subcommand)]
enum CreateCommands {
    /// Create a file.
    File {
        /// File path to create.
        paths: Vec<PathBuf>,
    },

    /// Create a directory, including missing parent directories.
    Dir {
        /// Directory path to create.
        paths: Vec<PathBuf>,
    },
}

pub(crate) struct CreateManager;

impl CreateManager {
    pub(crate) fn execute(&self, context: &AppContext, args: CreateArgs) -> anyhow::Result<()> {
        match args.action {
            Some(CreateCommands::File { paths }) => self.create_files(context, paths),
            Some(CreateCommands::Dir { paths }) => self.create_dirs(context, paths),

            _ => {
                match args.paths {
                    Some(pts) => self.create_all(context, pts),
                    None => {
                        context.ui.error("No arguments ware passed");
                        Ok(())
                    }
                }
            }
        }
    }

    fn create_files(&self, context: &AppContext, paths: Vec<PathBuf>) -> anyhow::Result<()> {
        for path in paths {
            let path = context.resolve_path(path);

            context.ui.spinner(format!("[{}]", path.display()));

            create_new_file(&path, context.force)
                .with_context(|| format!("could not create file '{}'", path.display()))?;

            if !context.quiet {
                context.ui.success(format!("Created [{}]", path.display()));
            }
        }

        Ok(())
    }

    fn create_dirs(&self, context: &AppContext, paths: Vec<PathBuf>) -> anyhow::Result<()> {
        for path in paths {
            let path = context.resolve_path(path);

            context.ui.spinner(format!("[{}]", path.display()));

            create_new_dir(&path)
                .with_context(|| format!("could not create directory '{}'", path.display()))?;

            if !context.quiet {
                context.ui.success(format!("Created [{}]", path.display()));
            }
        }
        Ok(())
    }

    fn create_all(&self, context: &AppContext, paths: Vec<PathBuf>) -> anyhow::Result<()> {
        for path in paths {
            let path = context.resolve_path(path);
            let ui = &context.ui;

            ui.spinner(format!("[{}]", path.display()));

            if CreateManager::is_file(&path) {
                create_new_file(&path, context.force)
                    .with_context(|| format!("could not create file '{}'", path.display()))?;
                if !context.quiet {
                    ui.success(format!("File [{}]", path.display()))
                }
            }else {
                create_new_dir(&path)
                    .with_context(|| format!("could not create directory '{}'", path.display()))?;
                if !context.quiet {
                    ui.success(format!("Directory [{}]", path.display()))
                }
            }
        }

        Ok(())
    }

    fn is_file(path: &Path) -> bool {
        // TODO: implement a real check hare
        !path.extension().is_none()
    }
}
