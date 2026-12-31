use platform::resource::{
    COMMAND_OUTPUT_SCHEMA_VERSION, CommandOutput, ResourceDescriptor, ResourceKind,
};

#[test]
fn external_consumers_can_construct_provider_neutral_resources() -> anyhow::Result<()> {
    let resource = ResourceDescriptor::new(
        "jobs/critical/42",
        "background_job",
        Some("queue://critical/jobs/42"),
    )?
    .with_provider("queue")
    .with_attribute("status", "running")
    .with_attribute("attempt", 3);

    let output = CommandOutput::new([resource.clone()]);
    output.validate()?;

    assert_eq!(output.schema_version, COMMAND_OUTPUT_SCHEMA_VERSION);
    assert_eq!(output.items, vec![resource]);
    assert_eq!(output.items[0].provider.as_deref(), Some("queue"));
    assert_eq!(output.items[0].location.as_deref(), Some("queue://critical/jobs/42"));
    assert_eq!(output.items[0].attributes["attempt"], 3);
    Ok(())
}

#[test]
fn resource_kinds_are_extensible_and_validated() -> anyhow::Result<()> {
    let kind = ResourceKind::new("cloud_instance")?;
    assert_eq!(kind.as_str(), "cloud_instance");
    assert!(ResourceKind::new("  ").is_err());
    Ok(())
}

#[test]
fn serialized_output_round_trips_through_the_public_contract() -> anyhow::Result<()> {
    let output = CommandOutput::new([
        ResourceDescriptor::new("object-1", "object", Some("store://bucket/object-1"))?
            .with_provider("object-store"),
    ]);
    let encoded = serde_json::to_string(&output)?;
    let decoded: CommandOutput = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, output);
    Ok(())
}

#[test]
fn public_diagnostics_can_be_used_without_cli_or_terminal_state() {
    let message = platform::diagnostics::format_message("destination already exists");
    assert!(message.contains("Choose a different destination"));
}

#[test]
fn public_source_parser_returns_stable_spans_and_diagnostics() {
    let source = "find file src/ where type = file and take 5";
    let document = platform::language::parse(source);
    assert_eq!(document.stages.len(), 3);
    assert_eq!(document.stages[0].command, "find");
    assert_eq!(document.stages[1].command, "where");
    assert_eq!(document.stages[2].command, "take");
    assert!(document.diagnostics.is_empty());
    assert_eq!(
        &source[document.stages[2].range.start..document.stages[2].range.end],
        "take 5"
    );
}

#[test]
fn public_source_parser_handles_incomplete_editor_input() {
    let document = platform::language::parse("write file \"unfinished");
    assert!(document.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "LEX_UNTERMINATED_STRING"
    }));
    assert!(!document.stages.is_empty());
}

#[test]
fn public_provider_api_preflights_before_executing_any_step() -> anyhow::Result<()> {
    use platform::provider::{
        ExecutionPlan, OperationKind, OperationRequest, PlannedOperation,
        ProviderCapabilities, ProviderRegistry, ResourceProvider,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct TestProvider(Arc<AtomicUsize>);
    impl ResourceProvider for TestProvider {
        fn id(&self) -> &str { "memory" }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::new([OperationKind::Read])
        }
        fn execute(
            &self,
            operation: &PlannedOperation,
        ) -> anyhow::Result<Vec<ResourceDescriptor>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(operation.request.inputs.clone())
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let provider: Arc<dyn ResourceProvider> = Arc::new(TestProvider(calls.clone()));
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: "memory".to_owned(),
        request: OperationRequest::new(OperationKind::Read),
    });
    plan.push(PlannedOperation {
        provider: "memory".to_owned(),
        request: OperationRequest::new(OperationKind::Delete),
    });
    let mut providers = ProviderRegistry::new();
    providers.register(provider)?;

    assert!(providers.execute(&plan).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn language_service_exposes_completion_replacement_ranges_and_hover() {
    let service = platform::language::LanguageService;
    let source = "where type = fi";
    let completion = service.complete(source, source.len());
    let file = completion.iter().find(|item| item.label == "file").unwrap();
    assert_eq!(file.replace_range, platform::language::TextRange::new(13, 15));

    let hover_source = "where location contains queue://jobs";
    let hover = service.hover(hover_source, 7).unwrap();
    assert!(hover.contents.contains("opaque provider-owned location"));
}

#[test]
fn language_service_analysis_accepts_partial_source() {
    let service = platform::language::LanguageService;
    let document = service.analyze("find file src/ and");
    assert!(document.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "PARSE_TRAILING_PIPELINE_SEPARATOR"
    }));
}

#[test]
fn public_provider_registry_executes_validated_steps_and_rejects_foreign_output() -> anyhow::Result<()> {
    use platform::provider::{
        ExecutionPlan, OperationKind, OperationRequest, PlannedOperation,
        ProviderCapabilities, ProviderRegistry, ResourceProvider,
    };
    use std::sync::Arc;

    struct Provider;
    impl ResourceProvider for Provider {
        fn id(&self) -> &str { "memory" }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::new([OperationKind::Read])
        }
        fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            Ok(vec![ResourceDescriptor::new("item/1", "item", Some("memory://item/1"))?
                .with_provider("foreign")])
        }
    }

    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(Provider))?;
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: "memory".to_owned(),
        request: OperationRequest::new(OperationKind::Read),
    });
    let error = registry.execute(&plan).unwrap_err();
    assert!(error.to_string().contains("owned by provider"));
    Ok(())
}

#[test]
fn public_provider_api_exposes_opaque_resource_payloads() -> anyhow::Result<()> {
    use platform::provider::{
        ExecutionPlan, OperationKind, OperationRequest, PlannedOperation,
        ProviderCapabilities, ProviderExecutionOutput, ProviderRegistry,
        ResourcePayload, ResourceProvider,
    };
    use std::sync::Arc;

    struct BlobProvider;
    impl ResourceProvider for BlobProvider {
        fn id(&self) -> &str { "blob" }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::new([OperationKind::Read])
        }
        fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            Ok(operation.request.inputs.clone())
        }
        fn execute_with_data(
            &self,
            operation: &PlannedOperation,
        ) -> anyhow::Result<ProviderExecutionOutput> {
            Ok(ProviderExecutionOutput {
                resources: operation.request.inputs.clone(),
                payloads: vec![
                    ResourcePayload::new("objects/1", vec![0, 255, 10])?
                        .with_media_type("application/octet-stream")?,
                ],
                metadata: None,
            })
        }
    }

    let resource = ResourceDescriptor::new("objects/1", "blob", Some("blob://objects/1"))?
        .with_provider("blob");
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(BlobProvider))?;
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: "blob".to_owned(),
        request: OperationRequest::new(OperationKind::Read).with_inputs([resource]),
    });

    let results = registry.execute(&plan)?;
    assert_eq!(results[0].payloads[0].bytes, vec![0, 255, 10]);
    assert_eq!(results[0].payloads[0].media_type.as_deref(), Some("application/octet-stream"));
    let encoded = serde_json::to_value(&results[0].payloads)?;
    assert_eq!(encoded[0]["bytes"], serde_json::json!([0, 255, 10]));
    Ok(())
}

#[test]
fn resource_validation_rejects_empty_mutated_locations() -> anyhow::Result<()> {
    let mut resource = ResourceDescriptor::new("item/1", "item", Some("memory://item/1"))?;
    resource.location = Some("  ".to_owned());
    assert!(resource.validate().is_err());
    Ok(())
}

#[test]
fn public_memory_provider_runs_resource_operations_through_the_registry() -> anyhow::Result<()> {
    use platform::provider::{
        memory::MemoryProvider, plan_operation, ExecutionPlan, OperationKind, OperationRequest,
        ProviderRegistry,
    };
    use std::sync::Arc;

    let provider = Arc::new(MemoryProvider::new());
    let mut registry = ProviderRegistry::new();
    registry.register(provider.clone())?;

    let descriptor = ResourceDescriptor::new(
        "tasks/42", "task", Some("memory://tasks/42"),
    )?.with_attribute("status", "queued");
    let create = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Create)
        .with_parameter("resource", serde_json::to_value(&descriptor)?))?;
    let mut plan = ExecutionPlan::new();
    plan.push(create);
    let created = registry.execute(&plan)?;
    assert_eq!(created[0].output[0].provider.as_deref(), Some("memory"));

    let write = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Write)
        .with_inputs(created[0].output.clone())
        .with_parameter("attributes", serde_json::json!({"status":"running"})))?;
    let mut plan = ExecutionPlan::new();
    plan.push(write);
    let updated = registry.execute(&plan)?;
    assert_eq!(updated[0].output[0].attributes["status"], "running");

    let discover = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Discover))?;
    let mut plan = ExecutionPlan::new();
    plan.push(discover);
    let discovered = registry.execute(&plan)?;
    assert_eq!(discovered[0].output.len(), 1);
    assert_eq!(discovered[0].output[0].id, "tasks/42");
    Ok(())
}

#[test]
fn public_language_service_exposes_semantic_diagnostics_and_provider_completions() {
    use platform::language::{CompletionContext, LanguageService};

    let service = LanguageService;
    let invalid = service.analyze("find file . where colour = blue");
    assert!(invalid.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "SEM_UNKNOWN_WHERE_FIELD"
    }));

    let context = CompletionContext {
        resource_kinds: vec!["database_row".to_owned()],
        attribute_names: vec!["status".to_owned()],
        attribute_values: std::collections::BTreeMap::from([
            ("status".to_owned(), vec!["running".to_owned()]),
        ]),
    };
    let source = "find resource . where attribute.status = run";
    let completions = service.complete_with_context(source, source.len(), &context);
    assert!(completions.iter().any(|item| item.label == "running"));

    let source = "find resource . where type = data";
    let completions = service.complete_with_context(source, source.len(), &context);
    assert!(completions.iter().any(|item| item.label == "database_row"));
}

#[test]
fn public_language_service_converts_utf8_source_positions_safely() {
    let source = "first\\nrépertoire\\nlast";
    let offset = source.find("last").unwrap() + 2;
    let (line, column) = platform::language::line_column(source, offset);
    assert_eq!(platform::language::offset_at_line_column(source, line, column), offset);
}

#[test]
fn external_hosts_can_replace_the_execution_engine_without_implementing_providers() -> anyhow::Result<()> {
    use platform::execution::ExecutionEngine;
    use platform::provider::{
        ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult,
        OperationKind, OperationRequest, PlannedOperation,
    };

    struct HostEngine;

    impl ExecutionEngine for HostEngine {
        fn id(&self) -> &str { "host.custom-engine" }

        fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
            plan.validate()?;
            Ok(ExecutionPlanPreview {
                version: plan.version,
                steps: plan.steps.iter().enumerate().map(|(index, step)| {
                    ExecutionPlanStepPreview {
                        step_index: index,
                        provider: step.provider.clone(),
                        operation: step.request.kind,
                        inputs: step.request.inputs.clone(),
                        parameters: step.request.parameters.clone(),
                        idempotency_key: step.request.idempotency_key.clone(),
                    }
                }).collect(),
            })
        }

        fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
            self.preview(plan)?;
            Ok(plan.steps.iter().enumerate().map(|(index, step)| ExecutionStepResult {
                step_index: index,
                provider: step.provider.clone(),
                output: step.request.inputs.clone(),
                payloads: Vec::new(),
                metadata: Some(serde_json::json!({"engine": self.id()})),
            }).collect())
        }
    }

    let resource = ResourceDescriptor::new("records/1", "record", Some("host://records/1"))?
        .with_provider("host-store");
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: "host-store".into(),
        request: OperationRequest::new(OperationKind::Discover).with_inputs([resource.clone()]),
    });

    let engine = HostEngine;
    assert_eq!(engine.id(), "host.custom-engine");
    let preview = engine.preview(&plan)?;
    assert_eq!(preview.steps[0].provider, "host-store");
    let results = engine.execute(&plan)?;
    assert_eq!(results[0].output, vec![resource]);
    assert_eq!(results[0].metadata.as_ref().unwrap()["engine"], "host.custom-engine");
    Ok(())
}

#[test]
fn built_in_provider_execution_engine_is_an_optional_engine_implementation() -> anyhow::Result<()> {
    use platform::execution::{ExecutionEngine, ProviderExecutionEngine};
    use platform::provider::{ExecutionPlan, OperationKind, OperationRequest, PlannedOperation, ProviderCapabilities, ResourceProvider};

    struct EmptyProvider;
    impl ResourceProvider for EmptyProvider {
        fn id(&self) -> &str { "empty" }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::new([OperationKind::Discover])
        }
        fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            Ok(Vec::new())
        }
    }

    let mut engine = ProviderExecutionEngine::empty();
    engine.register_provider(std::sync::Arc::new(EmptyProvider))?;
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: "empty".into(),
        request: OperationRequest::new(OperationKind::Discover),
    });
    assert_eq!(engine.id(), "bro.provider-engine");
    assert_eq!(engine.preview(&plan)?.steps.len(), 1);
    assert!(engine.execute(&plan)?[0].output.is_empty());
    Ok(())
}
