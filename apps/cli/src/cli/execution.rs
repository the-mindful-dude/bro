//! Pipeline command execution.
//!
//! This module consumes the syntax tree produced by `crate::language` and
//! coordinates engine-backed pipeline execution and pure language transformations. Parsing and tokenization do not live here.

use super::command::Commands;
use super::filesystem_provider::{FilesystemProvider, request_for_stage};
use crate::app::{application::Application, context::AppContext};
use crate::config::{ConfigFile, parse_typed_value};
use crate::utils::diagnostics::format_error;
use crate::language::{PipelineStage, SortDirection, SortField};
use platform::provider::{ExecutionPlan, PlannedOperation};
use platform::execution::{ExecutionEngine, ProviderExecutionEngine};
use crate::output::{contract::ResourceDescriptor, report::{CommandReport, MessageLevel}};
use std::path::Path;
use anyhow::{Context, bail};
use serde_json::{Value, json};
use std::sync::Arc;

fn validate_pipeline_plan(first: &Commands, stages: &[PipelineStage]) -> anyhow::Result<()> {
    let mut known_output = first.known_output_types();
    for stage in stages {
        if let (Some(resources), Some(expected)) = (&known_output, stage.required_input()) {
            if let Some(actual) = resources.iter().find(|actual| actual.as_str() != expected.as_str()) {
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

/// Execute a configuration action from validated language argument roles.
pub(crate) fn execute_config_invocation(
    action: &str,
    key: Option<&str>,
    raw_value: Option<&str>,
    config: &mut ConfigFile,
    path: &Path,
) -> CommandReport {
    let Some(key) = key else {
        if action == "list" {
            let mut report = CommandReport::empty();
            report.info(serde_json::to_string_pretty(&config.settings).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.settings.clone()));
            return report;
        }
        return CommandReport::failure("configuration action requires a key");
    };
    match action {
        "set" => {
            let Some(raw_value) = raw_value else { return CommandReport::failure("config set requires a value"); };
            let value = parse_typed_value(raw_value);
            if let Err(error) = config.set_setting(key, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format_error(&error));
            }
            let mut report = CommandReport::empty();
            report.success(format!("Set config '{key}'"));
            report.data = Some(json!({"key": key, "value": value}));
            report
        }
        "get" => match config.get_setting(key) {
            Some(value) => {
                let mut report = CommandReport::empty();
                report.info(format!("{key} = {value}"));
                report.data = Some(json!({"key": key, "value": value}));
                report
            }
            None => CommandReport::failure(crate::utils::diagnostics::format_message(&format!("config key '{key}' is not set"))),
        },
        "unset" => {
            if !config.unset_setting(key) { return CommandReport::failure(format!("config key '{key}' is not set")); }
            if let Err(error) = config.save(path) { return CommandReport::failure(format!("{error:#}")); }
            let mut report = CommandReport::empty();
            report.success(format!("Removed config '{key}'"));
            report.data = Some(json!({"key": key, "removed": true}));
            report
        }
        other => CommandReport::failure(format!("unsupported config action '{other}'")),
    }
}

/// Execute a Bro environment action from validated language argument roles.
pub(crate) fn execute_env_invocation(
    action: &str,
    name: Option<&str>,
    raw_value: Option<&str>,
    config: &mut ConfigFile,
    path: &Path,
) -> CommandReport {
    let Some(name) = name else {
        if action == "list" {
            let mut report = CommandReport::empty();
            report.info(serde_json::to_string_pretty(&config.env).unwrap_or_else(|_| "{}".into()));
            report.data = Some(Value::Object(config.env.clone()));
            return report;
        }
        return CommandReport::failure("environment action requires a name");
    };
    match action {
        "set" => {
            let Some(raw_value) = raw_value else { return CommandReport::failure("env set requires a value"); };
            let value = parse_typed_value(raw_value);
            if let Err(error) = config.set_env(name, value.clone()).and_then(|_| config.save(path)) {
                return CommandReport::failure(format!("{error:#}"));
            }
            let mut report = CommandReport::empty();
            report.success(format!("Set bro env '{name}'"));
            report.data = Some(json!({"name": name, "value": value}));
            report
        }
        "get" => match config.get_env(name) {
            Some(value) => {
                let mut report = CommandReport::empty();
                report.info(format!("{name} = {value}"));
                report.data = Some(json!({"name": name, "value": value}));
                report
            }
            None => CommandReport::failure(crate::utils::diagnostics::format_message(&format!("bro env '{name}' is not set"))),
        },
        "unset" => {
            if !config.unset_env(name) { return CommandReport::failure(format!("bro env '{name}' is not set")); }
            if let Err(error) = config.save(path) { return CommandReport::failure(format!("{error:#}")); }
            let mut report = CommandReport::empty();
            report.success(format!("Removed bro env '{name}'"));
            report.data = Some(json!({"name": name, "removed": true}));
            report
        }
        other => CommandReport::failure(format!("unsupported env action '{other}'")),
    }
}

#[cfg(test)]
pub(crate) fn execute_pipeline(
    context: &AppContext,
    first: Commands,
    stages: Vec<PipelineStage>,
) -> anyhow::Result<CommandReport> {
    execute_pipeline_with_engine(context, first, stages, None)
}

#[cfg(test)]
pub(crate) fn execute_pipeline_with_engine(
    context: &AppContext,
    first: Commands,
    stages: Vec<PipelineStage>,
    supplied_engine: Option<Arc<dyn ExecutionEngine>>,
) -> anyhow::Result<CommandReport> {
    execute_pipeline_internal(context, first, None, stages, supplied_engine, "filesystem", None)
}

/// Execute a pipeline using the same host resource binding and validated
/// first-command invocation as ordinary command dispatch.
pub(crate) fn execute_pipeline_with_host(
    context: &AppContext,
    first: Commands,
    invocation: Option<&platform::language::CommandInvocation>,
    stages: Vec<PipelineStage>,
    supplied_engine: Option<Arc<dyn ExecutionEngine>>,
    binding: Arc<dyn crate::app::application::ResourceBinding>,
) -> anyhow::Result<CommandReport> {
    let provider_id = binding.provider_id().to_owned();
    execute_pipeline_internal(
        context,
        first,
        invocation,
        stages,
        supplied_engine,
        &provider_id,
        Some(binding),
    )
}

fn execute_pipeline_internal(
    context: &AppContext,
    first: Commands,
    invocation: Option<&platform::language::CommandInvocation>,
    stages: Vec<PipelineStage>,
    supplied_engine: Option<Arc<dyn ExecutionEngine>>,
    provider_id: &str,
    binding: Option<Arc<dyn crate::app::application::ResourceBinding>>,
) -> anyhow::Result<CommandReport> {
    validate_pipeline_plan(&first, &stages)?;
    let uses_default_engine = supplied_engine.is_none();

    // Provider ownership is a host decision, not a pipeline syntax decision.
    // Preflight every provider-backed stage against the binding-selected owner
    // before the first command can mutate resources.
    let engine: Arc<dyn ExecutionEngine> = if let Some(engine) = supplied_engine {
        engine
    } else {
        let filesystem = Arc::new(FilesystemProvider::new(context.clone_for_pipeline()));
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(filesystem)?;
        Arc::new(engine)
    };
    preflight_pipeline_stages(engine.as_ref(), &stages, provider_id)?;

    let mut application = if uses_default_engine {
        Application::new(context.clone_for_pipeline())
    } else {
        Application::with_execution_engine(context.clone_for_pipeline(), engine.clone())
    };
    if let Some(binding) = binding {
        application = application.with_resource_binding(binding);
    }
    let first_name = first.name().to_string();
    let current = if let Some(invocation) = invocation {
        application.execute_invocation(invocation, first)?
    } else {
        application.execute(first)?
    };
    let mut resources = resources_from_report(&current, &first_name)?;
    let has_provider_stages = stages.iter().any(|stage| matches!(
        stage,
        PipelineStage::CopyTo(_) | PipelineStage::MoveTo(_) | PipelineStage::Delete(_)
            | PipelineStage::Create(_, _) | PipelineStage::Write(_)
    ));
    if has_provider_stages && !resources.is_empty() {
        let owner = provider_for_pipeline_resources(&resources)?
            .context("pipeline command output has no provider owner")?;
        anyhow::ensure!(owner == provider_id,
            "pipeline first command selected provider '{}' but published resources owned by '{}'",
            provider_id, owner);
    }
    let mut final_output = current.output.clone();
    let mut reports: Vec<(String, CommandReport)> = Vec::with_capacity(stages.len() + 1);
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
        let report = execute_pipeline_stage(engine.as_ref(), uses_default_engine, &stage, &resources)?;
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

fn preflight_pipeline_stages(
    engine: &dyn ExecutionEngine,
    stages: &[PipelineStage],
    provider: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(!provider.trim().is_empty(), "pipeline resource provider cannot be empty");
    let mut plan = ExecutionPlan::new();
    for stage in stages {
        if let Some(request) = request_for_stage(stage, &[])? {
            plan.push(PlannedOperation { provider: provider.to_owned(), request });
        }
    }
    if !plan.steps.is_empty() {
        engine.preview(&plan)?;
    }
    Ok(())
}

fn provider_for_pipeline_resources(resources: &[ResourceDescriptor]) -> anyhow::Result<Option<&str>> {
    let mut provider: Option<&str> = None;
    for resource in resources {
        let owner = resource.provider.as_deref().with_context(|| {
            format!("pipeline resource '{}' has no provider owner", resource.id)
        })?;
        anyhow::ensure!(!owner.trim().is_empty(),
            "pipeline resource '{}' has an empty provider owner", resource.id);
        if let Some(selected) = provider {
            anyhow::ensure!(selected == owner,
                "pipeline mutation stages cannot operate on resources from multiple providers ('{}' and '{}'); use provider-specific selection or an explicit transfer operation",
                selected, owner);
        } else {
            provider = Some(owner);
        }
    }
    Ok(provider)
}

fn validate_stage_input(stage: &PipelineStage, resources: &[ResourceDescriptor]) -> anyhow::Result<()> {
    let expected = match stage {
        PipelineStage::Create(_, _) => Some("directory"),
        PipelineStage::Write(_) => Some("file"),
        PipelineStage::Delete(Some(kind)) => Some(kind.as_str()),
        _ => None,
    };
    if let Some(expected) = expected {
        if let Some(resource) = resources.iter().find(|resource| resource.kind.as_str() != expected) {
            bail!("{} stage requires {} input, but previous output contains {} ({})", stage.name(), expected, resource.kind.as_str(), resource.location.as_deref().unwrap_or(&resource.id));
        }
    }
    Ok(())
}

fn execute_pipeline_stage(
    engine: &dyn ExecutionEngine,
    use_cli_report_metadata: bool,
    stage: &PipelineStage,
    resources: &[ResourceDescriptor],
) -> anyhow::Result<CommandReport> {
    match stage {
        PipelineStage::Where(expression) => {
            let selected = resources.iter().filter(|resource| expression.matches(resource)).cloned().collect::<Vec<_>>();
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
                    SortField::Name => left.attributes.get("name").and_then(Value::as_str).unwrap_or(&left.id)
                        .cmp(right.attributes.get("name").and_then(Value::as_str).unwrap_or(&right.id)),
                    SortField::Path => left.location.as_deref().unwrap_or(&left.id)
                        .cmp(right.location.as_deref().unwrap_or(&right.id)),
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
        PipelineStage::CopyTo(_) | PipelineStage::MoveTo(_) | PipelineStage::Delete(_)
        | PipelineStage::Create(_, _) | PipelineStage::Write(_) => {
            let provider = provider_for_pipeline_resources(resources)?
                .context("provider-backed pipeline stage requires resources with an owner")?;
            let request = request_for_stage(stage, resources)?
                .context("expected a provider-backed pipeline stage")?;
            let mut plan = ExecutionPlan::new();
            plan.push(PlannedOperation { provider: provider.to_owned(), request });
            // Revalidate with live inputs immediately before execution. This
            // catches provider-specific constraints that empty-input preflight
            // cannot determine (for example resource kinds or destination rules).
            engine.preview(&plan)?;
            let results = engine.execute(&plan)?;
            anyhow::ensure!(results.len() == 1,
                "provider '{}' returned an unexpected number of execution results", provider);
            // The default adapter preserves the CLI report contract. A host
            // engine owns its metadata and is never forced through that schema.
            if use_cli_report_metadata {
                FilesystemProvider::report_from_execution(&results[0])
            } else {
                let mut report = CommandReport::empty();
                report.output = Some(crate::output::contract::CommandOutput::new(results[0].output.clone()));
                report.data = results[0].metadata.clone();
                Ok(report)
            }
        },
    }
}


pub(crate) fn selection_report(operation: &str, description: String, resources: Vec<ResourceDescriptor>) -> CommandReport {
    let mut report = CommandReport::empty();
    report.info(format!("{}: {} resource(s)", description, resources.len()));
    report.data = Some(json!({
        "operation": operation,
        "total": resources.len(),
        "filter": if operation == "where" { Some(description.clone()) } else { None },
        "selection": description,
        "items": resources.iter().map(|resource| json!({
            "id": resource.id,
            "kind": resource.kind.as_str(),
            "location": resource.location,
            "attributes": resource.attributes,
        })).collect::<Vec<_>>(),
    }));
    report.output = Some(crate::output::contract::CommandOutput::new(resources));
    report
}

pub(crate) fn resources_from_report(report: &CommandReport, command: &str) -> anyhow::Result<Vec<ResourceDescriptor>> {
    let output = report.output.as_ref().with_context(|| {
        format!("command '{command}' did not provide the required typed output contract")
    })?;
    output.validate().with_context(|| format!("invalid output from command '{command}'"))?;
    Ok(output.items.clone())
}

trait PipelineContextClone {
    fn clone_for_pipeline(&self) -> AppContext;
}
impl PipelineContextClone for AppContext {
    fn clone_for_pipeline(&self) -> AppContext {
        AppContext { cwd: self.cwd.clone(), config_path: self.config_path.clone(), config: self.config.clone(), env: self.env.clone(), verbose: self.verbose, quiet: self.quiet, force: self.force, recursive: self.recursive, yes: self.yes, json: self.json, dry_run: self.dry_run, excludes: self.excludes.clone(), exclude_defaults: self.exclude_defaults, ui: self.ui.clone() }
    }
}




#[cfg(test)]
mod invocation_adapter_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn pipeline_mutation_routes_to_the_owner_of_opaque_input_resources() -> anyhow::Result<()> {
        use platform::provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult};
        use std::sync::Mutex;

        struct RecordingEngine(Mutex<Vec<ExecutionPlan>>);
        impl ExecutionEngine for RecordingEngine {
            fn id(&self) -> &str { "test.pipeline-engine" }
            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview {
                    version: plan.version,
                    steps: plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionPlanStepPreview {
                        step_index,
                        provider: step.provider.clone(),
                        operation: step.request.kind,
                        inputs: step.request.inputs.clone(),
                        parameters: step.request.parameters.clone(),
                    }).collect(),
                })
            }
            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                self.0.lock().unwrap().push(plan.clone());
                Ok(vec![ExecutionStepResult {
                    step_index: 0,
                    provider: plan.steps[0].provider.clone(),
                    output: plan.steps[0].request.inputs.clone(),
                    payloads: vec![],
                    metadata: None,
                }])
            }
        }

        let engine = RecordingEngine(Mutex::new(Vec::new()));
        let resource = ResourceDescriptor::new(
            "tenant-a/records/42",
            "record",
            Some("db://tenant-a/records/42"),
        )?.with_provider("document-db");
        let resources = vec![resource.clone()];
        let stages = [PipelineStage::Delete(None)];

        // All provider-backed stages are preflighted against the owner of the
        // actual pipeline output, not against an assumed filesystem provider.
        preflight_pipeline_stages(&engine, &stages, "document-db")?;
        let report = execute_pipeline_stage(
            &engine,
            false,
            &stages[0],
            &resources,
        )?;
        assert_eq!(report.exit_code, 0);

        let plans = engine.0.lock().unwrap();
        assert_eq!(plans.len(), 1);
        for plan in plans.iter() {
            assert_eq!(plan.steps[0].provider, "document-db");
            assert_eq!(plan.steps[0].request.inputs[0].id, "tenant-a/records/42");
            assert_eq!(
                plan.steps[0].request.inputs[0].location.as_deref(),
                Some("db://tenant-a/records/42"),
            );
        }
        Ok(())
    }

    #[test]
    fn provider_mutation_rejects_mixed_provider_pipeline_outputs() -> anyhow::Result<()> {
        let first = ResourceDescriptor::new("one", "record", Some("db://one"))?
            .with_provider("document-db");
        let second = ResourceDescriptor::new("two", "record", Some("s3://two"))?
            .with_provider("object-store");
        let error = provider_for_pipeline_resources(&[first, second]).unwrap_err();
        assert!(format!("{error:#}").contains("multiple providers"));
        Ok(())
    }

    #[test]
    fn config_invocations_set_get_list_and_unset_persist_typed_values() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("bro.json");
        let mut config = ConfigFile::default();

        let set = execute_config_invocation("set", Some("recovery.retention_days"), Some("30"), &mut config, &path);
        assert_eq!(set.exit_code, 0);
        assert_eq!(config.get_setting("recovery.retention_days").and_then(Value::as_u64), Some(30));

        let get = execute_config_invocation("get", Some("recovery.retention_days"), None, &mut config, &path);
        assert_eq!(get.data.as_ref().unwrap()["value"], 30);

        let list = execute_config_invocation("list", None, None, &mut config, &path);
        assert_eq!(list.data.as_ref().unwrap()["recovery"]["retention_days"], 30);

        let persisted = ConfigFile::load(&path)?;
        assert_eq!(persisted.get_setting("recovery.retention_days").and_then(Value::as_u64), Some(30));

        let unset = execute_config_invocation("unset", Some("recovery.retention_days"), None, &mut config, &path);
        assert_eq!(unset.exit_code, 0);
        assert!(config.get_setting("recovery.retention_days").is_none());
        assert_eq!(ConfigFile::load(&path)?.get_setting("recovery.retention_days"), None);
        Ok(())
    }

    #[test]
    fn env_invocations_set_get_list_and_unset_persist_typed_values() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("bro.json");
        let mut config = ConfigFile::default();

        let set = execute_env_invocation("set", Some("APP_MODE"), Some("production"), &mut config, &path);
        assert_eq!(set.exit_code, 0);
        assert_eq!(config.get_env("APP_MODE").and_then(Value::as_str), Some("production"));

        let get = execute_env_invocation("get", Some("APP_MODE"), None, &mut config, &path);
        assert_eq!(get.data.as_ref().unwrap()["value"], "production");

        let list = execute_env_invocation("list", None, None, &mut config, &path);
        assert_eq!(list.data.as_ref().unwrap()["APP_MODE"], "production");

        let persisted = ConfigFile::load(&path)?;
        assert_eq!(persisted.get_env("APP_MODE").and_then(Value::as_str), Some("production"));

        let unset = execute_env_invocation("unset", Some("APP_MODE"), None, &mut config, &path);
        assert_eq!(unset.exit_code, 0);
        assert!(config.get_env("APP_MODE").is_none());
        assert_eq!(ConfigFile::load(&path)?.get_env("APP_MODE"), None);
        Ok(())
    }

    #[test]
    fn invocation_adapters_reject_missing_values_and_unknown_actions() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("bro.json");
        let mut config = ConfigFile::default();
        assert_ne!(execute_config_invocation("set", Some("key"), None, &mut config, &path).exit_code, 0);
        assert_ne!(execute_config_invocation("unknown", None, None, &mut config, &path).exit_code, 0);
        assert_ne!(execute_env_invocation("set", Some("NAME"), None, &mut config, &path).exit_code, 0);
        assert_ne!(execute_env_invocation("unknown", None, None, &mut config, &path).exit_code, 0);
    }
}
