//! Pipeline command execution.
//!
//! This module consumes the syntax tree produced by `crate::language` and
//! dispatches it to command managers. Parsing and tokenization do not live here.

use super::command::Commands;
use super::copy::CopyManager;
use super::create::CreateManager;
use super::delete::DeleteManager;
use super::r#move::MoveManager;
use super::write::WriteManager;
use crate::app::{application::Application, context::AppContext};
use crate::language::{PipelineStage, SortDirection, SortField};
use crate::output::{contract::{ResourceRef, ResourceType}, report::{CommandReport, MessageLevel}};
use anyhow::{Context, bail};
use serde_json::{Value, json};

fn validate_pipeline_plan(first: &Commands, stages: &[PipelineStage]) -> anyhow::Result<()> {
    let mut known_output = first.known_output_types();
    for stage in stages {
        if let (Some(resources), Some(expected)) = (&known_output, stage.required_input()) {
            if let Some(actual) = resources.iter().find(|actual| **actual != expected) {
                bail!(
                    "pipeline cannot run: '{}' requires {} input, but the preceding command is statically known to produce {} resources",
                    stage.name(),
                    expected,
                    actual
                );
            }
        }
        known_output = stage.known_output_types(known_output);
    }
    Ok(())
}

pub(crate) fn execute_pipeline(context: &AppContext, first: Commands, stages: Vec<PipelineStage>) -> anyhow::Result<CommandReport> {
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
        PipelineStage::Create(_, _) => Some("directory"),
        PipelineStage::Write(_) => Some("file"),
        PipelineStage::Delete(Some(kind)) => Some(kind.as_str()),
        _ => None,
    };
    if let Some(expected) = expected {
        if let Some(resource) = resources.iter().find(|resource| resource.resource_type.label() != expected) {
            bail!("{} stage requires {} input, but previous output contains {}: {}", stage.name(), expected, resource.resource_type.label(), resource.path.display());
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
        PipelineStage::Where(expression) => {
            let selected = resources.iter().filter(|resource| expression.matches(&resource.descriptor())).cloned().collect::<Vec<_>>();
            Ok(selection_report("where", "filtered resources using predicates".to_string(), selected))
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
            kind.as_deref().map(|value| ResourceType::parse(value).context("filesystem delete stages support only file and directory resources")).transpose()?,
        ),
        PipelineStage::Create(kind, name) => CreateManager.execute_pipeline(
            context,
            resources.iter().map(|resource| resource.path.join(name)).collect(),
            ResourceType::parse(kind).context("filesystem create stages support only file and directory resources")?,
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
        "filter": if operation == "where" { Some(description.clone()) } else { None },
        "selection": description,
        "items": resources.iter().map(|resource| json!({
            "path": resource.path,
            "resource_type": resource.resource_type.label(),
        })).collect::<Vec<_>>(),
    }));
    report.output = Some(crate::output::contract::CommandOutput::filesystem(resources));
    report
}

pub(crate) fn resources_from_report(report: &CommandReport, command: &str) -> anyhow::Result<Vec<ResourceRef>> {
    let output = report.output.as_ref().with_context(|| {
        format!("command '{command}' did not provide the required typed filesystem output contract")
    })?;
    output.validate().with_context(|| format!("invalid output from command '{command}'"))?;
    Ok(output.resources.clone())
}

trait PipelineContextClone {
    fn clone_for_pipeline(&self) -> AppContext;
}
impl PipelineContextClone for AppContext {
    fn clone_for_pipeline(&self) -> AppContext {
        AppContext { cwd: self.cwd.clone(), config_path: self.config_path.clone(), config: self.config.clone(), env: self.env.clone(), verbose: self.verbose, quiet: self.quiet, force: self.force, recursive: self.recursive, yes: self.yes, json: self.json, dry_run: self.dry_run, excludes: self.excludes.clone(), exclude_defaults: self.exclude_defaults, ui: self.ui.clone() }
    }
}

