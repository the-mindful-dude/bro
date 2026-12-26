use crate::app::context::AppContext;
use crate::utils::diagnostics::format_error;
use crate::filesystem::delete::{delete_dir, delete_file, quarantine};
use crate::output::{filesystem::ResourceType as OutputResourceType, report::CommandReport};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::{collections::HashSet, fs, path::{Path, PathBuf}};

#[derive(Debug, Args)]
pub(crate) struct DeleteArgs {
    /// Permanently remove resources instead of moving them to a recoverable sibling path.
    #[arg(long)]
    permanent: bool,
    #[command(subcommand)]
    action: Option<DeleteCommands>,
    #[arg(value_name = "PATH", num_args = 1..)]
    paths: Vec<PathBuf>,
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
enum DeleteStatus { Deleted, Recovered, Planned, Failed }
#[derive(Debug, Serialize)]
struct DeleteItem {
    path: String,
    resource_type: DeleteResourceType,
    status: DeleteStatus,
    recovery_path: Option<String>,
    error: Option<String>,
}
#[derive(Debug, Serialize)]
struct DeleteData { total: usize, succeeded: usize, failed: usize, items: Vec<DeleteItem> }

struct DeletePlan {
    path: PathBuf,
    identity: PathBuf,
    kind: DeleteResourceType,
}

impl DeleteArgs {
    pub(crate) fn into_provider_request(self, context: &AppContext) -> anyhow::Result<bro::provider::OperationRequest> {
        let (paths, kind) = match self.action {
            Some(DeleteCommands::File { paths }) => (paths, Some("file")),
            Some(DeleteCommands::Dir { paths }) => (paths, Some("directory")),
            None => (self.paths, None),
        };
        anyhow::ensure!(!paths.is_empty(), "provide at least one path to delete");
        let inputs = paths.into_iter().map(|input| {
            let path = context.resolve_path(input);
            let metadata = fs::symlink_metadata(&path)
                .with_context(|| format!("could not inspect '{}'", path.display()))?;
            let kind = if metadata.file_type().is_dir() { "directory" } else { "file" };
            Ok(bro::resource::ResourceDescriptor::new(
                path.to_string_lossy().into_owned(), kind, Some(path.to_string_lossy().into_owned())
            )?.with_provider("filesystem"))
        }).collect::<anyhow::Result<Vec<_>>>()?;
        let mut request = bro::provider::OperationRequest::new(bro::provider::OperationKind::Delete)
            .with_inputs(inputs)
            .with_parameter("permanent", self.permanent);
        if let Some(kind) = kind {
            request = request.with_parameter("kind", kind);
        }
        Ok(request)
    }
}
    pub(crate) fn known_output_types(&self) -> Option<Vec<OutputResourceType>> { Some(Vec::new()) }
}

pub(crate) struct DeleteManager;
impl DeleteManager {
    pub(crate) fn execute(&self, context: &AppContext, args: DeleteArgs) -> anyhow::Result<CommandReport> {
        let (paths, expected) = match args.action {
            Some(DeleteCommands::File { paths }) => (paths, Some(DeleteResourceType::File)),
            Some(DeleteCommands::Dir { paths }) => (paths, Some(DeleteResourceType::Directory)),
            None => (args.paths, None),
        };
        self.delete_many(context, paths, expected, args.permanent)
    }

    pub(crate) fn execute_provider(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected: Option<OutputResourceType>,
        permanent: bool,
    ) -> anyhow::Result<CommandReport> {
        let expected = expected.map(|kind| match kind {
            OutputResourceType::File => DeleteResourceType::File,
            OutputResourceType::Directory => DeleteResourceType::Directory,
        });
        self.delete_many(context, paths, expected, permanent)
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
        self.delete_many(context, paths, expected, false)
    }

    fn delete_many(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        expected: Option<DeleteResourceType>,
        permanent: bool,
    ) -> anyhow::Result<CommandReport> {
        if paths.is_empty() { bail!("provide at least one path to delete"); }
        let plans = preflight_delete_batch(context, paths, expected, context.recursive, permanent)?;
        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(plans.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for plan in plans {
            let result = if context.dry_run {
                Ok((DeleteStatus::Planned, None))
            } else if permanent {
                let deletion = match plan.kind {
                    DeleteResourceType::File => delete_file(&plan.path),
                    DeleteResourceType::Directory => delete_dir(&plan.path, context.recursive),
                };
                deletion.with_context(|| format!("could not permanently delete '{}'", plan.path.display()))
                    .map(|()| (DeleteStatus::Deleted, None))
            } else {
                quarantine(&plan.path)
                    .with_context(|| format!("could not move '{}' to a recovery path", plan.path.display()))
                    .map(|recovery| (DeleteStatus::Recovered, Some(recovery)))
            };

            match result {
                Ok((status, recovery)) => {
                    succeeded += 1;
                    match status {
                        DeleteStatus::Deleted => report.success(format!("Permanently deleted {}: {}", label(plan.kind), plan.path.display())),
                        DeleteStatus::Recovered => report.success(format!("Moved {} to recovery path: {}", label(plan.kind), recovery.as_ref().expect("recovery path").display())),
                        DeleteStatus::Planned => report.info(format!("Would delete {}: {}", label(plan.kind), plan.path.display())),
                        DeleteStatus::Failed => unreachable!(),
                    }
                    items.push(DeleteItem {
                        path: plan.path.display().to_string(),
                        resource_type: plan.kind,
                        status,
                        recovery_path: recovery.map(|path| path.display().to_string()),
                        error: None,
                    });
                }
                Err(error) => {
                    failed += 1;
                    let message = format_error(&error);
                    report.error(format!("Could not delete {}: {message}", plan.path.display()));
                    items.push(DeleteItem {
                        path: plan.path.display().to_string(),
                        resource_type: plan.kind,
                        status: DeleteStatus::Failed,
                        recovery_path: None,
                        error: Some(message),
                    });
                }
            }
        }
        report.output = Some(crate::output::filesystem::output(std::iter::empty()));
        report.data = Some(serde_json::to_value(DeleteData { total: items.len(), succeeded, failed, items })?);
        Ok(report)
    }
}

fn preflight_delete_batch(
    context: &AppContext,
    inputs: Vec<PathBuf>,
    expected: Option<DeleteResourceType>,
    recursive: bool,
    permanent: bool,
) -> anyhow::Result<Vec<DeletePlan>> {
    let cwd = fs::canonicalize(&context.cwd)
        .with_context(|| format!("could not resolve working directory '{}'", context.cwd.display()))?;
    let mut plans = Vec::with_capacity(inputs.len());
    let mut identities = HashSet::new();

    for input in inputs {
        let path = context.resolve_path(input);
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("could not inspect '{}'", path.display()))?;
        let kind = if metadata.file_type().is_dir() {
            DeleteResourceType::Directory
        } else if metadata.file_type().is_file() || metadata.file_type().is_symlink() {
            DeleteResourceType::File
        } else {
            bail!("unsupported filesystem entry: {}", path.display());
        };
        if let Some(expected) = expected {
            if expected != kind {
                bail!("expected a {}, but '{}' is a {}", label(expected), path.display(), label(kind));
            }
        }

        let name = path.file_name().context("refusing to delete a filesystem root")?;
        if name.to_string_lossy().starts_with(".bro-trash-") && !permanent {
            bail!("recovery paths cannot be deleted normally; use 'bro restore' to recover them or --permanent to destroy them");
        }
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let canonical_parent = fs::canonicalize(parent)
            .with_context(|| format!("could not resolve parent directory '{}'", parent.display()))?;
        let identity = canonical_parent.join(name);

        if identity.parent().is_none() || identity == Path::new("/") {
            bail!("refusing to delete a filesystem root: {}", path.display());
        }
        if kind == DeleteResourceType::Directory && (cwd == identity || cwd.starts_with(&identity)) {
            bail!("refusing to delete the current working directory or one of its parents: {}", path.display());
        }
        if !identities.insert(identity.clone()) {
            bail!("the delete batch contains the same resource more than once: {}", path.display());
        }
        if kind == DeleteResourceType::Directory && !recursive {
            let mut entries = fs::read_dir(&path)
                .with_context(|| format!("could not inspect directory '{}'", path.display()))?;
            if entries.next().transpose()?.is_some() {
                bail!("directory is not empty: {}; use --recursive to remove its contents", path.display());
            }
        }
        plans.push(DeletePlan { path, identity, kind });
    }

    for (index, plan) in plans.iter().enumerate() {
        for other in plans.iter().skip(index + 1) {
            let overlaps = (plan.kind == DeleteResourceType::Directory && other.identity.starts_with(&plan.identity))
                || (other.kind == DeleteResourceType::Directory && plan.identity.starts_with(&other.identity));
            if overlaps {
                bail!(
                    "delete batch contains overlapping paths: '{}' and '{}'",
                    plan.path.display(),
                    other.path.display()
                );
            }
        }
    }
    Ok(plans)
}

fn label(kind: DeleteResourceType) -> &'static str {
    match kind { DeleteResourceType::File => "file", DeleteResourceType::Directory => "directory" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    fn context(cwd: PathBuf) -> AppContext {
        AppContext {
            cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(),
            verbose: false, quiet: true, force: false, recursive: false, yes: true, json: false,
            dry_run: false, excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        }
    }

    fn args(paths: Vec<PathBuf>, permanent: bool) -> DeleteArgs {
        DeleteArgs { permanent, action: None, paths }
    }

    #[test]
    fn delete_moves_files_to_recovery_paths_and_reports_them() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("a.txt");
        fs::write(&source, "recoverable")?;
        let report = DeleteManager.execute(&context(temp.path().to_path_buf()), args(vec![PathBuf::from("a.txt")], false))?;
        assert_eq!(report.exit_code, 0);
        assert!(!source.exists());
        let recovery = PathBuf::from(report.data.as_ref().unwrap()["items"][0]["recovery_path"].as_str().unwrap());
        assert_eq!(fs::read_to_string(&recovery)?, "recoverable");
        assert!(recovery.file_name().unwrap().to_string_lossy().starts_with(".bro-trash-"));
        Ok(())
    }

    #[test]
    fn permanent_delete_requires_explicit_flag_and_removes_resource() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("a.txt");
        fs::write(&source, "permanent")?;
        let report = DeleteManager.execute(&context(temp.path().to_path_buf()), args(vec![PathBuf::from("a.txt")], true))?;
        assert_eq!(report.exit_code, 0);
        assert!(!source.exists());
        assert_eq!(report.data.as_ref().unwrap()["items"][0]["status"], "deleted");
        Ok(())
    }

    #[test]
    fn batch_preflight_prevents_any_deletion_when_a_later_path_is_missing() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("first.txt"), "keep")?;
        let result = DeleteManager.execute(&context(temp.path().to_path_buf()), args(vec![PathBuf::from("first.txt"), PathBuf::from("missing.txt")], false));
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(temp.path().join("first.txt"))?, "keep");
        Ok(())
    }

    #[test]
    fn batch_preflight_rejects_duplicate_and_overlapping_targets() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("tree/nested"))?;
        fs::write(temp.path().join("tree/nested/file.txt"), "keep")?;
        let ctx = context(temp.path().to_path_buf());
        assert!(preflight_delete_batch(&ctx, vec![PathBuf::from("tree"), PathBuf::from("tree/nested/file.txt")], None, true, false).is_err());
        assert!(preflight_delete_batch(&ctx, vec![PathBuf::from("tree"), PathBuf::from("tree")], None, true, false).is_err());
        assert!(temp.path().join("tree/nested/file.txt").exists());
        Ok(())
    }

    #[test]
    fn overlapping_batch_is_rejected_when_child_precedes_parent() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("tree/nested"))?;
        fs::write(temp.path().join("tree/nested/file.txt"), "keep")?;
        let ctx = context(temp.path().to_path_buf());
        assert!(preflight_delete_batch(
            &ctx,
            vec![PathBuf::from("tree/nested/file.txt"), PathBuf::from("tree")],
            None,
            true,
            false,
        ).is_err());
        assert!(temp.path().join("tree/nested/file.txt").exists());
        Ok(())
    }

    #[test]
    fn refuses_to_delete_working_directory_or_its_parent() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("child"))?;
        let ctx = context(temp.path().join("child"));
        assert!(preflight_delete_batch(&ctx, vec![PathBuf::from(".")], None, true, false).is_err());
        assert!(preflight_delete_batch(&ctx, vec![PathBuf::from("..")], None, true, false).is_err());
        Ok(())
    }

    #[test]
    fn recovery_paths_require_explicit_permanent_deletion() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("item.txt");
        fs::write(&original, "payload")?;
        let recovery = quarantine(&original)?;
        let ctx = context(temp.path().to_path_buf());
        assert!(preflight_delete_batch(&ctx, vec![recovery.clone()], None, true, false).is_err());
        assert!(recovery.exists());
        assert!(preflight_delete_batch(&ctx, vec![recovery.clone()], None, true, true).is_ok());
        Ok(())
    }

    #[test]
    fn typed_delete_rejects_wrong_resource_before_mutation() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("file.txt"), "keep")?;
        let ctx = context(temp.path().to_path_buf());
        assert!(preflight_delete_batch(&ctx, vec![PathBuf::from("file.txt")], Some(DeleteResourceType::Directory), true, false).is_err());
        assert!(temp.path().join("file.txt").exists());
        Ok(())
    }

    #[test]
    fn dry_run_does_not_move_resources() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("a.txt");
        fs::write(&source, "keep")?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.dry_run = true;
        let report = DeleteManager.execute(&ctx, args(vec![PathBuf::from("a.txt")], false))?;
        assert_eq!(report.exit_code, 0);
        assert!(source.exists());
        assert_eq!(report.data.as_ref().unwrap()["items"][0]["status"], "planned");
        Ok(())
    }

    #[test]
    fn parses_explicit_permanent_delete_flag() {
        use clap::Parser;
        let parsed = crate::cli::command::Cli::try_parse_from(["bro", "delete", "--permanent", "file", "old.txt"]);
        assert!(parsed.is_ok());
    }

    #[test]
    fn recursive_delete_quarantines_nonempty_directory_as_one_recoverable_unit() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let directory = temp.path().join("cache");
        fs::create_dir_all(directory.join("nested"))?;
        fs::write(directory.join("nested/data.bin"), "preserve")?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.recursive = true;
        let report = DeleteManager.execute(&ctx, args(vec![PathBuf::from("cache")], false))?;
        let recovery = PathBuf::from(report.data.as_ref().unwrap()["items"][0]["recovery_path"].as_str().unwrap());
        assert_eq!(fs::read_to_string(recovery.join("nested/data.bin"))?, "preserve");
        assert!(!directory.exists());
        Ok(())
    }
}
