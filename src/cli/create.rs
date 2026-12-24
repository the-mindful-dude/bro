use crate::app::context::AppContext;
use crate::filesystem::create::{create_new_dir, create_new_file};
use crate::output::report::CommandReport;

use anyhow::Context;
use clap::{Args, Subcommand};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    #[command(subcommand)]
    action: CreateCommands,
}

#[derive(Debug, Subcommand)]
enum CreateCommands {
    /// Create one or more files.
    File {
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
    },

    /// Create one or more directories.
    Dir {
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum ResourceType {
    File,
    Directory,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum CreateStatus {
    Created,
    Replaced,
    AlreadyExists,
    Planned,
    Failed,
}

#[derive(Debug, Serialize)]
struct CreateItem {
    path: String,
    resource_type: ResourceType,
    status: CreateStatus,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct CreateData {
    total: usize,
    succeeded: usize,
    failed: usize,
    items: Vec<CreateItem>,
}

pub(crate) struct CreateManager;

impl CreateManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: CreateArgs,
    ) -> anyhow::Result<CommandReport> {
        match args.action {
            CreateCommands::File { paths } => {
                self.create_many(context, paths, ResourceType::File)
            }
            CreateCommands::Dir { paths } => {
                self.create_many(context, paths, ResourceType::Directory)
            }
        }
    }

    fn create_many(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        resource_type: ResourceType,
    ) -> anyhow::Result<CommandReport> {
        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(paths.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for input_path in paths {
            let path = context.resolve_path(input_path);
            let result = self.create_one(context, &path, &resource_type);

            let (status, error) = match result {
                Ok(status) => {
                    succeeded += 1;
                    match &status {
                        CreateStatus::Created => report.success(format!(
                            "Created {}: {}",
                            resource_label(&resource_type),
                            path.display()
                        )),
                        CreateStatus::Replaced => report.success(format!(
                            "Replaced {}: {}",
                            resource_label(&resource_type),
                            path.display()
                        )),
                        CreateStatus::AlreadyExists => report.info(format!(
                            "{} already exists: {}",
                            resource_label(&resource_type),
                            path.display()
                        )),
                        CreateStatus::Planned => report.info(format!(
                            "Would create {}: {}",
                            resource_label(&resource_type),
                            path.display()
                        )),
                        CreateStatus::Failed => {}
                    }
                    (status, None)
                }
                Err(error) => {
                    failed += 1;
                    let message = format!("{error:#}");
                    report.error(format!("Could not create {}: {message}", path.display()));
                    (CreateStatus::Failed, Some(message))
                }
            };

            items.push(CreateItem {
                path: path.display().to_string(),
                resource_type: match resource_type {
                    ResourceType::File => ResourceType::File,
                    ResourceType::Directory => ResourceType::Directory,
                },
                status,
                error,
            });
        }

        report.data = Some(serde_json::to_value(CreateData {
            total: items.len(),
            succeeded,
            failed,
            items,
        })?);

        Ok(report)
    }

    fn create_one(
        &self,
        context: &AppContext,
        path: &Path,
        resource_type: &ResourceType,
    ) -> anyhow::Result<CreateStatus> {
        if context.dry_run {
            return Ok(CreateStatus::Planned);
        }

        match resource_type {
            ResourceType::File => {
                let existed = Self::is_file(path)
                    .with_context(|| format!("could not inspect '{}'", path.display()))?;

                if path.try_exists()? && !existed {
                    anyhow::bail!(
                        "path exists but is not a regular file: {}",
                        path.display()
                    );
                }

                create_new_file(path, context.force)
                    .with_context(|| format!("could not create file '{}'", path.display()))?;

                Ok(if existed {
                    CreateStatus::Replaced
                } else {
                    CreateStatus::Created
                })
            }
            ResourceType::Directory => {
                let existed = path.is_dir();

                create_new_dir(path)
                    .with_context(|| format!("could not create directory '{}'", path.display()))?;

                Ok(if existed {
                    CreateStatus::AlreadyExists
                } else {
                    CreateStatus::Created
                })
            }
        }
    }

    fn is_file(path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => Ok(metadata.file_type().is_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn resource_label(resource_type: &ResourceType) -> &'static str {
    match resource_type {
        ResourceType::File => "file",
        ResourceType::Directory => "directory",
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    fn test_context(cwd: PathBuf) -> AppContext {
        AppContext {
            cwd,
            config_path: None,
            verbose: false,
            quiet: true,
            force: false,
            recursive: false,
            yes: false,
            json: false,
            dry_run: false,
            ui: Ui::new(true, false),
        }
    }

    #[test]
    fn recognizes_an_extensionless_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("Dockerfile");
        fs::write(&path, "FROM scratch")?;

        assert!(CreateManager::is_file(&path)?);
        Ok(())
    }

    #[test]
    fn continues_after_one_path_fails() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let existing = temp.path().join("existing.txt");
        fs::write(&existing, "keep this content")?;

        let context = test_context(temp.path().to_path_buf());
        let args = CreateArgs {
            action: CreateCommands::File {
                paths: vec![
                    PathBuf::from("existing.txt"),
                    PathBuf::from("new.txt"),
                ],
            },
        };

        let report = CreateManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 1);
        assert!(temp.path().join("new.txt").is_file());
        assert_eq!(fs::read_to_string(existing)?, "keep this content");
        let data = report.data.expect("create report data should exist");
        assert_eq!(data["total"], 2);
        assert_eq!(data["succeeded"], 1);
        assert_eq!(data["failed"], 1);
        Ok(())
    }
}
