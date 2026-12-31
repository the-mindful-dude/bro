use crate::app::context::AppContext;
use crate::utils::diagnostics::format_error;
use crate::output::{filesystem::{ResourceRef, ResourceType}, report::CommandReport};
use anyhow::{Context, bail};
use clap::Args;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

#[derive(Debug, Args)]
pub(crate) struct WriteArgs {
    #[arg(value_name = "PATH", required = true, num_args = 1..)]
    pub(crate) paths: Vec<PathBuf>,
    #[arg(long, short = 'c', value_name = "CONTENT")]
    pub(crate) content: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum WriteStatus { Written, Planned, Failed }

#[derive(Debug, Serialize)]
struct WriteItem {
    path: String,
    status: WriteStatus,
    bytes_written: usize,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct WriteData {
    total: usize,
    succeeded: usize,
    failed: usize,
    items: Vec<WriteItem>,
}

impl WriteArgs {
    pub(crate) fn known_output_types(&self) -> Option<Vec<ResourceType>> {
        Some(vec![ResourceType::File])
    }
}

impl WriteArgs {
    pub(crate) fn into_provider_request(self, context: &AppContext) -> anyhow::Result<platform::provider::OperationRequest> {
        let inputs = self.paths.into_iter().map(|input| {
            let path = context.resolve_path(input);
            Ok(platform::resource::ResourceDescriptor::new(
                path.to_string_lossy().into_owned(), "file", Some(path.to_string_lossy().into_owned())
            )?.with_provider("filesystem"))
        }).collect::<anyhow::Result<Vec<_>>>()?;
        anyhow::ensure!(!inputs.is_empty(), "provide at least one file path to write");
        Ok(platform::provider::OperationRequest::new(platform::provider::OperationKind::Write)
            .with_inputs(inputs)
            .with_parameter("content", self.content))
    }
}

pub(crate) struct WriteManager;

impl WriteManager {
    pub(crate) fn execute_pipeline(
        &self,
        context: &AppContext,
        paths: Vec<PathBuf>,
        content: String,
    ) -> anyhow::Result<CommandReport> {
        self.execute(context, WriteArgs { paths, content })
    }

    pub(crate) fn execute(&self, context: &AppContext, args: WriteArgs) -> anyhow::Result<CommandReport> {
        if args.paths.is_empty() { bail!("provide at least one file path to write"); }
        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(args.paths.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for input in args.paths {
            let path = context.resolve_path(input);
            let result = (|| -> anyhow::Result<WriteStatus> {
                match fs::symlink_metadata(&path) {
                    Ok(metadata) if metadata.file_type().is_symlink() => bail!("refusing to write through a symbolic link: {}", path.display()),
                    Ok(metadata) if !metadata.file_type().is_file() => bail!("write target is not a regular file: {}", path.display()),
                    Ok(_) if !context.force => bail!("file already exists; use --force to replace it: {}", path.display()),
                    Ok(_) => {},
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                    Err(error) => return Err(error.into()),
                }
                if context.dry_run { return Ok(WriteStatus::Planned); }

                let mut options = OpenOptions::new();
                options.write(true);
                if context.force { options.create(true).truncate(true); } else { options.create_new(true); }
                let mut file = options.open(&path).with_context(|| format!("could not open '{}' for writing", path.display()))?;
                file.write_all(args.content.as_bytes()).with_context(|| format!("could not write '{}'", path.display()))?;
                file.flush().with_context(|| format!("could not flush '{}'", path.display()))?;
                Ok(WriteStatus::Written)
            })();

            match result {
                Ok(status) => {
                    succeeded += 1;
                    let bytes = if matches!(status, WriteStatus::Planned) { 0 } else { args.content.len() };
                    match status {
                        WriteStatus::Written => report.success(format!("Wrote {bytes} bytes to {}", path.display())),
                        WriteStatus::Planned => report.info(format!("Would write {} bytes to {}", args.content.len(), path.display())),
                        WriteStatus::Failed => unreachable!(),
                    }
                    items.push(WriteItem { path: path.display().to_string(), status, bytes_written: bytes, error: None });
                }
                Err(error) => {
                    failed += 1;
                    let message = format_error(&error);
                    report.error(format!("Could not write {}: {message}", path.display()));
                    items.push(WriteItem { path: path.display().to_string(), status: WriteStatus::Failed, bytes_written: 0, error: Some(message) });
                }
            }
        }

        report.output = Some(crate::output::filesystem::output(items.iter()
            .filter(|item| matches!(item.status, WriteStatus::Written | WriteStatus::Planned))
            .map(|item| ResourceRef::new(PathBuf::from(&item.path), ResourceType::File))));
        report.data = Some(serde_json::to_value(WriteData { total: items.len(), succeeded, failed, items })?);
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    fn context(cwd: PathBuf) -> AppContext {
        AppContext { cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(), verbose: false, quiet: true, force: false, recursive: false, yes: false, json: false, dry_run: false, excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false) }
    }

    #[test]
    fn creates_new_file_without_overwriting_existing_content() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("new.txt");
        let report = WriteManager.execute(&context(temp.path().to_path_buf()), WriteArgs { paths: vec!["new.txt".into()], content: "Hello".into() })?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(path)?, "Hello");
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().items[0].kind.as_str(), "file");
        Ok(())
    }

    #[test]
    fn requires_force_to_replace_existing_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("existing.txt"), "keep")?;
        let report = WriteManager.execute(&context(temp.path().to_path_buf()), WriteArgs { paths: vec!["existing.txt".into()], content: "replace".into() })?;
        assert_eq!(report.exit_code, 1);
        assert_eq!(fs::read_to_string(temp.path().join("existing.txt"))?, "keep");
        Ok(())
    }

    #[test]
    fn force_replaces_regular_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("existing.txt"), "old")?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.force = true;
        let report = WriteManager.execute(&ctx, WriteArgs { paths: vec!["existing.txt".into()], content: "new".into() })?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(temp.path().join("existing.txt"))?, "new");
        Ok(())
    }
}
