use super::copy::{CopyArgs, CopyManager};
use super::create::{CreateArgs, CreateManager};
use super::delete::{DeleteArgs, DeleteManager};
use super::find::FindArgs;
use super::list::ListArgs;
use super::r#move::{MoveArgs, MoveManager};
use super::write::{WriteArgs, WriteManager};
use crate::app::{application::Application, context::AppContext};
use crate::output::{contract::{ResourceRef, ResourceType}, report::{CommandReport, MessageLevel}, response::CommandResponse};
use crate::utils::{time::unix_timestamp_ms, ui::Ui};
use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Component, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "bro", version, about = "A filesystem management CLI.")]
pub(crate) struct Cli {
    #[command(subcommand)] command: Commands,
    #[arg(short, long, global = true)] force: bool,
    #[arg(short, long, global = true)] recursive: bool,
    #[arg(short, long, global = true, conflicts_with = "quiet")] verbose: bool,
    #[arg(short, long, global = true, conflicts_with = "verbose")] quiet: bool,
    #[arg(short, long, global = true)] yes: bool,
    #[arg(long, global = true)] json: bool,
    #[arg(long, global = true)] dry_run: bool,
    #[arg(short = 'e', long = "exclude", value_name = "NAME", action = clap::ArgAction::Append, global = true)]
    excludes: Vec<String>,
    #[arg(long, global = true)] exclude_defaults: bool,
    #[arg(long, value_name = "DIR", global = true)] cwd: Option<PathBuf>,
    #[arg(long, value_name = "FILE", global = true)] config: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Create files or directories.
    Create(CreateArgs),
    /// Delete files or directories.
    Delete(DeleteArgs),
    /// Copy files or directories.
    Copy(CopyArgs),
    /// Move files or directories.
    Move(MoveArgs),
    /// Find files, directories, or matching file content.
    Find(FindArgs),
    /// List files or directories as a tree.
    List(ListArgs),
    /// Write UTF-8 content to one or more files.
    Write(WriteArgs),
}
impl Commands {
    fn name(&self) -> &'static str {
        match self {
            Self::Create(_) => "create", Self::Delete(_) => "delete", Self::Copy(_) => "copy",
            Self::Move(_) => "move", Self::Find(_) => "find", Self::List(_) => "list", Self::Write(_) => "write",
        }
    }

    fn known_output_types(&self) -> Option<Vec<ResourceType>> {
        match self {
            Self::Create(args) => args.known_output_types(),
            Self::Delete(args) => args.known_output_types(),
            Self::Find(args) => args.known_output_types(),
            Self::List(args) => args.known_output_types(),
            Self::Write(args) => args.known_output_types(),
            Self::Copy(_) | Self::Move(_) => None,
        }
    }
}


#[derive(Debug, Clone, Copy)]
enum MatchOperator {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
}

impl MatchOperator {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "contains" => Some(Self::Contains),
            "equals" => Some(Self::Equals),
            "starts-with" => Some(Self::StartsWith),
            "ends-with" => Some(Self::EndsWith),
            _ => None,
        }
    }

    fn matches(self, value: &str, expected: &str) -> bool {
        match self {
            Self::Contains => value.contains(expected),
            Self::Equals => value == expected,
            Self::StartsWith => value.starts_with(expected),
            Self::EndsWith => value.ends_with(expected),
        }
    }
}


#[derive(Debug, Clone, Copy)]
enum SortField {
    Name,
    Path,
}

impl SortField {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "name" => Some(Self::Name),
            "path" => Some(Self::Path),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Path => "path",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "asc" => Some(Self::Ascending),
            "desc" => Some(Self::Descending),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }
}

#[derive(Debug)]
enum KeepPredicate {
    Type(ResourceType),
    Name(MatchOperator, String),
    Path(MatchOperator, String),
}

impl KeepPredicate {
    fn matches(&self, resource: &ResourceRef) -> bool {
        match self {
            Self::Type(kind) => resource.resource_type == *kind,
            Self::Name(operator, expected) => resource.path.file_name()
                .is_some_and(|name| operator.matches(name.to_string_lossy().as_ref(), expected)),
            Self::Path(operator, expected) => operator.matches(resource.path.to_string_lossy().as_ref(), expected),
        }
    }
}

#[derive(Debug)]
enum PipelineStage {
    CopyTo(PathBuf),
    MoveTo(PathBuf),
    Delete(Option<ResourceType>),
    Create(ResourceType, PathBuf),
    Write(String),
    Keep(KeepPredicate),
    Take(usize),
    Skip(usize),
    Reverse,
    Sort(SortField, SortDirection),
}

impl PipelineStage {
    fn parse(tokens: &[OsString]) -> anyhow::Result<Self> {
        let command = tokens.first().and_then(|token| token.to_str()).unwrap_or_default();
        match (command, tokens.len()) {
            ("copy", 3) if tokens[1] == "to" => Ok(Self::CopyTo(PathBuf::from(tokens[2].clone()))),
            ("move", 3) if tokens[1] == "to" => Ok(Self::MoveTo(PathBuf::from(tokens[2].clone()))),
            ("delete", 1) => Ok(Self::Delete(None)),
            ("delete", 2) => {
                let kind = tokens[1].to_str().and_then(ResourceType::parse);
                match kind {
                    Some(kind) => Ok(Self::Delete(Some(kind))),
                    None => bail!("delete pipeline stage accepts only 'file' or 'dir'"),
                }
            }
            ("create", 3) => {
                let kind = tokens[1].to_str().and_then(ResourceType::parse)
                    .context("create pipeline stage expects 'file' or 'dir'")?;
                let name = PathBuf::from(tokens[2].clone());
                if name.is_absolute() || name.components().count() != 1 || !matches!(name.components().next(), Some(Component::Normal(_))) {
                    bail!("pipeline create expects a single child name, not a path: {}", name.display());
                }
                Ok(Self::Create(kind, name))
            }
            ("write", 3) if tokens[1] == "file" => {
                let content = tokens[2].to_str().context("write pipeline content must be valid UTF-8")?;
                Ok(Self::Write(content.to_string()))
            }
            ("take", 2) => {
                let count = tokens[1].to_str().context("take count must be a non-negative integer")?
                    .parse::<usize>().context("take count must be a non-negative integer")?;
                Ok(Self::Take(count))
            }
            ("skip", 2) => {
                let count = tokens[1].to_str().context("skip count must be a non-negative integer")?
                    .parse::<usize>().context("skip count must be a non-negative integer")?;
                Ok(Self::Skip(count))
            }
            ("reverse", 1) => Ok(Self::Reverse),
            ("sort", 2) | ("sort", 3) => {
                let field = tokens[1].to_str().and_then(SortField::parse)
                    .context("sort field must be 'name' or 'path'")?;
                let direction = if tokens.len() == 3 {
                    tokens[2].to_str().and_then(SortDirection::parse)
                        .context("sort direction must be 'asc' or 'desc'")?
                } else {
                    SortDirection::Ascending
                };
                Ok(Self::Sort(field, direction))
            }
            ("keep", 2) => {
                let kind = tokens[1].to_str().and_then(ResourceType::parse)
                    .context("keep type filter accepts only 'file' or 'dir'")?;
                Ok(Self::Keep(KeepPredicate::Type(kind)))
            }
            ("keep", 4) if tokens[1] == "name" || tokens[1] == "path" => {
                let field = tokens[1].to_str().expect("matched ASCII field");
                let operator = tokens[2].to_str().and_then(MatchOperator::parse)
                    .context("keep filter operator must be contains, equals, starts-with, or ends-with")?;
                let expected = tokens[3].to_str().context("keep filter value must be valid UTF-8")?;
                if expected.is_empty() { bail!("keep filter value cannot be empty"); }
                let predicate = if field == "name" {
                    KeepPredicate::Name(operator, expected.to_string())
                } else {
                    KeepPredicate::Path(operator, expected.to_string())
                };
                Ok(Self::Keep(predicate))
            }
            _ => bail!("invalid pipeline stage. Use 'and keep file|dir', 'and keep name|path contains|equals|starts-with|ends-with VALUE', 'and take COUNT', 'and skip COUNT', 'and reverse', 'and sort name|path [asc|desc]', 'and copy to DEST', 'and move to DEST', 'and delete [file|dir]', 'and create file|dir NAME', or 'and write file CONTENT'"),
        }
    }

    fn name(&self) -> &'static str {
        match self { Self::CopyTo(_) => "copy", Self::MoveTo(_) => "move", Self::Delete(_) => "delete", Self::Create(_, _) => "create", Self::Write(_) => "write", Self::Keep(_) => "keep", Self::Take(_) => "take", Self::Skip(_) => "skip", Self::Reverse => "reverse", Self::Sort(_, _) => "sort" }
    }

    fn required_input(&self) -> Option<ResourceType> {
        match self {
            Self::Create(_, _) => Some(ResourceType::Directory),
            Self::Write(_) => Some(ResourceType::File),
            Self::Delete(Some(kind)) => Some(*kind),
            Self::CopyTo(_) | Self::MoveTo(_) | Self::Delete(None) | Self::Keep(_)
            | Self::Take(_) | Self::Skip(_) | Self::Reverse | Self::Sort(_, _) => None,
        }
    }

    fn known_output_types(&self, input: Option<Vec<ResourceType>>) -> Option<Vec<ResourceType>> {
        match self {
            Self::CopyTo(_) | Self::MoveTo(_) => input,
            Self::Delete(_) => Some(Vec::new()),
            Self::Create(kind, _) => Some(vec![*kind]),
            Self::Write(_) => Some(vec![ResourceType::File]),
            Self::Keep(KeepPredicate::Type(kind)) => Some(match input {
                Some(types) => types.into_iter().filter(|actual| actual == kind).collect(),
                None => vec![*kind],
            }),
            Self::Keep(KeepPredicate::Name(_, _) | KeepPredicate::Path(_, _))
            | Self::Take(_) | Self::Skip(_) | Self::Reverse | Self::Sort(_, _) => input,
        }
    }
}

pub(crate) fn run_cli() -> ExitCode {
    let raw = std::env::args_os().collect::<Vec<_>>();
    let segments = match split_pipeline(&raw) {
        Ok(segments) => segments,
        Err(error) => { eprintln!("[error] {error:#}"); return ExitCode::FAILURE; }
    };
    let is_pipeline = segments.len() > 1;
    let (segments, global_args) = hoist_global_options(segments);
    let mut first = vec![OsString::from("bro")];
    first.extend(global_args);
    first.extend(segments.first().cloned().unwrap_or_default());
    let cli = Cli::parse_from(first);

    let command_name = if is_pipeline { "pipeline" } else { cli.command.name() };
    let started_at = unix_timestamp_ms();
    let timer = Instant::now();
    let current_dir = std::env::current_dir();
    let process_cwd = current_dir.as_ref().map(Clone::clone).unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cli.cwd.map_or_else(|| process_cwd.clone(), |path| if path.is_absolute() { path } else { process_cwd.join(path) });
    let config_path = cli.config.map(|path| if path.is_absolute() { path } else { cwd.join(path) });
    let ui = Ui::new(cli.quiet || cli.json, cli.verbose);
    let context = AppContext { cwd: cwd.clone(), config_path, verbose: cli.verbose, quiet: cli.quiet, force: cli.force, recursive: cli.recursive, yes: cli.yes, json: cli.json, dry_run: cli.dry_run, excludes: cli.excludes, exclude_defaults: cli.exclude_defaults, ui: ui.clone() };

    let report = match current_dir {
        Ok(_) if is_pipeline => {
            let stages = segments.iter().skip(1).map(|tokens| PipelineStage::parse(tokens)).collect::<anyhow::Result<Vec<_>>>();
            match stages {
                Ok(stages) => execute_pipeline(&context, cli.command, stages).unwrap_or_else(|error| CommandReport::failure(format!("{error:#}"))),
                Err(error) => CommandReport::failure(format!("{error:#}")),
            }
        }
        Ok(_) => Application::new(context).execute(cli.command).unwrap_or_else(|error| CommandReport::failure(format!("{error:#}"))),
        Err(error) => CommandReport::failure(format!("Could not determine the current working directory: {error}")),
    };
    let duration_ms = timer.elapsed().as_millis().min(u64::MAX as u128) as u64;
    let response = CommandResponse::from_report(command_name, cwd.display().to_string(), started_at, duration_ms, &report);
    if cli.json {
        if let Err(error) = write_json(&response) { eprintln!("[error] Could not write JSON response: {error}"); return ExitCode::FAILURE; }
    } else { report.render_human(&ui); }
    ExitCode::from(report.exit_code.clamp(0, 255) as u8)
}

fn split_pipeline(raw: &[OsString]) -> anyhow::Result<Vec<Vec<OsString>>> {
    let mut segments = vec![Vec::new()];
    for (index, token) in raw.iter().enumerate().skip(1) {
        if token == "and" && raw.get(index + 1).is_some_and(|next| next == "and") { bail!("empty pipeline stage between consecutive separators"); }
        let is_option_value = index > 1 && raw.get(index - 1).is_some_and(|previous| {
            matches!(previous.to_str(), Some("--cwd" | "--config" | "--exclude" | "-e"))
        });
        let next_is_stage = raw.get(index + 1).is_some_and(|next| {
            matches!(next.to_str(), Some("copy" | "move" | "delete" | "create" | "write" | "keep" | "take" | "skip" | "reverse" | "sort"))
        });
        if token == "and" && !is_option_value && next_is_stage {
            if segments.last().is_some_and(Vec::is_empty) { bail!("'and' must separate two commands"); }
            segments.push(Vec::new());
        } else {
            segments.last_mut().expect("initial segment exists").push(token.clone());
        }
    }
    if segments.len() > 1 && segments.last().is_some_and(Vec::is_empty) { bail!("pipeline cannot end with 'and'"); }
    Ok(segments)
}

fn hoist_global_options(mut segments: Vec<Vec<OsString>>) -> (Vec<Vec<OsString>>, Vec<OsString>) {
    let mut globals = Vec::new();
    for segment in segments.iter_mut().skip(1) {
        let mut kept = Vec::new();
        let original = std::mem::take(segment);
        let mut iter = original.into_iter().peekable();
        while let Some(token) = iter.next() {
            let text = token.to_string_lossy();
            let takes_value = matches!(text.as_ref(), "--cwd" | "--config" | "--exclude" | "-e");
            let is_flag = matches!(text.as_ref(), "--force" | "-f" | "--recursive" | "-r" | "--verbose" | "-v" | "--quiet" | "-q" | "--yes" | "-y" | "--json" | "--dry-run" | "--exclude-defaults");
            if takes_value {
                globals.push(token);
                if let Some(value) = iter.next() { globals.push(value); }
            } else if is_flag || text.starts_with("--cwd=") || text.starts_with("--config=") || text.starts_with("--exclude=") {
                globals.push(token);
            } else {
                kept.push(token);
            }
        }
        *segment = kept;
    }
    (segments, globals)
}

fn validate_pipeline_plan(first: &Commands, stages: &[PipelineStage]) -> anyhow::Result<()> {
    let mut known_output = first.known_output_types();
    for stage in stages {
        if let (Some(resources), Some(expected)) = (&known_output, stage.required_input()) {
            if let Some(actual) = resources.iter().find(|actual| **actual != expected) {
                bail!(
                    "pipeline cannot run: '{}' requires {} input, but the preceding command is statically known to produce {} resources",
                    stage.name(),
                    expected.label(),
                    actual.label()
                );
            }
        }
        known_output = stage.known_output_types(known_output);
    }
    Ok(())
}

fn execute_pipeline(context: &AppContext, first: Commands, stages: Vec<PipelineStage>) -> anyhow::Result<CommandReport> {
    validate_pipeline_plan(&first, &stages)?;
    let mut reports: Vec<(String, CommandReport)> = Vec::with_capacity(stages.len() + 1);
    let first_name = first.name().to_string();
    let current = Application::new(context.clone_for_pipeline()).execute(first)?;
    let mut resources = resources_from_report(&current, &first_name)?;
    let mut final_output = current.output.clone();
    reports.push((first_name, current));

    for stage in stages {
        if reports.last().is_some_and(|(_, report)| report.exit_code != 0) { break; }
        if resources.is_empty() {
            let mut empty = CommandReport::empty();
            empty.info(format!("Skipped {}: the previous command produced no resources", stage.name()));
            reports.push((stage.name().to_string(), empty));
            continue;
        }
        validate_stage_input(&stage, &resources)?;
        let report = execute_pipeline_stage(context, &stage, &resources)?;
        let stage_name = stage.name().to_string();
        resources = resources_from_report(&report, &stage_name)?;
        final_output = report.output.clone();
        let failed = report.exit_code != 0;
        reports.push((stage_name, report));
        if failed { break; }
    }

    let mut combined = CommandReport::empty();
    let mut stage_data = Vec::new();
    let mut final_data = Value::Null;
    for (name, mut report) in reports {
        if report.exit_code != 0 { combined.exit_code = report.exit_code; }
        if !report.streamed {
            for message in report.messages.drain(..) {
                match message.level {
                    MessageLevel::Info => combined.info(message.text),
                    MessageLevel::Success => combined.success(message.text),
                    MessageLevel::Error => combined.error(message.text),
                }
            }
        }
        final_data = report.data.clone().unwrap_or(Value::Null);
        stage_data.push(json!({"command": name, "exit_code": report.exit_code, "data": report.data, "output": report.output}));
    }
    combined.data = Some(json!({"stages": stage_data, "result": final_data}));
    combined.output = final_output;
    Ok(combined)
}

fn validate_stage_input(stage: &PipelineStage, resources: &[ResourceRef]) -> anyhow::Result<()> {
    let expected = match stage {
        PipelineStage::Create(_, _) => Some(ResourceType::Directory),
        PipelineStage::Write(_) => Some(ResourceType::File),
        PipelineStage::Delete(Some(kind)) => Some(*kind),
        _ => None,
    };
    if let Some(expected) = expected {
        if let Some(resource) = resources.iter().find(|resource| resource.resource_type != expected) {
            bail!("{} stage requires {} input, but previous output contains {}: {}", stage.name(), expected.label(), resource.resource_type.label(), resource.path.display());
        }
    }
    Ok(())
}

fn execute_pipeline_stage(
    context: &AppContext,
    stage: &PipelineStage,
    resources: &[ResourceRef],
) -> anyhow::Result<CommandReport> {
    match stage {
        PipelineStage::Keep(predicate) => {
            let selected = resources.iter().filter(|resource| predicate.matches(resource)).cloned().collect::<Vec<_>>();
            let description = match predicate {
                KeepPredicate::Type(kind) => format!("{} resources", kind.label()),
                KeepPredicate::Name(_, value) => format!("resources matching name '{value}'"),
                KeepPredicate::Path(_, value) => format!("resources matching path '{value}'"),
            };
            Ok(selection_report("keep", description, selected))
        }
        PipelineStage::Take(count) => Ok(selection_report(
            "take", format!("first {count} resources"), resources.iter().take(*count).cloned().collect(),
        )),
        PipelineStage::Skip(count) => Ok(selection_report(
            "skip", format!("skipped first {count} resources"), resources.iter().skip(*count).cloned().collect(),
        )),
        PipelineStage::Reverse => {
            let mut selected = resources.to_vec();
            selected.reverse();
            Ok(selection_report("reverse", "reversed resource order".to_string(), selected))
        }
        PipelineStage::Sort(field, direction) => {
            let mut selected = resources.to_vec();
            selected.sort_by(|left, right| {
                let ordering = match field {
                    SortField::Name => left.path.file_name().unwrap_or_default().to_string_lossy()
                        .cmp(&right.path.file_name().unwrap_or_default().to_string_lossy()),
                    SortField::Path => left.path.to_string_lossy().cmp(&right.path.to_string_lossy()),
                };
                match direction {
                    SortDirection::Ascending => ordering,
                    SortDirection::Descending => ordering.reverse(),
                }
            });
            Ok(selection_report(
                "sort",
                format!("sorted by {} {}", field.label(), direction.label()),
                selected,
            ))
        }
        PipelineStage::CopyTo(destination) => CopyManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            destination.clone(),
        ),
        PipelineStage::MoveTo(destination) => MoveManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            destination.clone(),
        ),
        PipelineStage::Delete(kind) => DeleteManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            *kind,
        ),
        PipelineStage::Create(kind, name) => CreateManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.join(name)).collect(),
            *kind,
        ),
        PipelineStage::Write(content) => WriteManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.clone()).collect(),
            content.clone(),
        ),
    }
}


fn selection_report(operation: &str, description: String, resources: Vec<ResourceRef>) -> CommandReport {
    let mut report = CommandReport::empty();
    report.info(format!("{}: {} resource(s)", description, resources.len()));
    report.data = Some(json!({
        "operation": operation,
        "total": resources.len(),
        "filter": if operation == "keep" { Some(description.clone()) } else { None },
        "selection": description,
        "items": resources.iter().map(|resource| json!({
            "path": resource.path,
            "resource_type": resource.resource_type.label(),
        })).collect::<Vec<_>>(),
    }));
    report.output = Some(crate::output::contract::CommandOutput::filesystem(resources));
    report
}

fn resources_from_report(report: &CommandReport, command: &str) -> anyhow::Result<Vec<ResourceRef>> {
    let output = report.output.as_ref().with_context(|| {
        format!("command '{command}' did not provide the required typed filesystem output contract")
    })?;
    output.validate().with_context(|| format!("invalid output from command '{command}'"))?;
    Ok(output.resources.clone())
}

fn write_json(response: &CommandResponse) -> io::Result<()> {
    let stdout = io::stdout(); let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, response).map_err(io::Error::other)?;
    output.write_all(b"\n")
}

trait PipelineContextClone {
    fn clone_for_pipeline(&self) -> AppContext;
}
impl PipelineContextClone for AppContext {
    fn clone_for_pipeline(&self) -> AppContext {
        AppContext { cwd: self.cwd.clone(), config_path: self.config_path.clone(), verbose: self.verbose, quiet: self.quiet, force: self.force, recursive: self.recursive, yes: self.yes, json: self.json, dry_run: self.dry_run, excludes: self.excludes.clone(), exclude_defaults: self.exclude_defaults, ui: self.ui.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::contract::CommandOutput;

    #[test]
    fn pipeline_consumes_typed_output_instead_of_json_shape() -> anyhow::Result<()> {
        let mut report = CommandReport::empty();
        report.data = Some(json!({"matches": [{"path": "wrong.json.path", "resource_type": "file"}]}));
        report.output = Some(CommandOutput::filesystem([
            ResourceRef::new("/typed/path", ResourceType::Directory),
        ]));
        let resources = resources_from_report(&report, "test")?;
        assert_eq!(resources, vec![ResourceRef::new("/typed/path", ResourceType::Directory)]);
        Ok(())
    }

    #[test]
    fn pipeline_rejects_unknown_output_schema_versions() {
        let mut report = CommandReport::empty();
        report.output = Some(CommandOutput { schema_version: 999, resources: Vec::new() });
        assert!(resources_from_report(&report, "future-command").is_err());
    }

    #[test] fn splits_pipeline_stages() {
        let args = ["bro", "find", "dir", "docs", ".", "and", "copy", "to", "backup/"].map(OsString::from);
        let segments = split_pipeline(&args).unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[1], ["copy", "to", "backup/"].map(OsString::from));
    }
    #[test] fn rejects_empty_pipeline_stage() {
        let args = ["bro", "find", "docs", "and", "and", "delete"].map(OsString::from);
        assert!(split_pipeline(&args).is_err());
    }
    #[test] fn parses_keep_stage_and_narrows_known_resource_types() {
        let stage = PipelineStage::parse(&["keep", "file"].map(OsString::from)).unwrap();
        assert!(matches!(stage, PipelineStage::Keep(KeepPredicate::Type(ResourceType::File))));
        assert_eq!(stage.known_output_types(Some(vec![ResourceType::File, ResourceType::Directory])), Some(vec![ResourceType::File]));
        assert_eq!(stage.known_output_types(Some(vec![ResourceType::Directory])), Some(Vec::new()));
        assert_eq!(stage.known_output_types(None), Some(vec![ResourceType::File]));
    }

    #[test]
    fn parses_name_and_path_filter_operators() -> anyhow::Result<()> {
        let name = PipelineStage::parse(&["keep", "name", "ends-with", ".rs"].map(OsString::from))?;
        let path = PipelineStage::parse(&["keep", "path", "contains", "/src/"].map(OsString::from))?;
        assert!(matches!(name, PipelineStage::Keep(KeepPredicate::Name(MatchOperator::EndsWith, ref value)) if value == ".rs"));
        assert!(matches!(path, PipelineStage::Keep(KeepPredicate::Path(MatchOperator::Contains, ref value)) if value == "/src/"));
        assert!(PipelineStage::parse(&["keep", "name", "regex", "x"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["keep", "name", "contains", ""].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn name_and_path_predicates_filter_typed_resources() {
        let resources = [
            ResourceRef::new("/workspace/src/main.rs", ResourceType::File),
            ResourceRef::new("/workspace/src/lib.rs", ResourceType::File),
            ResourceRef::new("/workspace/docs/readme.md", ResourceType::File),
            ResourceRef::new("/workspace/src", ResourceType::Directory),
        ];
        let by_name = KeepPredicate::Name(MatchOperator::EndsWith, ".rs".to_string());
        let selected = resources.iter().filter(|resource| by_name.matches(resource)).collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        let by_path = KeepPredicate::Path(MatchOperator::Contains, "/docs/".to_string());
        let selected = resources.iter().filter(|resource| by_path.matches(resource)).collect::<Vec<_>>();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].path, PathBuf::from("/workspace/docs/readme.md"));
    }

    #[test]
    fn parses_sequence_pipeline_stages_and_rejects_invalid_counts() -> anyhow::Result<()> {
        assert!(matches!(PipelineStage::parse(&["take", "3"].map(OsString::from))?, PipelineStage::Take(3)));
        assert!(matches!(PipelineStage::parse(&["skip", "0"].map(OsString::from))?, PipelineStage::Skip(0)));
        assert!(matches!(PipelineStage::parse(&["reverse"].map(OsString::from))?, PipelineStage::Reverse));
        assert!(PipelineStage::parse(&["take", "-1"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["skip", "many"].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn parses_sort_fields_and_directions() -> anyhow::Result<()> {
        assert!(matches!(PipelineStage::parse(&["sort", "name"].map(OsString::from))?, PipelineStage::Sort(SortField::Name, SortDirection::Ascending)));
        assert!(matches!(PipelineStage::parse(&["sort", "path", "desc"].map(OsString::from))?, PipelineStage::Sort(SortField::Path, SortDirection::Descending)));
        assert!(PipelineStage::parse(&["sort", "size"].map(OsString::from)).is_err());
        assert!(PipelineStage::parse(&["sort", "name", "sideways"].map(OsString::from)).is_err());
        Ok(())
    }

    #[test]
    fn sequence_stages_select_and_reorder_resources_before_writing() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
            std::fs::write(temp.path().join(name), "old")?;
        }
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["keep", "file"].map(OsString::from))?,
            PipelineStage::parse(&["skip", "1"].map(OsString::from))?,
            PipelineStage::parse(&["sort", "name", "desc"].map(OsString::from))?,
            PipelineStage::parse(&["take", "1"].map(OsString::from))?,
            PipelineStage::parse(&["reverse"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "updated"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("alpha.txt"))?, "old");
        assert_eq!(std::fs::read_to_string(temp.path().join("beta.txt"))?, "old");
        assert_eq!(std::fs::read_to_string(temp.path().join("gamma.txt"))?, "updated");
        assert_eq!(report.output.as_ref().unwrap().resources.len(), 1);
        Ok(())
    }

    #[test]
    fn reverse_stage_reorders_resources_consumed_by_copy() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
            std::fs::write(temp.path().join(name), name)?;
        }
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["keep", "file"].map(OsString::from))?,
            PipelineStage::parse(&["skip", "1"].map(OsString::from))?,
            PipelineStage::parse(&["reverse"].map(OsString::from))?,
            PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        let copied = &report.output.as_ref().unwrap().resources;
        assert_eq!(copied.iter().map(|item| item.path.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>(), ["gamma.txt", "beta.txt"]);
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/gamma.txt"))?, "gamma.txt");
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/beta.txt"))?, "beta.txt");
        Ok(())
    }

    #[test]
    fn reverse_stage_changes_resource_order_and_take_zero_selects_nothing() -> anyhow::Result<()> {
        let resources = vec![
            ResourceRef::new("/workspace/a", ResourceType::File),
            ResourceRef::new("/workspace/b", ResourceType::File),
            ResourceRef::new("/workspace/c", ResourceType::File),
        ];
        let mut reversed = resources.clone();
        reversed.reverse();
        let report = selection_report("reverse", "reversed resource order".to_string(), reversed);
        assert_eq!(report.output.unwrap().resources, vec![
            ResourceRef::new("/workspace/c", ResourceType::File),
            ResourceRef::new("/workspace/b", ResourceType::File),
            ResourceRef::new("/workspace/a", ResourceType::File),
        ]);
        let empty = selection_report("take", "first 0 resources".to_string(), resources.into_iter().take(0).collect());
        assert!(empty.output.unwrap().resources.is_empty());
        Ok(())
    }

    #[test]
    fn keep_stage_filters_mixed_results_before_file_write() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("folder"))?;
        std::fs::write(temp.path().join("note.txt"), "old")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "list", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["keep", "file"].map(OsString::from))?,
            PipelineStage::parse(&["keep", "name", "ends-with", ".txt"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "updated"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("note.txt"))?, "updated");
        assert!(temp.path().join("folder").is_dir());
        assert_eq!(report.output.as_ref().unwrap().resources.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().resources[0].resource_type, ResourceType::File);
        Ok(())
    }

    #[test] fn parses_copy_stage_contract() {
        let args = ["copy", "to", "new-packages/"].map(OsString::from);
        assert!(matches!(PipelineStage::parse(&args).unwrap(), PipelineStage::CopyTo(_)));
    }
    #[test] fn rejects_create_path_traversal() {
        let args = ["create", "file", "../outside"].map(OsString::from);
        assert!(PipelineStage::parse(&args).is_err());
    }

    #[test]
    fn executes_find_create_write_pipeline() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs/", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "Hello"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("docs/README.md"))?, "Hello");
        Ok(())
    }

    #[test]
    fn pipeline_copy_consumes_find_directory_results() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir_all(temp.path().join("packages/nested"))?;
        std::fs::write(temp.path().join("packages/nested/file.txt"), "payload")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "packages/", "."])?.command;
        let stages = vec![PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(temp.path().join("backup/packages/nested/file.txt"))?, "payload");
        Ok(())
    }

    #[test]
    fn dry_run_pipeline_propagates_planned_resources_without_mutating() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: true, recursive: false, yes: false, json: false, dry_run: true,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs/", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "Hello"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert!(!temp.path().join("docs/README.md").exists());
        let output = report.output.as_ref().unwrap();
        assert_eq!(output.resources.len(), 1);
        assert_eq!(output.resources[0].resource_type, ResourceType::File);
        let data = report.data.as_ref().unwrap();
        assert_eq!(data["stages"][1]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["data"]["items"][0]["status"], "planned");
        assert_eq!(data["stages"][2]["output"]["resources"][0]["resource_type"], "file");
        Ok(())
    }

    #[test]
    fn statically_invalid_pipeline_is_rejected_before_initial_command_mutates() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "create", "file", "first.txt"])?.command;
        let stages = vec![PipelineStage::parse(&["create", "file", "child.txt"].map(OsString::from))?];
        assert!(execute_pipeline(&context, first, stages).is_err());
        assert!(!temp.path().join("first.txt").exists());
        Ok(())
    }
    #[test]
    fn pipelines_can_copy_then_delete_using_the_same_typed_contract() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        std::fs::write(temp.path().join("docs/notes.txt"), "needle")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "file", "needle", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["copy", "to", "backup/"].map(OsString::from))?,
            PipelineStage::parse(&["delete", "file"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 0);
        assert!(temp.path().join("docs/notes.txt").is_file());
        assert!(!temp.path().join("backup/notes.txt").exists());
        assert!(report.output.as_ref().unwrap().resources.is_empty());
        Ok(())
    }

    #[test]
    fn pipeline_stage_parser_accepts_resource_type_aliases() -> anyhow::Result<()> {
        let create = PipelineStage::parse(&["create", "dir", "child"].map(OsString::from))?;
        assert!(matches!(create, PipelineStage::Create(ResourceType::Directory, _)));
        let delete = PipelineStage::parse(&["delete", "directory"].map(OsString::from))?;
        assert!(matches!(delete, PipelineStage::Delete(Some(ResourceType::Directory))));
        Ok(())
    }

    #[test]
    fn failed_pipeline_stage_prevents_later_mutations() -> anyhow::Result<()> {
        use crate::utils::ui::Ui;
        use tempfile::tempdir;
        let temp = tempdir()?;
        std::fs::create_dir(temp.path().join("docs"))?;
        std::fs::write(temp.path().join("docs/README.md"), "preserve")?;
        let context = AppContext {
            cwd: temp.path().to_path_buf(), config_path: None, verbose: false, quiet: true,
            force: false, recursive: false, yes: false, json: false, dry_run: false,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        };
        let first = Cli::try_parse_from(["bro", "find", "dir", "docs", "."])?.command;
        let stages = vec![
            PipelineStage::parse(&["create", "file", "README.md"].map(OsString::from))?,
            PipelineStage::parse(&["write", "file", "overwrite"].map(OsString::from))?,
        ];
        let report = execute_pipeline(&context, first, stages)?;
        assert_eq!(report.exit_code, 1);
        assert_eq!(std::fs::read_to_string(temp.path().join("docs/README.md"))?, "preserve");
        Ok(())
    }

}


#[cfg(test)]
mod cli_parse_tests {
    use super::*;
    #[test] fn parses_shorthand_create() { assert!(Cli::try_parse_from(["bro", "create", "main.ts", "packages/"]).is_ok()); }
    #[test] fn parses_shorthand_copy() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_copy_sources() { assert!(Cli::try_parse_from(["bro", "copy", "src/", "packages/", "-t", "project/"]).is_ok()); }
    #[test] fn parses_shorthand_delete() { assert!(Cli::try_parse_from(["bro", "delete", "old.txt"]).is_ok()); }
    #[test] fn parses_explicit_delete() { assert!(Cli::try_parse_from(["bro", "delete", "dir", "cache/"]).is_ok()); }
    #[test] fn parses_shorthand_move() { assert!(Cli::try_parse_from(["bro", "move", "src/", "resource/"]).is_ok()); }
    #[test] fn parses_multiple_move_sources() { assert!(Cli::try_parse_from(["bro", "move", "a.txt", "b.txt", "-t", "backup/"]).is_ok()); }
    #[test] fn parses_shorthand_find() { assert!(Cli::try_parse_from(["bro", "find", "needle", "./src/"]).is_ok()); }
    #[test] fn parses_typed_file_find_with_auto() { assert!(Cli::try_parse_from(["bro", "find", "file", "needle", "./src/", "--auto"]).is_ok()); }
    #[test] fn parses_typed_directory_find() { assert!(Cli::try_parse_from(["bro", "find", "dir", "packages", "./"]).is_ok()); }
    #[test] fn parses_find_file_listing() { assert!(Cli::try_parse_from(["bro", "find", "file"]).is_ok()); }
    #[test] fn parses_find_directory_listing() { assert!(Cli::try_parse_from(["bro", "find", "dir"]).is_ok()); }
    #[test] fn parses_recursive_list_with_repeated_excludes() { assert!(Cli::try_parse_from(["bro", "list", "dir", ".", "-r", "-e", "node_modules", "-e", "docs", "--exclude-defaults"]).is_ok()); }
    #[test] fn parses_file_list_with_path() { assert!(Cli::try_parse_from(["bro", "list", "file", "./src"]).is_ok()); }
    #[test] fn parses_shorthand_list_path() { assert!(Cli::try_parse_from(["bro", "list", "."]).is_ok()); }
    #[test] fn parses_shorthand_recursive_list_path() { assert!(Cli::try_parse_from(["bro", "list", ".", "-r"]).is_ok()); }
    #[test] fn treats_terminal_and_as_a_write_value() { let args = ["bro", "find", "file", "needle", "and"].map(OsString::from); assert_eq!(split_pipeline(&args).unwrap().len(), 1); }
    #[test] fn parses_write_command() { assert!(Cli::try_parse_from(["bro", "write", "README.md", "--content", "Hello"]).is_ok()); }
    #[test] fn parses_pipeline_global_force_after_final_stage() {
        let segments = vec![["find", "dir", "docs"].into_iter().map(OsString::from).collect(), ["write", "file", "Hello", "--force"].into_iter().map(OsString::from).collect()];
        let (_, globals) = hoist_global_options(segments);
        assert_eq!(globals, vec![OsString::from("--force")]);
    }
}