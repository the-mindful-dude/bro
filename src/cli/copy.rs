use crate::app::context::AppContext;
use crate::filesystem::copy::{copy_dir_with_progress, copy_file_with_progress};
use crate::output::report::CommandReport;

use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use indicatif::ProgressBar;
use serde::Serialize;
use std::fs;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const PROGRESS_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Args)]
pub(crate) struct CopyArgs {
    #[command(subcommand)]
    action: CopyCommands,
}

#[derive(Debug, Subcommand)]
enum CopyCommands {
    /// Copy one or more files to a destination.
    File {
        #[arg(required = true, num_args = 1..)]
        sources: Vec<PathBuf>,

        #[arg(short, long, value_name = "DESTINATION")]
        to: PathBuf,
    },

    /// Copy a directory and its contents to a destination.
    Dir {
        source: PathBuf,

        #[arg(short, long, value_name = "DESTINATION")]
        to: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CopyStatus {
    Copied,
    Planned,
    Failed,
}

#[derive(Debug, Serialize)]
struct CopyItem {
    source: String,
    destination: Option<String>,
    bytes_copied: Option<u64>,
    status: CopyStatus,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct CopyData {
    resource_type: &'static str,
    total: usize,
    succeeded: usize,
    failed: usize,
    items: Vec<CopyItem>,
}

pub(crate) struct CopyManager;

impl CopyManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: CopyArgs,
    ) -> anyhow::Result<CommandReport> {
        match args.action {
            CopyCommands::File { sources, to } => {
                self.copy_files(context, sources, to)
            }
            CopyCommands::Dir { source, to } => {
                self.copy_directory(context, source, to)
            }
        }
    }

    fn copy_files(
        &self,
        context: &AppContext,
        sources: Vec<PathBuf>,
        destination: PathBuf,
    ) -> anyhow::Result<CommandReport> {
        let destination = context.resolve_path(destination);
        let multiple_sources = sources.len() > 1;

        if multiple_sources
            && destination.try_exists()?
            && !destination.is_dir()
        {
            bail!(
                "the destination for multiple files must be a directory: {}",
                destination.display()
            );
        }

        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(sources.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for input_source in sources {
            let source = context.resolve_path(input_source);
            match self.copy_one_file(context, &source, &destination, multiple_sources) {
                Ok(item) => {
                    match &item.status {
                        CopyStatus::Copied => {
                            succeeded += 1;
                            report.success(format!(
                                "Copied {} to {}",
                                source.display(),
                                item.destination.as_deref().unwrap_or_default()
                            ));
                        }
                        CopyStatus::Planned => {
                            succeeded += 1;
                            report.info(format!(
                                "Would copy {} to {}",
                                source.display(),
                                item.destination.as_deref().unwrap_or_default()
                            ));
                        }
                        CopyStatus::Failed => {
                            failed += 1;
                        }
                    }
                    items.push(item);
                }
                Err(error) => {
                    failed += 1;
                    let message = format!("{error:#}");
                    report.error(format!("Could not copy {}: {message}", source.display()));
                    items.push(CopyItem {
                        source: source.display().to_string(),
                        destination: None,
                        bytes_copied: None,
                        status: CopyStatus::Failed,
                        error: Some(message),
                    });
                }
            }
        }

        report.data = Some(serde_json::to_value(CopyData {
            resource_type: "file",
            total: items.len(),
            succeeded,
            failed,
            items,
        })?);

        Ok(report)
    }

    fn copy_one_file(
        &self,
        context: &AppContext,
        source: &Path,
        destination: &Path,
        multiple_sources: bool,
    ) -> anyhow::Result<CopyItem> {
        let metadata = fs::metadata(source)
            .with_context(|| format!("could not inspect source '{}'", source.display()))?;

        if !metadata.is_file() {
            bail!("source is not a file: {}", source.display());
        }

        reject_symlink_destination(destination)?;

        let file_name = source
            .file_name()
            .context("source path does not have a file name")?;

        let target = if multiple_sources || is_directory_destination(destination) {
            destination.join(file_name)
        } else {
            destination.to_path_buf()
        };

        let canonical_source = fs::canonicalize(source)?;
        let canonical_target = canonicalize_candidate(&target)?;
        if canonical_source == canonical_target {
            bail!("source and destination resolve to the same file");
        }

        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                bail!(
                    "destination is not a regular file: {}",
                    target.display()
                );
            }
            Ok(_) if !context.force => {
                bail!(
                    "destination already exists; use --force to replace it: {}",
                    target.display()
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        if context.dry_run {
            return Ok(CopyItem {
                source: source.display().to_string(),
                destination: Some(target.display().to_string()),
                bytes_copied: None,
                status: CopyStatus::Planned,
                error: None,
            });
        }

        let progress_message = format!("Copying {}", source.display());
        let mut progress: Option<ProgressBar> = None;

        let result = copy_file_with_progress(
            source,
            &target,
            context.force,
            |copied_bytes, total_bytes| {
                if total_bytes >= PROGRESS_THRESHOLD_BYTES && context.ui.is_visible() {
                    let bar = progress.get_or_insert_with(|| {
                        context.ui.progress_bar(total_bytes, progress_message.clone())
                    });
                    bar.set_position(copied_bytes.min(total_bytes));
                }
            },
        );

        if let Some(progress) = progress {
            progress.finish_and_clear();
        }

        let bytes_copied = result.with_context(|| {
            format!(
                "could not copy '{}' to '{}'",
                source.display(),
                target.display()
            )
        })?;

        Ok(CopyItem {
            source: source.display().to_string(),
            destination: Some(target.display().to_string()),
            bytes_copied: Some(bytes_copied),
            status: CopyStatus::Copied,
            error: None,
        })
    }

    fn copy_directory(
        &self,
        context: &AppContext,
        source: PathBuf,
        destination: PathBuf,
    ) -> anyhow::Result<CommandReport> {
        let source = context.resolve_path(source);
        let destination = context.resolve_path(destination);

        let result = self.copy_one_directory(context, &source, &destination);
        let (item, succeeded, failed, mut report) = match result {
            Ok(item) => {
                let mut report = CommandReport::empty();
                match item.status {
                    CopyStatus::Copied => report.success(format!(
                        "Copied directory {} to {}",
                        source.display(),
                        item.destination.as_deref().unwrap_or_default()
                    )),
                    CopyStatus::Planned => report.info(format!(
                        "Would copy directory {} to {}",
                        source.display(),
                        item.destination.as_deref().unwrap_or_default()
                    )),
                    CopyStatus::Failed => {}
                }
                (item, 1, 0, report)
            }
            Err(error) => {
                let message = format!("{error:#}");
                let mut report = CommandReport::empty();
                report.error(format!("Could not copy directory {}: {message}", source.display()));
                (
                    CopyItem {
                        source: source.display().to_string(),
                        destination: None,
                        bytes_copied: None,
                        status: CopyStatus::Failed,
                        error: Some(message),
                    },
                    0,
                    1,
                    report,
                )
            }
        };

        report.data = Some(serde_json::to_value(CopyData {
            resource_type: "directory",
            total: 1,
            succeeded,
            failed,
            items: vec![item],
        })?);

        Ok(report)
    }

    fn copy_one_directory(
        &self,
        context: &AppContext,
        source: &Path,
        destination: &Path,
    ) -> anyhow::Result<CopyItem> {
        let metadata = fs::metadata(source)
            .with_context(|| format!("could not inspect source '{}'", source.display()))?;

        if !metadata.is_dir() {
            bail!("source is not a directory: {}", source.display());
        }

        let directory_name = source
            .file_name()
            .context("source path does not have a directory name")?;

        reject_symlink_destination(destination)?;

        let target = if is_directory_destination(destination) {
            destination.join(directory_name)
        } else {
            destination.to_path_buf()
        };

        reject_copy_into_source(source, &target)?;

        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                bail!("destination exists and is not a regular directory: {}", target.display());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        if context.dry_run {
            return Ok(CopyItem {
                source: source.display().to_string(),
                destination: Some(target.display().to_string()),
                bytes_copied: None,
                status: CopyStatus::Planned,
                error: None,
            });
        }

        let progress_message = format!("Copying {}", source.display());
        let mut progress: Option<ProgressBar> = None;

        let result = copy_dir_with_progress(
            source,
            &target,
            context.force,
            |copied_bytes, total_bytes| {
                if total_bytes >= PROGRESS_THRESHOLD_BYTES && context.ui.is_visible() {
                    let bar = progress.get_or_insert_with(|| {
                        context.ui.progress_bar(total_bytes, progress_message.clone())
                    });
                    bar.set_position(copied_bytes.min(total_bytes));
                }
            },
        );

        if let Some(progress) = progress {
            progress.finish_and_clear();
        }

        let bytes_copied = result.with_context(|| {
            format!(
                "could not copy directory '{}' to '{}'",
                source.display(),
                target.display()
            )
        })?;

        Ok(CopyItem {
            source: source.display().to_string(),
            destination: Some(target.display().to_string()),
            bytes_copied: Some(bytes_copied),
            status: CopyStatus::Copied,
            error: None,
        })
    }
}

fn is_directory_destination(path: &Path) -> bool {
    if path.is_dir() {
        return true;
    }

    let value = path.as_os_str().to_string_lossy();
    value.ends_with('/') || value.ends_with('\\')
}

fn reject_copy_into_source(source: &Path, destination: &Path) -> anyhow::Result<()> {
    let canonical_source = fs::canonicalize(source)?;
    let canonical_destination = canonicalize_candidate(destination)?;

    if canonical_destination == canonical_source
        || canonical_destination.starts_with(&canonical_source)
    {
        bail!(
            "cannot copy a directory into itself or one of its descendants: {}",
            destination.display()
        );
    }

    Ok(())
}

fn canonicalize_candidate(path: &Path) -> anyhow::Result<PathBuf> {
    let mut candidate = path.to_path_buf();
    let mut missing_components: Vec<OsString> = Vec::new();

    loop {
        match fs::canonicalize(&candidate) {
            Ok(mut resolved) => {
                for component in missing_components.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = candidate
                    .file_name()
                    .context("destination path has no existing ancestor")?;
                missing_components.push(name.to_os_string());

                if !candidate.pop() {
                    bail!("could not resolve destination path: {}", path.display());
                }
            }
            Err(error) => return Err(error.into()),
        }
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
    fn copies_multiple_files_to_the_requested_directory() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let first = temp.path().join("first.txt");
        let second = temp.path().join("second.txt");
        let destination = temp.path().join("backup");

        fs::write(&first, "first")?;
        fs::write(&second, "second")?;

        let context = test_context(temp.path().to_path_buf());
        let args = CopyArgs {
            action: CopyCommands::File {
                sources: vec![PathBuf::from("first.txt"), PathBuf::from("second.txt")],
                to: PathBuf::from("backup"),
            },
        };

        let report = CopyManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(destination.join("first.txt"))?, "first");
        assert_eq!(fs::read_to_string(destination.join("second.txt"))?, "second");
        Ok(())
    }

    #[test]
    fn dry_run_does_not_create_copy_destinations() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("source.txt"), "content")?;

        let mut context = test_context(temp.path().to_path_buf());
        context.dry_run = true;

        let args = CopyArgs {
            action: CopyCommands::File {
                sources: vec![PathBuf::from("source.txt")],
                to: PathBuf::from("destination.txt"),
            },
        };

        let report = CopyManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 0);
        assert!(!temp.path().join("destination.txt").exists());
        Ok(())
    }

    #[test]
    fn rejects_copying_a_directory_into_itself() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;

        let context = test_context(temp.path().to_path_buf());
        let args = CopyArgs {
            action: CopyCommands::Dir {
                source: PathBuf::from("source"),
                to: PathBuf::from("source/child"),
            },
        };

        let report = CopyManager.execute(&context, args)?;

        assert_eq!(report.exit_code, 1);
        assert!(!source.join("child").exists());
        Ok(())
    }
}


#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    #[test]
    fn refuses_to_copy_a_file_onto_itself() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("same.txt");
        fs::write(&source, "keep this content")?;

        let context = AppContext {
            cwd: temp.path().to_path_buf(),
            config_path: None,
            verbose: false,
            quiet: true,
            force: true,
            recursive: false,
            yes: false,
            json: false,
            dry_run: false,
            ui: Ui::new(true, false),
        };

        let report = CopyManager.execute(
            &context,
            CopyArgs {
                action: CopyCommands::File {
                    sources: vec![PathBuf::from("same.txt")],
                    to: PathBuf::from("same.txt"),
                },
            },
        )?;

        assert_eq!(report.exit_code, 1);
        assert_eq!(fs::read_to_string(source)?, "keep this content");
        Ok(())
    }
}

fn reject_symlink_destination(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("destination is a symbolic link: {}", path.display());
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}
