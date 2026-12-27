use crate::app::context::AppContext;
use crate::output::{filesystem::{ResourceRef, ResourceType as OutputResourceType}, report::CommandReport};
use anyhow::Context;
#[cfg(test)]
use anyhow::bail;
#[cfg(test)]
use crate::utils::diagnostics::format_message;
use clap::{Args, Subcommand};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub(crate) struct ListArgs {
    #[command(subcommand)]
    action: Option<ListCommands>,
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,
    /// Restrict discovery to a provider-defined resource kind.
    #[arg(long, value_name = "KIND")]
    kind: Option<String>,
}

#[derive(Debug, Subcommand)]
enum ListCommands {
    /// List files in a directory.
    File { #[arg(value_name = "PATH")] path: Option<PathBuf> },
    /// List directories in a directory.
    Dir { #[arg(value_name = "PATH")] path: Option<PathBuf> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListingKind { Files, Directories, All }

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum ResourceType { File, Directory }

#[derive(Debug, Serialize)]
struct ListEntry { path: String, resource_type: ResourceType, size_bytes: u64 }

#[derive(Debug, Serialize)]
struct ListData {
    resource_type: String,
    path: String,
    recursive: bool,
    total: usize,
    entries: Vec<ListEntry>,
}

impl ListArgs {
    /// Build the presentation adapter from the language-normalized positional
    /// roles. This avoids reparsing the original CLI token stream.
    pub(crate) fn from_invocation(
        invocation: &platform::language::CommandInvocation,
    ) -> anyhow::Result<Self> {
        let values = invocation.arguments.iter().map(|argument| argument.value.as_str())
            .collect::<Vec<_>>();
        let (action, path) = match values.as_slice() {
            ["file", rest @ ..] => (
                Some(ListCommands::File { path: rest.first().map(|path| PathBuf::from(*path)) }),
                None,
            ),
            ["dir", rest @ ..] | ["directory", rest @ ..] => (
                Some(ListCommands::Dir { path: rest.first().map(PathBuf::from) }),
                None,
            ),
            [path, ..] => (None, Some(PathBuf::from(*path))),
            [] => (None, None),
        };
        let kind = invocation.options.iter().find(|option| option.name == "kind")
            .and_then(|option| option.value.as_deref()).map(str::to_owned);
        let (action, path) = match (kind.as_deref(), action, path) {
            (Some("file"), _, path) => (Some(ListCommands::File { path: path.clone() }), None),
            (Some("dir" | "directory"), _, path) => (Some(ListCommands::Dir { path: path.clone() }), None),
            (_, action, path) => (action, path),
        };
        Ok(Self { action, path, kind })
    }

    pub(crate) fn provider_request(&self, context: &AppContext) -> anyhow::Result<platform::provider::OperationRequest> {
        let path = match self.action.as_ref() {
            Some(ListCommands::File { path }) | Some(ListCommands::Dir { path }) => path.clone(),
            None => self.path.clone(),
        }.unwrap_or_else(|| PathBuf::from("."));
        let root = context.resolve_path(path);
        let mut request = platform::provider::OperationRequest::new(platform::provider::OperationKind::Discover)
            .with_parameter("root", root.to_string_lossy().into_owned())
            .with_parameter("recursive", context.recursive);
        if let Some(kind) = &self.kind { request = request.with_parameter("kind", kind); }
        Ok(request)
    }

    pub(crate) fn known_output_types(&self) -> Option<Vec<OutputResourceType>> {
        match self.action.as_ref() {
            Some(ListCommands::File { .. }) => Some(vec![OutputResourceType::File]),
            Some(ListCommands::Dir { .. }) => Some(vec![OutputResourceType::Directory]),
            None => Some(vec![OutputResourceType::File, OutputResourceType::Directory]),
        }
    }
}

pub(crate) struct ListManager;

impl ListManager {
    /// Rebuild the stable list command response from provider discovery output.
    /// Discovery itself is provider-owned; presentation and filesystem-specific
    /// size formatting remain in the CLI adapter.
    pub(crate) fn from_provider_report(
        context: &AppContext,
        args: ListArgs,
        mut report: CommandReport,
    ) -> anyhow::Result<CommandReport> {
        let (path, listing_kind) = match args.action {
            Some(ListCommands::File { path }) => (path, ListingKind::Files),
            Some(ListCommands::Dir { path }) => (path, ListingKind::Directories),
            None => (args.path, ListingKind::All),
        };
        let root = context.resolve_path(path.unwrap_or_else(|| PathBuf::from(".")));
        let root_label = root.file_name().map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty()).unwrap_or_else(|| root.display().to_string());
        if context.verbose {
            let (files, dirs) = direct_counts(context, &root, &root)?;
            let size = directory_size(context, &root, &root);
            context.ui.tree_entry(&format!("{root_label}/  [{files} files, {dirs} dirs, {}]", human_size(size)), false);
        } else {
            context.ui.tree_entry(&format!("{root_label}/"), false);
        }

        let discovered = report.output.as_ref()
            .context("filesystem discovery returned no typed resource output")?
            .items.clone();
        let mut entries = Vec::new();
        let mut display = discovered.iter().filter_map(|resource| {
            let location = resource.location.as_deref()?;
            let path = PathBuf::from(location);
            let is_directory = resource.kind.as_str() == "directory";
            let is_file = resource.kind.as_str() == "file";
            if !is_directory && !is_file { return None; }
            if is_directory && listing_kind == ListingKind::Files && !context.recursive { return None; }
            if is_file && listing_kind == ListingKind::Directories { return None; }
            let metadata = fs::symlink_metadata(&path).ok()?;
            let size = if is_file { metadata.len() } else { directory_size(context, &root, &path) };
            Some((path, is_directory, size))
        }).collect::<Vec<_>>();
        display.sort_by(|left, right| left.0.cmp(&right.0));

        for (index, (path, is_directory, size)) in display.iter().enumerate() {
            let depth = path.strip_prefix(&root).map(|relative| relative.components().count().saturating_sub(1)).unwrap_or(0);
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let connector = if index + 1 == display.len() { "└── " } else { "├── " };
            let label = if *is_directory { format!("{name}/") } else { name };
            let label = if context.verbose {
                format!("{label}  [{}]", human_size(*size))
            } else { label };
            context.ui.tree_entry(&format!("{}{connector}{label}", "  ".repeat(depth)), !is_directory);

            let include = match listing_kind {
                ListingKind::Files => !is_directory,
                ListingKind::Directories => *is_directory,
                ListingKind::All => true,
            };
            if include {
                entries.push(ListEntry {
                    path: path.display().to_string(),
                    resource_type: if *is_directory { ResourceType::Directory } else { ResourceType::File },
                    size_bytes: *size,
                });
            }
        }

        report.messages.clear();
        if entries.is_empty() {
            report.info(format!(
                "No {} found in {}",
                match listing_kind { ListingKind::Files => "files", ListingKind::Directories => "directories", ListingKind::All => "entries" },
                root.display()
            ));
        }
        report.output = Some(crate::output::filesystem::output(entries.iter().map(|entry| {
            ResourceRef::new(
                PathBuf::from(&entry.path),
                match entry.resource_type {
                    ResourceType::File => OutputResourceType::File,
                    ResourceType::Directory => OutputResourceType::Directory,
                },
            )
        })));
        report.data = Some(serde_json::to_value(ListData {
            resource_type: match listing_kind {
                ListingKind::Files => "file",
                ListingKind::Directories => "directory",
                ListingKind::All => "all",
            }.into(),
            path: root.display().to_string(),
            recursive: context.recursive,
            total: entries.len(),
            entries,
        })?);
        report.mark_streamed();
        Ok(report)
    }

    #[cfg(test)]
    pub(crate) fn execute(&self, context: &AppContext, args: ListArgs) -> anyhow::Result<CommandReport> {
        let (path, listing_kind) = match args.action {
            Some(ListCommands::File { path }) => (path, ListingKind::Files),
            Some(ListCommands::Dir { path }) => (path, ListingKind::Directories),
            None => (args.path, ListingKind::All),
        };
        let root = context.resolve_path(path.unwrap_or_else(|| PathBuf::from(".")));
        let metadata = fs::metadata(&root).with_context(|| format!("could not inspect '{}'", root.display()))?;
        if !metadata.is_dir() { bail!("list path is not a directory: {}", root.display()); }

        let spinner = context.ui.spinner(format!("Listing {}", root.display()));
        let mut report = CommandReport::empty();
        let mut entries = Vec::new();
        let root_label = root.file_name().map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty()).unwrap_or_else(|| root.display().to_string());
        if context.verbose {
            let (files, dirs) = direct_counts(context, &root, &root)?;
            let size = directory_size(context, &root, &root);
            context.ui.tree_entry(&format!("{root_label}/  [{files} files, {dirs} dirs, {}]", human_size(size)), false);
        } else {
            context.ui.tree_entry(&format!("{root_label}/"), false);
        }

        let mut errors = Vec::new();
        let mut batch = Vec::with_capacity(32);
        {
            let mut walker = ListWalker {
                context, root: &root, listing_kind, output: &mut entries,
                errors: &mut errors, batch: &mut batch, spinner: &spinner,
            };
            walker.walk(&root, 0)?;
        }
        flush_batch(context, &mut batch);
        spinner.finish_and_clear();

        for error in errors {
            let error = format_message(&error);
            context.ui.error(&error);
            report.error(error);
        }
        if entries.is_empty() && report.exit_code == 0 {
            let message = format!("No {} found in {}", match listing_kind { ListingKind::Files => "files", ListingKind::Directories => "directories", ListingKind::All => "entries" }, root.display());
            context.ui.info(&message);
            report.info(message);
        }
        report.output = Some(crate::output::filesystem::output(entries.iter().map(|entry| {
            ResourceRef::new(
                PathBuf::from(&entry.path),
                match entry.resource_type { ResourceType::File => OutputResourceType::File, ResourceType::Directory => OutputResourceType::Directory },
            )
        })));
        report.data = Some(serde_json::to_value(ListData {
            resource_type: match listing_kind { ListingKind::Files => "file", ListingKind::Directories => "directory", ListingKind::All => "all" }.into(),
            path: root.display().to_string(),
            recursive: context.recursive,
            total: entries.len(),
            entries,
        })?);
        report.mark_streamed();
        Ok(report)
    }
}

#[cfg(test)]
struct ListWalker<'a> {
    context: &'a AppContext,
    root: &'a Path,
    listing_kind: ListingKind,
    output: &'a mut Vec<ListEntry>,
    errors: &'a mut Vec<String>,
    batch: &'a mut Vec<(String, bool)>,
    spinner: &'a indicatif::ProgressBar,
}

#[cfg(test)]
impl ListWalker<'_> {
    fn walk(&mut self, directory: &Path, depth: usize) -> anyhow::Result<()> {
        let mut entries = match fs::read_dir(directory) {
            Ok(entries) => entries.filter_map(Result::ok).collect::<Vec<_>>(),
            Err(error) => {
                self.errors.push(format!("Could not read directory '{}': {error}", directory.display()));
                return Ok(());
            }
        };
        entries.sort_by_key(|entry| entry.file_name());
        for (index, entry) in entries.iter().enumerate() {
            let path = entry.path();
            if self.context.is_excluded(self.root, &path) { continue; }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.errors.push(format!("Could not inspect '{}': {error}", path.display()));
                    continue;
                }
            };
            let kind = metadata.file_type();
            if kind.is_symlink() { continue; }
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = kind.is_dir();
            let is_file = kind.is_file();
            if !is_dir && !is_file { continue; }

            if is_dir {
                let show = self.listing_kind != ListingKind::Files || self.context.recursive;
                if show {
                    let connector = if index + 1 == entries.len() { "└── " } else { "├── " };
                    let prefix = format!("{}{}", "  ".repeat(depth), connector);
                    let label = if self.context.verbose {
                        let (files, dirs) = direct_counts(self.context, self.root, &path)?;
                        let size = directory_size(self.context, self.root, &path);
                        format!("{name}/  [{files} files, {dirs} dirs, {}]", human_size(size))
                    } else { format!("{name}/") };
                    self.batch.push((format!("{prefix}{label}"), false));
                }
                if self.context.recursive { self.walk(&path, depth + 1)?; }
            } else if self.listing_kind != ListingKind::Directories {
                let size = metadata.len();
                let connector = if index + 1 == entries.len() { "└── " } else { "├── " };
                let prefix = format!("{}{}", "  ".repeat(depth), connector);
                let label = if self.context.verbose { format!("{name}  [{}]", human_size(size)) } else { name };
                self.batch.push((format!("{prefix}{label}"), true));
                self.output.push(ListEntry { path: path.display().to_string(), resource_type: ResourceType::File, size_bytes: size });
            }
            if self.listing_kind != ListingKind::Files && is_dir {
                self.output.push(ListEntry { path: path.display().to_string(), resource_type: ResourceType::Directory, size_bytes: directory_size(self.context, self.root, &path) });
            }
            if self.batch.len() >= 32 {
                flush_batch(self.context, self.batch);
                self.spinner.set_message(format!("Listed {} entries", self.output.len()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
fn flush_batch(context: &AppContext, batch: &mut Vec<(String, bool)>) {
    for (line, is_file) in batch.drain(..) { context.ui.tree_entry(&line, is_file); }
}

fn direct_counts(context: &AppContext, root: &Path, directory: &Path) -> anyhow::Result<(usize, usize)> {
    let mut files = 0;
    let mut dirs = 0;
    for entry in fs::read_dir(directory).with_context(|| format!("could not count '{}'", directory.display()))? {
        let entry = match entry { Ok(entry) => entry, Err(_) => continue };
        let path = entry.path();
        if context.is_excluded(root, &path) { continue; }
        let metadata = match fs::symlink_metadata(&path) { Ok(value) => value, Err(_) => continue };
        if metadata.file_type().is_symlink() { continue; }
        if metadata.is_file() { files += 1; } else if metadata.is_dir() { dirs += 1; }
    }
    Ok((files, dirs))
}

fn directory_size(context: &AppContext, root: &Path, directory: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(directory) else { return 0; };
    entries.filter_map(Result::ok).map(|entry| {
        let path = entry.path();
        if context.is_excluded(root, &path) { return 0; }
        let Ok(metadata) = fs::symlink_metadata(&path) else { return 0; };
        if metadata.file_type().is_symlink() { 0 }
        else if metadata.is_file() { metadata.len() }
        else if metadata.is_dir() { directory_size(context, root, &path) }
        else { 0 }
    }).sum()
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 { size /= 1024.0; unit += 1; }
    if unit == 0 { format!("{bytes} B") } else { format!("{size:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    fn context(cwd: PathBuf, recursive: bool, verbose: bool, excludes: Vec<String>, exclude_defaults: bool) -> AppContext {
        AppContext { cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(), verbose, quiet: true, force: false, recursive, yes: false, json: false, dry_run: false, excludes, exclude_defaults, ui: Ui::new(true, verbose) }
    }

    #[test]
    fn lists_only_direct_files_without_recursive() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("nested"))?;
        fs::write(temp.path().join("one.txt"), "a")?;
        fs::write(temp.path().join("nested/two.txt"), "b")?;
        let report = ListManager.execute(&context(temp.path().to_path_buf(), false, false, vec![], false), ListArgs { action: Some(ListCommands::File { path: None }), path: None })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        Ok(())
    }

    #[test]
    fn recursive_file_listing_honors_excludes() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("node_modules"))?;
        fs::create_dir(temp.path().join("src"))?;
        fs::write(temp.path().join("node_modules/skip.js"), "x")?;
        fs::write(temp.path().join("src/main.rs"), "x")?;
        let report = ListManager.execute(&context(temp.path().to_path_buf(), true, false, vec!["node_modules".into()], false), ListArgs { action: Some(ListCommands::File { path: None }), path: None })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        Ok(())
    }

    #[test]
    fn glob_exclusions_apply_to_recursive_listing() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("src/cache"))?;
        fs::write(temp.path().join("src/main.rs"), "main")?;
        fs::write(temp.path().join("src/cache/trace.log"), "trace")?;
        fs::write(temp.path().join("src/generated.generated.ts"), "generated")?;
        let report = ListManager.execute(
            &context(
                temp.path().to_path_buf(),
                true,
                false,
                vec!["**/cache/**".into(), "*.log".into(), "src/**/*.generated.ts".into()],
                false,
            ),
            ListArgs { action: Some(ListCommands::File { path: None }), path: None },
        )?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert!(report.data.as_ref().unwrap()["entries"][0]["path"].as_str().unwrap().ends_with("src/main.rs"));
        Ok(())
    }

    #[test]
    fn directory_verbose_counts_are_direct_only() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("outer/inner"))?;
        fs::write(temp.path().join("outer/a.txt"), "123")?;
        fs::write(temp.path().join("outer/inner/b.txt"), "12345")?;
        let report = ListManager.execute(&context(temp.path().to_path_buf(), true, true, vec![], false), ListArgs { action: Some(ListCommands::Dir { path: None }), path: None })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 2);
        Ok(())
    }

    #[test]
    fn shorthand_lists_files_and_directories() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("src"))?;
        fs::write(temp.path().join("README.md"), "hello")?;
        let report = ListManager.execute(&context(temp.path().to_path_buf(), false, false, vec![], false), ListArgs {
            action: None,
            path: Some(PathBuf::from(".")),
        })?;
        assert_eq!(report.data.as_ref().unwrap()["resource_type"], "all");
        assert_eq!(report.data.as_ref().unwrap()["total"], 2);
        assert_eq!(report.output.as_ref().unwrap().items.len(), 2);
        Ok(())
    }
}
