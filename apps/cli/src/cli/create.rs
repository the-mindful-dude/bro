use crate::app::context::AppContext;
use crate::utils::diagnostics::format_error;
use crate::filesystem::create::{create_new_dir, create_new_file};
use crate::output::{filesystem::{ResourceRef, ResourceType as OutputResourceType}, report::CommandReport};

use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub(crate) struct CreateArgs {
    #[command(subcommand)]
    action: Option<CreateCommands>,

    #[arg(value_name = "PATH", num_args = 1..)]
    paths: Vec<PathBuf>,

    /// Require the provider resource kind for every target.
    #[arg(long, value_name = "KIND")]
    kind: Option<String>,
}

#[derive(Debug, Subcommand)]
enum CreateCommands {
    /// Create one or more files. Every path must resolve to a file.
    File {
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
    },

    /// Create one or more directories. Every path must resolve to a directory.
    Dir {
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

impl CreateArgs {
    pub(crate) fn into_provider_request(self, context: &AppContext) -> anyhow::Result<platform::provider::OperationRequest> {
        let (paths, kind) = match self.action {
            Some(CreateCommands::File { paths }) => (paths, Some("file")),
            Some(CreateCommands::Dir { paths }) => (paths, Some("directory")),
            None => (self.paths, None),
        };
        anyhow::ensure!(!paths.is_empty(), "provide at least one path to create");
        let targets = paths.into_iter().map(|path| {
            context.resolve_path(path).to_string_lossy().into_owned()
        }).collect::<Vec<_>>();
        let mut request = platform::provider::OperationRequest::new(platform::provider::OperationKind::Create)
            .with_parameter("targets", serde_json::json!(targets));
        if let Some(kind) = kind {
            request = request.with_parameter("kind", kind);
        }
        Ok(request)
    }

    pub(crate) fn known_output_types(&self) -> Option<Vec<OutputResourceType>> {
        match self.action.as_ref() {
            Some(CreateCommands::File { .. }) => Some(vec![OutputResourceType::File]),
            Some(CreateCommands::Dir { .. }) => Some(vec![OutputResourceType::Directory]),
            None => None,
        }
    }
}

pub(crate) struct CreateManager;

impl CreateManager {
    #[cfg(test)]
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: CreateArgs,
    ) -> anyhow::Result<CommandReport> {
        match args.action {
            Some(CreateCommands::File { paths }) => {
                self.create_many(context, paths, Some(ResourceType::File))
            }
            Some(CreateCommands::Dir { paths }) => {
                self.create_many(context, paths, Some(ResourceType::Directory))
            }
            None => self.create_many(context, args.paths, None),
        }
    }

    pub(crate) fn execute_provider_targets(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected_type: Option<OutputResourceType>,
    ) -> anyhow::Result<CommandReport> {
        let expected_type = expected_type.map(|kind| match kind {
            OutputResourceType::File => ResourceType::File,
            OutputResourceType::Directory => ResourceType::Directory,
        });
        self.create_many(context, paths, expected_type)
    }

    pub(crate) fn execute_pipeline(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        resource_type: OutputResourceType,
    ) -> anyhow::Result<CommandReport> {
        let resource_type = match resource_type {
            OutputResourceType::File => ResourceType::File,
            OutputResourceType::Directory => ResourceType::Directory,
        };
        self.create_many(context, paths, Some(resource_type))
    }

    fn create_many(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected_type: Option<ResourceType>,
    ) -> anyhow::Result<CommandReport> {
        if paths.is_empty() {
            bail!("provide at least one path to create");
        }

        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(paths.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for input_path in paths {
            let path = context.resolve_path(input_path);
            let resource_type = expected_type.unwrap_or_else(|| Self::infer_resource_type(&path));
            let result = self.create_one(context, &path, resource_type);

            let (status, error) = match result {
                Ok(status) => {
                    succeeded += 1;
                    match &status {
                        CreateStatus::Created => report.success(format!(
                            "Created {}: {}",
                            resource_label(resource_type),
                            path.display()
                        )),
                        CreateStatus::Replaced => report.success(format!(
                            "Replaced {}: {}",
                            resource_label(resource_type),
                            path.display()
                        )),
                        CreateStatus::AlreadyExists => report.info(format!(
                            "{} already exists: {}",
                            resource_label(resource_type),
                            path.display()
                        )),
                        CreateStatus::Planned => report.info(format!(
                            "Would create {}: {}",
                            resource_label(resource_type),
                            path.display()
                        )),
                        CreateStatus::Failed => {}
                    }
                    (status, None)
                }
                Err(error) => {
                    failed += 1;
                    let message = format_error(&error);
                    report.error(format!("Could not create {}: {message}", path.display()));
                    (CreateStatus::Failed, Some(message))
                }
            };

            items.push(CreateItem {
                path: path.display().to_string(),
                resource_type,
                status,
                error,
            });
        }

        report.output = Some(crate::output::filesystem::output(items.iter()
            .filter(|item| !matches!(&item.status, CreateStatus::Failed))
            .map(|item| ResourceRef::new(
                PathBuf::from(&item.path),
                match item.resource_type { ResourceType::File => OutputResourceType::File, ResourceType::Directory => OutputResourceType::Directory },
            ))));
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
        resource_type: ResourceType,
    ) -> anyhow::Result<CreateStatus> {
        if context.dry_run {
            return Ok(CreateStatus::Planned);
        }

        match resource_type {
            ResourceType::File => {
                let existed = Self::is_file(path)
                    .with_context(|| format!("could not inspect '{}'", path.display()))?;

                if path.try_exists()? && !existed {
                    bail!(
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
                let existed = Self::is_directory(path)
                    .with_context(|| format!("could not inspect '{}'", path.display()))?;

                if path.try_exists()? && !existed {
                    bail!(
                        "path exists but is not a directory: {}",
                        path.display()
                    );
                }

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

    fn infer_resource_type(path: &Path) -> ResourceType {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_dir() => ResourceType::Directory,
            Ok(_) => ResourceType::File,
            Err(_) if has_trailing_separator(path) => ResourceType::Directory,
            Err(_) => ResourceType::File,
        }
    }

    fn is_file(path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => Ok(metadata.file_type().is_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn is_directory(path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => Ok(metadata.file_type().is_dir()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn has_trailing_separator(path: &Path) -> bool {
    let value = path.as_os_str().to_string_lossy();
    value.ends_with('/') || value.ends_with('\\')
}

fn resource_label(resource_type: ResourceType) -> &'static str {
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
            config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(),
            verbose: false,
            quiet: true,
            force: false,
            recursive: false,
            yes: false,
            json: false,
            dry_run: false,
            excludes: vec![],
            exclude_defaults: false,
            ui: Ui::new(true, false),
        }
    }

    #[test]
    fn recognizes_an_extensionless_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("Dockerfile");
        fs::write(&path, "FROM scratch")?;

        assert_eq!(CreateManager::infer_resource_type(&path), ResourceType::File);
        Ok(())
    }

    #[test]
    fn infers_file_and_directory_from_shorthand_paths() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let context = test_context(temp.path().to_path_buf());
        let args = CreateArgs {
            action: None,
            paths: vec![PathBuf::from("main.ts"), PathBuf::from("packages/")],
        };

        let report = CreateManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 0);
        assert!(temp.path().join("main.ts").is_file());
        assert!(temp.path().join("packages").is_dir());
        Ok(())
    }

    #[test]
    fn continues_after_one_path_fails() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let existing = temp.path().join("existing.txt");
        fs::write(&existing, "keep this content")?;

        let context = test_context(temp.path().to_path_buf());
        let args = CreateArgs {
            action: Some(CreateCommands::File {
                paths: vec![
                    PathBuf::from("existing.txt"),
                    PathBuf::from("new.txt"),
                ],
            }),
            paths: Vec::new(),
        };

        let report = CreateManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 1);
        assert!(temp.path().join("new.txt").is_file());
        assert_eq!(fs::read_to_string(existing)?, "keep this content");
        let data = report.data.expect("create report data should exist");
        assert_eq!(data["total"], 2);
        assert_eq!(data["succeeded"], 1);
        assert_eq!(data["failed"], 1);
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().items[0].kind.as_str(), "file");
        Ok(())
    }

    #[test]
    fn explicit_file_mode_rejects_a_directory() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("packages"))?;
        let context = test_context(temp.path().to_path_buf());
        let args = CreateArgs {
            action: Some(CreateCommands::File {
                paths: vec![PathBuf::from("packages")],
            }),
            paths: Vec::new(),
        };

        let report = CreateManager.execute(&context, args)?;
        assert_eq!(report.exit_code, 1);
        assert!(temp.path().join("packages").is_dir());
        Ok(())
    }
}
