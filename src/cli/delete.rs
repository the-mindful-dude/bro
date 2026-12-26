use crate::app::context::AppContext;
use crate::utils::diagnostics::format_error;
use crate::filesystem::delete::{delete_dir, delete_file};
use crate::output::{contract::{CommandOutput, ResourceType as OutputResourceType}, report::CommandReport};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    #[command(subcommand)] action: Option<DeleteCommands>,
    #[arg(value_name = "PATH", num_args = 1..)] paths: Vec<PathBuf>,
}
#[derive(Debug, Subcommand)]
enum DeleteCommands {
    File { #[arg(required = true, num_args = 1..)] paths: Vec<PathBuf> },
    Dir { #[arg(required = true, num_args = 1..)] paths: Vec<PathBuf> },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DeleteResourceType { File, Directory }
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum DeleteStatus { Deleted, Planned, Failed }
#[derive(Debug, Serialize)]
struct DeleteItem { path: String, resource_type: DeleteResourceType, status: DeleteStatus, error: Option<String> }
#[derive(Debug, Serialize)]
struct DeleteData { total: usize, succeeded: usize, failed: usize, items: Vec<DeleteItem> }

impl DeleteArgs {
    pub(crate) fn known_output_types(&self) -> Option<Vec<OutputResourceType>> {
        Some(Vec::new())
    }
}

pub(crate) struct DeleteManager;
impl DeleteManager {
    pub(crate) fn execute(&self, context: &AppContext, args: DeleteArgs) -> anyhow::Result<CommandReport> {
        let (paths, expected) = match args.action {
            Some(DeleteCommands::File { paths }) => (paths, Some(DeleteResourceType::File)),
            Some(DeleteCommands::Dir { paths }) => (paths, Some(DeleteResourceType::Directory)),
            None => (args.paths, None),
        };
        self.delete_many(context, paths, expected)
    }

    pub(crate) fn execute_pipeline(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected: Option<OutputResourceType>,
    ) -> anyhow::Result<CommandReport> {
        let expected = expected.map(|kind| match kind {
            OutputResourceType::File => DeleteResourceType::File,
            OutputResourceType::Directory => DeleteResourceType::Directory,
        });
        self.delete_many(context, paths, expected)
    }

    fn delete_many(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected: Option<DeleteResourceType>,
    ) -> anyhow::Result<CommandReport> {
        if paths.is_empty() { bail!("provide at least one path to delete"); }
        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(paths.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        for input in paths {
            let path = context.resolve_path(input);
            let result = (|| {
                let meta = fs::symlink_metadata(&path).with_context(|| format!("could not inspect '{}'", path.display()))?;
                let kind = if meta.file_type().is_dir() { DeleteResourceType::Directory }
                    else if meta.file_type().is_file() || meta.file_type().is_symlink() { DeleteResourceType::File }
                    else { bail!("unsupported filesystem entry: {}", path.display()) };
                if let Some(expected) = expected {
                    if expected != kind { bail!("expected a {}, but '{}' is a {}", label(expected), path.display(), label(kind)); }
                }
                if !context.dry_run {
                    match kind {
                        DeleteResourceType::File => delete_file(&path).with_context(|| format!("could not delete file '{}'", path.display()))?,
                        DeleteResourceType::Directory => delete_dir(&path, context.recursive).with_context(|| format!("could not delete directory '{}'; use --recursive for a non-empty directory", path.display()))?,
                    }
                }
                Ok((kind, if context.dry_run { DeleteStatus::Planned } else { DeleteStatus::Deleted }))
            })();
            match result {
                Ok((kind, status)) => {
                    succeeded += 1;
                    match status { DeleteStatus::Deleted => report.success(format!("Deleted {}: {}", label(kind), path.display())), DeleteStatus::Planned => report.info(format!("Would delete {}: {}", label(kind), path.display())), DeleteStatus::Failed => unreachable!() }
                    items.push(DeleteItem { path: path.display().to_string(), resource_type: kind, status, error: None });
                }
                Err(error) => {
                    failed += 1;
                    let message = format_error(&error);
                    report.error(format!("Could not delete {}: {message}", path.display()));
                    items.push(DeleteItem { path: path.display().to_string(), resource_type: expected.unwrap_or(DeleteResourceType::File), status: DeleteStatus::Failed, error: Some(message) });
                }
            }
        }
        report.output = Some(CommandOutput::filesystem(std::iter::empty()));
        report.data = Some(serde_json::to_value(DeleteData { total: items.len(), succeeded, failed, items })?);
        Ok(report)
    }
}
fn label(kind: DeleteResourceType) -> &'static str { match kind { DeleteResourceType::File => "file", DeleteResourceType::Directory => "directory" } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;
    fn context(cwd: PathBuf) -> AppContext { AppContext { cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(), verbose: false, quiet: true, force: false, recursive: false, yes: true, json: false, dry_run: false, excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false) } }

    #[test]
    fn deletes_multiple_files_and_continues_after_failure() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("a.txt"), "a")?;
        let report = DeleteManager.execute(&context(temp.path().to_path_buf()), DeleteArgs { action: Some(DeleteCommands::File { paths: vec![PathBuf::from("missing"), PathBuf::from("a.txt")] }), paths: vec![] })?;
        assert_eq!(report.exit_code, 1);
        assert!(!temp.path().join("a.txt").exists());
        assert_eq!(report.data.as_ref().unwrap()["succeeded"], 1);
        assert_eq!(report.data.as_ref().unwrap()["failed"], 1);
        assert!(report.output.as_ref().unwrap().resources.is_empty());
        Ok(())
    }
    #[test]
    fn dry_run_does_not_delete() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("a.txt"), "a")?;
        let mut ctx = context(temp.path().to_path_buf()); ctx.dry_run = true;
        let report = DeleteManager.execute(&ctx, DeleteArgs { action: None, paths: vec![PathBuf::from("a.txt")] })?;
        assert_eq!(report.exit_code, 0); assert!(temp.path().join("a.txt").exists()); Ok(())
    }
}
