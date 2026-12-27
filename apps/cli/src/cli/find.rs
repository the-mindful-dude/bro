use crate::app::context::AppContext;
use crate::utils::diagnostics::format_message;
use crate::output::{filesystem::{ResourceRef, ResourceType}, report::CommandReport};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::Value;
use platform::provider::{OperationKind, OperationRequest, PlannedOperation};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub(crate) struct FindArgs {
    #[command(subcommand)]
    action: Option<FindCommands>,
    #[arg(value_name = "QUERY")]
    query: Option<String>,
    #[arg(value_name = "SEARCH_FROM")]
    search_from: Option<PathBuf>,
    #[arg(long, help = "Match without regard to uppercase or lowercase letters")]
    auto: bool,
    /// Restrict search to a provider-defined resource kind.
    #[arg(long, value_name = "KIND")]
    kind: Option<String>,
}

#[derive(Debug, Subcommand)]
enum FindCommands {
    /// Find files by name or file content.
    File {
        query: Option<String>,
        #[arg(value_name = "SEARCH_FROM")]
        search_from: Option<PathBuf>,
        #[arg(long, help = "Match without regard to uppercase or lowercase letters")]
        auto: bool,
    },
    /// Find directories by name.
    Dir {
        query: Option<String>,
        #[arg(value_name = "SEARCH_FROM")]
        search_from: Option<PathBuf>,
        #[arg(long, help = "Match without regard to uppercase or lowercase letters")]
        auto: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum FindType { File, Directory }

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum MatchKind { Name, Content }

#[derive(Debug, Clone, Serialize)]
struct FindMatch { path: String, resource_type: FindType, matched_by: MatchKind }

#[derive(Debug, Serialize)]
struct FindData {
    query: Option<String>,
    search_from: String,
    case_insensitive: bool,
    total: usize,
    matches: Vec<FindMatch>,
}

impl FindArgs {
    pub(crate) fn known_output_types(&self) -> Option<Vec<ResourceType>> {
        match self.action.as_ref() {
            Some(FindCommands::File { .. }) => Some(vec![ResourceType::File]),
            Some(FindCommands::Dir { .. }) => Some(vec![ResourceType::Directory]),
            None => None,
        }
    }

    /// Translate CLI syntax into provider-neutral search intent. The root is
    /// resolved by the filesystem CLI adapter; providers own search semantics.
    pub(crate) fn provider_request(&self, context: &AppContext) -> anyhow::Result<OperationRequest> {
        let (query, search_from, expected, auto) = match &self.action {
            Some(FindCommands::File { query, search_from, auto }) =>
                (query.clone(), search_from.clone(), Some("file"), *auto),
            Some(FindCommands::Dir { query, search_from, auto }) =>
                (query.clone(), search_from.clone(), Some("directory"), *auto),
            None => (
                Some(self.query.clone().context(
                    "provide a search query, or use 'bro find file' / 'bro find dir' to list a resource type"
                )?),
                self.search_from.clone(),
                None,
                self.auto,
            ),
        };
        let query = if expected == Some("directory") {
            query.map(|value| value.trim_end_matches(|character| character == '/' || character == char::from(92)).to_string())
        } else {
            query
        };
        if query.as_deref() == Some("") { bail!("search query cannot be empty"); }
        let root = context.resolve_path(search_from.unwrap_or_else(|| PathBuf::from(".")));
        let mut request = OperationRequest::new(OperationKind::Search)
            .with_parameter("root", root.to_string_lossy().to_string())
            .with_parameter("query", query.map(Value::String).unwrap_or(Value::Null))
            .with_parameter("case_insensitive", auto);
        if let Some(kind) = expected {
            request = request.with_parameter("kind", kind);
        }
        Ok(request)
    }
}

pub(crate) struct FindManager;

impl FindManager {
    /// Filesystem search implementation invoked only by FilesystemProvider.
    pub(crate) fn execute_provider(
        &self,
        context: &AppContext,
        operation: &PlannedOperation,
    ) -> anyhow::Result<CommandReport> {
        anyhow::ensure!(operation.provider == "filesystem",
            "find filesystem adapter received provider '{}'", operation.provider);
        let parameter = |name: &str| -> anyhow::Result<&Value> {
            operation.request.parameters.get(name)
                .with_context(|| format!("filesystem search requires '{name}' parameter"))
        };
        let root = PathBuf::from(parameter("root")?.as_str()
            .context("filesystem search root must be a string")?);
        let query = match parameter("query")? {
            Value::Null => None,
            Value::String(value) => Some(value.clone()),
            _ => bail!("filesystem search query must be a string or null"),
        };
        let expected = operation.request.parameters.get("kind")
            .and_then(Value::as_str)
            .map(|kind| match kind {
                "file" => Ok(FindType::File),
                "directory" => Ok(FindType::Directory),
                other => bail!("unsupported filesystem search kind '{other}'"),
            })
            .transpose()?;
        let auto = operation.request.parameters.get("case_insensitive")
            .and_then(Value::as_bool).unwrap_or(false);
        Self::search(context, root, query, expected, auto)
    }

    #[cfg(test)]
    pub(crate) fn execute(&self, context: &AppContext, args: FindArgs) -> anyhow::Result<CommandReport> {
        let request = args.provider_request(context)?;
        let operation = PlannedOperation { provider: "filesystem".into(), request };
        self.execute_provider(context, &operation)
    }

    fn search(
        context: &AppContext,
        root: PathBuf,
        query: Option<String>,
        expected: Option<FindType>,
        auto: bool,
    ) -> anyhow::Result<CommandReport> {
        let metadata = fs::symlink_metadata(&root)
            .with_context(|| format!("could not inspect search directory '{}'", root.display()))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            bail!("search path is not a real directory: {}", root.display());
        }

        let spinner = context.ui.spinner(format!("Searching {}", root.display()));
        let mut report = CommandReport::empty();
        let mut matches = Vec::new();
        let mut pending = Vec::with_capacity(32);
        let mut errors = Vec::new();
        {
            let mut walker = FindWalker {
                context, root: &root, query: query.as_deref(), expected, auto,
                matches: &mut matches, pending: &mut pending, errors: &mut errors, spinner: &spinner,
            };
            walker.walk(&root);
        }
        flush_matches(context, &mut pending);
        spinner.finish_and_clear();

        for item in &matches {
            let kind = match item.resource_type { FindType::File => "file", FindType::Directory => "directory" };
            let by = match item.matched_by { MatchKind::Name => "name", MatchKind::Content => "content" };
            report.success(format!("Found {kind} by {by}: {}", item.path));
        }
        for error in errors {
            let error = format_message(&error);
            context.ui.error(&error);
            report.error(error);
        }
        if matches.is_empty() && report.exit_code == 0 {
            report.info(format!("No matches found{} in {}", query.as_ref().map(|value| format!(" for '{value}'")).unwrap_or_default(), root.display()));
            context.ui.info(report.messages.last().map(|message| message.text.as_str()).unwrap_or("No matches found"));
        }
        report.output = Some(crate::output::filesystem::output(matches.iter().map(|item| {
            ResourceRef::new(
                PathBuf::from(&item.path),
                match item.resource_type { FindType::File => ResourceType::File, FindType::Directory => ResourceType::Directory },
            )
        })));
        report.data = Some(serde_json::to_value(FindData {
            query,
            search_from: root.display().to_string(),
            case_insensitive: auto,
            total: matches.len(),
            matches,
        })?);
        report.mark_streamed();
        Ok(report)
    }
}

struct FindWalker<'a> {
    context: &'a AppContext,
    root: &'a Path,
    query: Option<&'a str>,
    expected: Option<FindType>,
    auto: bool,
    matches: &'a mut Vec<FindMatch>,
    pending: &'a mut Vec<FindMatch>,
    errors: &'a mut Vec<String>,
    spinner: &'a indicatif::ProgressBar,
}

impl FindWalker<'_> {
    fn walk(&mut self, directory: &Path) {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.errors.push(format!("Could not read directory '{}': {error}", directory.display()));
                return;
            }
        };
        let mut entries = entries.filter_map(Result::ok).collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.file_name());

        for entry in entries {
            let path = entry.path();
            if self.context.is_excluded(self.root, &path) { continue; }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.errors.push(format!("Could not inspect '{}': {error}", path.display()));
                    continue;
                }
            };
            let file_type = metadata.file_type();
            if file_type.is_symlink() { continue; }

            if file_type.is_dir() {
                if self.expected != Some(FindType::File)
                    && matches_query(entry.file_name().to_string_lossy().as_ref(), self.query, self.auto)
                {
                    let item = FindMatch { path: path.display().to_string(), resource_type: FindType::Directory, matched_by: MatchKind::Name };
                    self.matches.push(item.clone());
                    self.pending.push(item);
                }
                self.walk(&path);
            } else if file_type.is_file() && self.expected != Some(FindType::Directory) {
                let matched_by = if matches_query(entry.file_name().to_string_lossy().as_ref(), self.query, self.auto) {
                    Some(MatchKind::Name)
                } else {
                    match fs::read(&path) {
                        Ok(bytes) if matches_query(&String::from_utf8_lossy(&bytes), self.query, self.auto) => Some(MatchKind::Content),
                        Ok(_) => None,
                        Err(error) => {
                            self.errors.push(format!("Could not read '{}': {error}", path.display()));
                            None
                        }
                    }
                };
                if let Some(matched_by) = matched_by {
                    let item = FindMatch { path: path.display().to_string(), resource_type: FindType::File, matched_by };
                    self.matches.push(item.clone());
                    self.pending.push(item);
                }
            }
            if self.pending.len() >= 32 {
                flush_matches(self.context, self.pending);
                self.spinner.set_message(format!("Found {} matches", self.matches.len()));
            }
        }
    }
}

fn flush_matches(context: &AppContext, pending: &mut Vec<FindMatch>) {
    for item in pending.drain(..) {
        let kind = match item.resource_type { FindType::File => "file", FindType::Directory => "directory" };
        let by = match item.matched_by { MatchKind::Name => "name", MatchKind::Content => "content" };
        context.ui.success(format!("Found {kind} by {by}: {}", item.path));
    }
}

fn matches_query(value: &str, query: Option<&str>, auto: bool) -> bool {
    let Some(query) = query else { return true; };
    if auto { value.to_lowercase().contains(&query.to_lowercase()) } else { value.contains(query) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ui::Ui;
    use tempfile::tempdir;

    fn context(cwd: PathBuf, excludes: Vec<String>, exclude_defaults: bool) -> AppContext {
        AppContext { cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(), verbose: false, quiet: true, force: false, recursive: false, yes: false, json: false, dry_run: false, excludes, exclude_defaults, ui: Ui::new(true, false) }
    }

    #[test]
    fn finds_file_content_without_case_sensitivity_when_auto_is_enabled() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("nested"))?;
        fs::write(temp.path().join("nested/readme.txt"), "Hello FROM Rust")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec![], false), FindArgs {
            action: Some(FindCommands::File { query: Some("hello from".into()), search_from: Some("nested".into()), auto: true }),
            query: None, search_from: None, auto: false,
        })?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert_eq!(report.data.as_ref().unwrap()["matches"][0]["matched_by"], "content");
        Ok(())
    }

    #[test]
    fn directory_mode_only_returns_matching_directories() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("packages"))?;
        fs::write(temp.path().join("packages.txt"), "packages")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec![], false), FindArgs {
            action: Some(FindCommands::Dir { query: Some("pack".into()), search_from: None, auto: false }),
            query: None, search_from: None, auto: false,
        })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert_eq!(report.data.as_ref().unwrap()["matches"][0]["resource_type"], "directory");
        assert_eq!(report.output.as_ref().unwrap().items[0].kind.as_str(), "directory");
        Ok(())
    }

    #[test]
    fn shorthand_search_finds_names_recursively() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("src"))?;
        fs::write(temp.path().join("src/main.rs"), "fn main() {}")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec![], false), FindArgs {
            action: None, query: Some("main.rs".into()), search_from: None, auto: false,
        })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        Ok(())
    }

    #[test]
    fn file_mode_without_query_lists_all_files() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("nested"))?;
        fs::write(temp.path().join("a.txt"), "a")?;
        fs::write(temp.path().join("nested/b.txt"), "b")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec![], false), FindArgs {
            action: Some(FindCommands::File { query: None, search_from: None, auto: false }),
            query: None, search_from: None, auto: false,
        })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 2);
        Ok(())
    }

    #[test]
    fn excludes_are_applied_to_find_recursion() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("skip"))?;
        fs::write(temp.path().join("skip/needle.txt"), "needle")?;
        fs::write(temp.path().join("keep.txt"), "needle")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec!["skip".into()], false), FindArgs {
            action: Some(FindCommands::File { query: Some("needle".into()), search_from: None, auto: false }),
            query: None, search_from: None, auto: false,
        })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        Ok(())
    }

    #[test]
    fn glob_exclusions_skip_matching_files_and_prune_matching_directories() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("src/cache/nested"))?;
        fs::write(temp.path().join("src/app.ts"), "app")?;
        fs::write(temp.path().join("src/app.generated.ts"), "generated")?;
        fs::write(temp.path().join("src/cache/nested/trace.log"), "trace")?;
        let report = FindManager.execute(
            &context(temp.path().to_path_buf(), vec!["src/**/*.generated.ts".into(), "**/cache/**".into(), "*.log".into()], false),
            FindArgs {
                action: Some(FindCommands::File { query: None, search_from: None, auto: false }),
                query: None, search_from: None, auto: false,
            },
        )?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert!(report.data.as_ref().unwrap()["matches"][0]["path"].as_str().unwrap().ends_with("src/app.ts"));
        Ok(())
    }

    #[test]
    fn default_exclusions_are_applied_to_find() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir(temp.path().join("node_modules"))?;
        fs::write(temp.path().join("node_modules/needle.js"), "needle")?;
        let report = FindManager.execute(&context(temp.path().to_path_buf(), vec![], true), FindArgs {
            action: Some(FindCommands::File { query: Some("needle".into()), search_from: None, auto: false }),
            query: None, search_from: None, auto: false,
        })?;
        assert_eq!(report.data.as_ref().unwrap()["total"], 0);
        Ok(())
    }
}
