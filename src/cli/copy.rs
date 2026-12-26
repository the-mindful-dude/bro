use crate::app::context::AppContext;
use crate::filesystem::copy::{copy_dir_with_progress, copy_file_with_progress};
use crate::output::{filesystem::{ResourceRef, ResourceType}, report::CommandReport};
use crate::utils::diagnostics::format_error;

use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use indicatif::ProgressBar;
use serde::Serialize;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const PROGRESS_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Args)]
pub(crate) struct CopyArgs {
    #[command(subcommand)]
    action: Option<CopyCommands>,

    #[arg(value_name = "PATH", num_args = 1..)]
    paths: Vec<PathBuf>,

    #[arg(short, long, value_name = "DESTINATION")]
    to: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum CopyCommands {
    /// Copy one or more files. Every source must be a file.
    File {
        #[arg(required = true, num_args = 1..)]
        sources: Vec<PathBuf>,

        #[arg(short, long, value_name = "DESTINATION")]
        to: PathBuf,
    },

    /// Copy a directory and its contents. The source must be a directory.
    Dir {
        source: PathBuf,

        #[arg(short, long, value_name = "DESTINATION")]
        to: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyResourceType {
    File,
    Directory,
}

impl CopyResourceType {
    fn label(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }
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
    resource_type: Option<&'static str>,
    destination: Option<String>,
    bytes_copied: Option<u64>,
    status: CopyStatus,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct CopyData {
    resource_type: String,
    total: usize,
    succeeded: usize,
    failed: usize,
    items: Vec<CopyItem>,
}

pub(crate) struct CopyManager;

impl CopyArgs {
    pub(crate) fn into_provider_request(self, context: &AppContext) -> anyhow::Result<bro::provider::OperationRequest> {
        let (sources, destination, kind) = match self.action {
            Some(CopyCommands::File { sources, to }) => (sources, to, Some("file")),
            Some(CopyCommands::Dir { source, to }) => (vec![source], to, Some("directory")),
            None => match self.to {
                Some(destination) if !self.paths.is_empty() => (self.paths, destination, None),
                Some(_) => anyhow::bail!("provide at least one source path before --to"),
                None if self.paths.len() == 2 => {
                    let mut paths = self.paths.into_iter();
                    (vec![paths.next().expect("length checked")], paths.next().expect("length checked"), None)
                }
                None => anyhow::bail!("use 'bro copy <SOURCE> <DESTINATION>' for one source, or provide --to/-t when copying multiple sources"),
            },
        };
        let inputs = sources.into_iter().map(|source| {
            let path = context.resolve_path(source);
            let metadata = fs::symlink_metadata(&path)
                .with_context(|| format!("could not inspect source '{}'", path.display()))?;
            let kind = if metadata.file_type().is_dir() { "directory" } else { "file" };
            Ok(bro::resource::ResourceDescriptor::new(
                path.to_string_lossy().into_owned(), kind, Some(path.to_string_lossy().into_owned())
            )?.with_provider("filesystem"))
        }).collect::<anyhow::Result<Vec<_>>>()?;
        let mut request = bro::provider::OperationRequest::new(bro::provider::OperationKind::Copy)
            .with_inputs(inputs)
            .with_parameter("destination", context.resolve_path(destination).to_string_lossy().into_owned());
        if let Some(kind) = kind { request = request.with_parameter("kind", kind); }
        Ok(request)
    }
}

impl CopyManager {
    pub(crate) fn execute(
        &self,
        context: &AppContext,
        args: CopyArgs,
    ) -> anyhow::Result<CommandReport> {
        match args.action {
            Some(CopyCommands::File { sources, to }) => {
                self.copy_many(context, sources, to, Some(CopyResourceType::File))
            }
            Some(CopyCommands::Dir { source, to }) => self.copy_many(
                context,
                vec![source],
                to,
                Some(CopyResourceType::Directory),
            ),
            None => match args.to {
                Some(destination) => {
                    if args.paths.is_empty() {
                        bail!("provide at least one source path before --to");
                    }
                    self.copy_many(context, args.paths, destination, None)
                }
                None if args.paths.len() == 2 => {
                    let mut paths = args.paths.into_iter();
                    let source = paths.next().expect("length checked");
                    let destination = paths.next().expect("length checked");
                    self.copy_many(context, vec![source], destination, None)
                }
                None => bail!(
                    "use 'bro copy <SOURCE> <DESTINATION>' for one source, or provide --to/-t when copying multiple sources"
                ),
            },
        }
    }

    pub(crate) fn execute_provider(
        &self,
        context: &AppContext,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        expected: Option<ResourceType>,
    ) -> anyhow::Result<CommandReport> {
        let expected = expected.map(|kind| match kind {
            ResourceType::File => CopyResourceType::File,
            ResourceType::Directory => CopyResourceType::Directory,
        });
        self.copy_many(context, sources, destination, expected)
    }

    pub(crate) fn execute_pipeline(
        &self,
        context: &AppContext,
        sources: Vec<PathBuf>,
        destination: PathBuf,
    ) -> anyhow::Result<CommandReport> {
        self.copy_many(context, sources, destination, None)
    }

    fn copy_many(
        &self,
        context: &AppContext,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        expected_type: Option<CopyResourceType>,
    ) -> anyhow::Result<CommandReport> {
        if sources.is_empty() {
            bail!("provide at least one source path");
        }

        let destination = context.resolve_path(destination);
        let multiple_sources = sources.len() > 1;

        if multiple_sources {
            reject_symlink_destination(&destination)?;
            match fs::symlink_metadata(&destination) {
                Ok(metadata) if !metadata.file_type().is_dir() => {
                    bail!(
                        "the destination for multiple sources must be a directory: {}",
                        destination.display()
                    );
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }

        // Validate the complete batch before creating or replacing any destination.
        preflight_copy_batch(context, &sources, &destination, multiple_sources, expected_type)
            .map_err(|error| anyhow::anyhow!(format_error(&error)))?;

        let mut report = CommandReport::empty();
        let mut items = Vec::with_capacity(sources.len());
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut observed_types: Vec<&'static str> = Vec::new();

        for input_source in sources {
            let source = context.resolve_path(input_source);
            let detected_type = detect_resource_type(&source).ok();

            if let Some(resource_type) = detected_type {
                observed_types.push(resource_type.label());
            } else if let Some(resource_type) = expected_type {
                observed_types.push(resource_type.label());
            }

            match self.copy_one(
                context,
                &source,
                &destination,
                multiple_sources,
                expected_type,
            ) {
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
                    let message = format_error(&error);
                    report.error(format!("Could not copy {}: {message}", source.display()));
                    items.push(CopyItem {
                        source: source.display().to_string(),
                        resource_type: detected_type.map(CopyResourceType::label),
                        destination: None,
                        bytes_copied: None,
                        status: CopyStatus::Failed,
                        error: Some(message),
                    });
                }
            }
        }

        let resource_type = if let Some(expected_type) = expected_type {
            expected_type.label().to_string()
        } else {
            let mut unique = observed_types.clone();
            unique.sort_unstable();
            unique.dedup();
            match unique.as_slice() {
                [single] => (*single).to_string(),
                [] => "unknown".to_string(),
                _ => "mixed".to_string(),
            }
        };

        report.output = Some(crate::output::filesystem::output(items.iter().filter_map(|item| {
            if !matches!(item.status, CopyStatus::Copied | CopyStatus::Planned) { return None; }
            let path = item.destination.as_ref()?;
            let resource_type = match item.resource_type? {
                "file" => ResourceType::File,
                "directory" => ResourceType::Directory,
                _ => return None,
            };
            Some(ResourceRef::new(PathBuf::from(path), resource_type))
        })));
        report.data = Some(serde_json::to_value(CopyData {
            resource_type,
            total: items.len(),
            succeeded,
            failed,
            items,
        })?);

        Ok(report)
    }

    fn copy_one(
        &self,
        context: &AppContext,
        source: &Path,
        destination: &Path,
        multiple_sources: bool,
        expected_type: Option<CopyResourceType>,
    ) -> anyhow::Result<CopyItem> {
        let resource_type = detect_resource_type(source)
            .with_context(|| format!("could not inspect source '{}'", source.display()))?;

        if let Some(expected) = expected_type {
            if expected != resource_type {
                bail!(
                    "expected a {} source, but '{}' is a {}",
                    expected.label(),
                    source.display(),
                    resource_type.label()
                );
            }
        }

        match resource_type {
            CopyResourceType::File => {
                self.copy_one_file(context, source, destination, multiple_sources)
            }
            CopyResourceType::Directory => {
                self.copy_one_directory(context, source, destination, multiple_sources)
            }
        }
    }

    fn copy_one_file(
        &self,
        context: &AppContext,
        source: &Path,
        destination: &Path,
        multiple_sources: bool,
    ) -> anyhow::Result<CopyItem> {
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
                bail!("destination is not a regular file: {}", target.display());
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
                resource_type: Some("file"),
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
            resource_type: Some("file"),
            destination: Some(target.display().to_string()),
            bytes_copied: Some(bytes_copied),
            status: CopyStatus::Copied,
            error: None,
        })
    }

    fn copy_one_directory(
        &self,
        context: &AppContext,
        source: &Path,
        destination: &Path,
        multiple_sources: bool,
    ) -> anyhow::Result<CopyItem> {
        let directory_name = source
            .file_name()
            .context("source path does not have a directory name")?;

        reject_symlink_destination(destination)?;

        let target = if multiple_sources || is_directory_destination(destination) {
            destination.join(directory_name)
        } else {
            destination.to_path_buf()
        };

        reject_copy_into_source(source, &target)?;

        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                bail!(
                    "destination exists and is not a directory: {}",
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
                resource_type: Some("directory"),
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
            resource_type: Some("directory"),
            destination: Some(target.display().to_string()),
            bytes_copied: Some(bytes_copied),
            status: CopyStatus::Copied,
            error: None,
        })
    }
}


fn preflight_copy_batch(
    context: &AppContext,
    sources: &[PathBuf],
    destination: &Path,
    multiple_sources: bool,
    expected_type: Option<CopyResourceType>,
) -> anyhow::Result<()> {
    let mut destinations: std::collections::HashMap<PathBuf, PathBuf> = std::collections::HashMap::new();
    for input in sources {
        let source = context.resolve_path(input);
        let kind = detect_resource_type(&source)
            .with_context(|| format!("could not inspect source '{}'", source.display()))?;
        if let Some(expected) = expected_type {
            if kind != expected {
                bail!("expected a {} source, but '{}' is a {}", expected.label(), source.display(), kind.label());
            }
        }
        let name = source.file_name().context("source path does not have a name")?;
        let target = if multiple_sources || is_directory_destination(destination) {
            destination.join(name)
        } else {
            destination.to_path_buf()
        };
        reject_symlink_destination(&target)?;
        let canonical_source = fs::canonicalize(&source)?;
        let canonical_target = canonicalize_candidate(&target)?;
        if canonical_source == canonical_target {
            bail!("source and destination resolve to the same path: {}", source.display());
        }
        if kind == CopyResourceType::Directory
            && (canonical_target == canonical_source || canonical_target.starts_with(&canonical_source))
        {
            bail!("cannot copy a directory into itself or one of its descendants: {}", target.display());
        }
        if let Some(previous) = destinations.insert(canonical_target.clone(), source.clone()) {
            bail!(
                "batch sources '{}' and '{}' resolve to the same destination '{}'",
                previous.display(), source.display(), target.display()
            );
        }
        match fs::symlink_metadata(&target) {
            Ok(metadata) if kind == CopyResourceType::File
                && (metadata.file_type().is_symlink() || !metadata.is_file()) =>
                bail!("destination is not a regular file: {}", target.display()),
            Ok(metadata) if kind == CopyResourceType::Directory
                && (metadata.file_type().is_symlink() || !metadata.is_dir()) =>
                bail!("destination exists and is not a directory: {}", target.display()),
            Ok(_) if kind == CopyResourceType::File && !context.force =>
                bail!("destination already exists; use --force to replace it: {}", target.display()),
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn detect_resource_type(path: &Path) -> anyhow::Result<CopyResourceType> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("could not inspect source '{}'", path.display()))?;

    if metadata.is_file() {
        Ok(CopyResourceType::File)
    } else if metadata.is_dir() {
        Ok(CopyResourceType::Directory)
    } else {
        bail!("source is neither a regular file nor a directory: {}", path.display())
    }
}

fn is_directory_destination(path: &Path) -> bool {
    if path.is_dir() {
        return true;
    }

    let value = path.as_os_str().to_string_lossy();
    value.ends_with('/') || value.ends_with('\\')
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
    fn copies_one_file_to_a_positional_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("main.ts"), "contents")?;
        let context = test_context(temp.path().to_path_buf());

        let report = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![PathBuf::from("main.ts"), PathBuf::from("backup.ts")],
                to: None,
            },
        )?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(temp.path().join("backup.ts"))?, "contents");
        Ok(())
    }

    #[test]
    fn copies_a_directory_to_a_positional_directory_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("src");
        fs::create_dir_all(source.join("nested"))?;
        fs::write(source.join("nested").join("module.ts"), "module")?;
        let context = test_context(temp.path().to_path_buf());

        let report = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![PathBuf::from("src/"), PathBuf::from("resource/")],
                to: None,
            },
        )?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(
            fs::read_to_string(temp.path().join("resource").join("src").join("nested").join("module.ts"))?,
            "module"
        );
        Ok(())
    }

    #[test]
    fn copies_multiple_files_and_directories_with_to() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("main.ts"), "main")?;
        fs::create_dir_all(temp.path().join("src").join("nested"))?;
        fs::write(
            temp.path().join("src").join("nested").join("module.ts"),
            "module",
        )?;
        let context = test_context(temp.path().to_path_buf());

        let report = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![
                    PathBuf::from("main.ts"),
                    PathBuf::from("src/"),
                ],
                to: Some(PathBuf::from("project/")),
            },
        )?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(temp.path().join("project").join("main.ts"))?, "main");
        assert_eq!(
            fs::read_to_string(
                temp.path().join("project").join("src").join("nested").join("module.ts")
            )?,
            "module"
        );
        assert_eq!(report.data.as_ref().expect("copy data")[ "resource_type" ], "mixed");
        assert_eq!(report.output.as_ref().unwrap().items.len(), 2);
        Ok(())
    }

    #[test]
    fn typed_file_copy_rejects_a_directory_source() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("src"))?;
        let context = test_context(temp.path().to_path_buf());

        let error = CopyManager.execute(
            &context,
            CopyArgs {
                action: Some(CopyCommands::File {
                    sources: vec![PathBuf::from("src")],
                    to: PathBuf::from("backup"),
                }),
                paths: Vec::new(),
                to: None,
            },
        ).expect_err("typed file copy must reject a directory source");
        assert!(error.to_string().contains("expected a file source"));
        Ok(())
    }

    #[test]
    fn dry_run_does_not_create_copy_destinations() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("source.txt"), "content")?;
        let mut context = test_context(temp.path().to_path_buf());
        context.dry_run = true;

        let report = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![PathBuf::from("source.txt"), PathBuf::from("destination.txt")],
                to: None,
            },
        )?;

        assert_eq!(report.exit_code, 0);
        assert!(!temp.path().join("destination.txt").exists());
        Ok(())
    }

    #[test]
    fn refuses_to_copy_a_directory_into_its_child() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        let context = test_context(temp.path().to_path_buf());

        let error = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![PathBuf::from("source/"), PathBuf::from("source/child/")],
                to: None,
            },
        ).expect_err("copying a directory into itself must be rejected");
        assert!(error.to_string().contains("descendants"));
        assert!(!source.join("child").exists());
        Ok(())
    }

    #[test]
    fn refuses_to_copy_a_file_onto_itself() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("same.txt"), "keep this content")?;
        let mut context = test_context(temp.path().to_path_buf());
        context.force = true;

        let error = CopyManager.execute(
            &context,
            CopyArgs {
                action: None,
                paths: vec![PathBuf::from("same.txt"), PathBuf::from("same.txt")],
                to: None,
            },
        ).expect_err("self-copy must be rejected");
        assert!(error.to_string().contains("same path"));
        assert_eq!(fs::read_to_string(temp.path().join("same.txt"))?, "keep this content");
        Ok(())
    }

    #[test]
    fn copy_conflicts_include_safe_recovery_guidance_and_preserve_existing_data() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::write(temp.path().join("source.txt"), "new")?;
        fs::write(temp.path().join("destination.txt"), "keep")?;
        let error = CopyManager.execute(
            &test_context(temp.path().to_path_buf()),
            CopyArgs {
                action: None,
                paths: vec!["source.txt".into(), "destination.txt".into()],
                to: None,
            },
        ).expect_err("existing destination must reject a batch without force");
        assert!(error.to_string().contains("help:"));
        assert!(error.to_string().contains("--force"));
        assert_eq!(fs::read_to_string(temp.path().join("destination.txt"))?, "keep");
        Ok(())
    }

    #[test]
    fn missing_copy_sources_explain_how_to_inspect_the_parent() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let error = CopyManager.execute(
            &test_context(temp.path().to_path_buf()),
            CopyArgs {
                action: None,
                paths: vec!["missing.txt".into(), "destination.txt".into()],
                to: None,
            },
        ).expect_err("missing sources must fail preflight");
        assert!(error.to_string().contains("bro list <PARENT>"));
        Ok(())
    }


    #[test]
    fn batch_conflict_is_detected_before_any_copy_starts() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("sources"))?;
        fs::create_dir_all(temp.path().join("dest"))?;
        fs::write(temp.path().join("sources/a.txt"), "first")?;
        fs::write(temp.path().join("sources/b.txt"), "second")?;
        fs::write(temp.path().join("dest/b.txt"), "preserve")?;
        let result = CopyManager.execute(
            &test_context(temp.path().to_path_buf()),
            CopyArgs {
                action: None,
                paths: vec!["sources/a.txt".into(), "sources/b.txt".into()],
                to: Some("dest/".into()),
            },
        );
        assert!(result.is_err());
        assert!(!temp.path().join("dest/a.txt").exists(), "first item must not be copied before later conflict is found");
        assert_eq!(fs::read_to_string(temp.path().join("dest/b.txt"))?, "preserve");
        Ok(())
    }

    #[test]
    fn duplicate_batch_destinations_are_rejected_before_copying() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("one"))?;
        fs::create_dir_all(temp.path().join("two"))?;
        fs::create_dir_all(temp.path().join("dest"))?;
        fs::write(temp.path().join("one/shared.txt"), "one")?;
        fs::write(temp.path().join("two/shared.txt"), "two")?;
        let result = CopyManager.execute(
            &test_context(temp.path().to_path_buf()),
            CopyArgs {
                action: None,
                paths: vec!["one/shared.txt".into(), "two/shared.txt".into()],
                to: Some("dest/".into()),
            },
        );
        assert!(result.is_err());
        assert!(!temp.path().join("dest/shared.txt").exists());
        Ok(())
    }

}
