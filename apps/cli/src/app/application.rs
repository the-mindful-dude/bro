use crate::cli::{command::Commands, list::ListManager, restore::RestoreManager, recover::RecoverManager};
use crate::output::report::CommandReport;
use crate::utils::diagnostics::format_message;
use crate::cli::filesystem_provider::FilesystemProvider;
use platform::provider::{ExecutionPlan, OperationKind, OperationRequest, PlannedOperation};
use anyhow::Context;
use platform::execution::{ExecutionEngine, ProviderExecutionEngine};
use std::sync::Arc;
use super::context::AppContext;
use crate::language::PipelineStage;
use platform::language::CommandInvocation;
use std::collections::HashMap;
use std::sync::Mutex;
use crate::config::ConfigFile;

/// Host-provided semantic command adapter. Adapters receive validated language
/// invocations; they never need to parse terminal tokens or depend on Clap.
/// Host-owned mapping from language resource identifiers to provider resources.
///
/// This is deliberately separate from language syntax and execution engines:
/// a host decides how opaque user locators are resolved and which provider owns
/// them. Implementations may target filesystems, databases, object stores, or
/// application-specific resource namespaces.
pub trait ResourceBinding: Send + Sync {
    fn provider_id(&self) -> &str;
    fn resolve_locator(&self, context: &AppContext, locator: &str) -> anyhow::Result<String>;

    fn describe(
        &self,
        context: &AppContext,
        locator: &str,
        kind: &str,
    ) -> anyhow::Result<platform::resource::ResourceDescriptor> {
        let location = self.resolve_locator(context, locator)?;
        platform::resource::ResourceDescriptor::new(locator, kind, Some(location))
            .map(|resource| resource.with_provider(self.provider_id()))
    }
}

struct FilesystemResourceBinding;
impl ResourceBinding for FilesystemResourceBinding {
    fn provider_id(&self) -> &str { "filesystem" }
    fn resolve_locator(&self, context: &AppContext, locator: &str) -> anyhow::Result<String> {
        Ok(context.resolve_path(locator).to_string_lossy().into_owned())
    }
}

pub type CommandInvocationHandler =
    dyn Fn(&AppContext, &CommandInvocation) -> anyhow::Result<CommandReport> + Send + Sync;
type BuiltinCommandHandler = fn(&Application, &CommandInvocation) -> anyhow::Result<CommandReport>;

pub struct Application {
    context: AppContext,
    engine: Option<Arc<dyn ExecutionEngine>>,
    invocation_adapters: HashMap<String, Arc<CommandInvocationHandler>>,
    builtin_invocation_adapters: HashMap<String, Arc<CommandInvocationHandler>>,
    builtin_adapters: HashMap<String, BuiltinCommandHandler>,
    resource_binding: Arc<dyn ResourceBinding>,
}
impl Application {
    pub fn new(context: AppContext) -> Self {
        Self::build(context, None)
    }

    fn build(context: AppContext, engine: Option<Arc<dyn ExecutionEngine>>) -> Self {
        let config_store = Arc::new(Mutex::new(context.config.clone()));
        Self {
            context,
            engine,
            invocation_adapters: HashMap::new(),
            builtin_invocation_adapters: builtin_invocation_adapters(config_store),
            builtin_adapters: builtin_command_adapters(),
            resource_binding: Arc::new(FilesystemResourceBinding),
        }
    }

    /// Construct the CLI application with a host-supplied execution engine.
    /// The default constructor selects Bro's provider-backed filesystem engine.
    pub fn with_execution_engine(
        context: AppContext,
        engine: Arc<dyn ExecutionEngine>,
    ) -> Self {
        Self::build(context, Some(engine))
    }
    /// Replace the CLI's default filesystem locator policy with a host-owned
    /// resource binding. The binding selects the provider and resolves opaque
    /// command locators; the execution engine remains independently replaceable.
    #[allow(dead_code)] // Public host extension seam; the CLI binary does not register external hosts.
    pub fn with_resource_binding(mut self, binding: Arc<dyn ResourceBinding>) -> Self {
        self.resource_binding = binding;
        self
    }

    /// Register or replace a command implementation for this application host.
    ///
    /// The handler receives only a validated invocation and application context.
    /// This is the CLI-level extension seam for replacing command behavior
    /// without changing Bro's language grammar or provider execution contracts.
    #[allow(dead_code)] // Public host extension seam; the CLI binary does not register external hosts.
    pub fn with_command_adapter(
        mut self,
        command: impl Into<String>,
        handler: impl Fn(&AppContext, &CommandInvocation) -> anyhow::Result<CommandReport>
            + Send + Sync + 'static,
    ) -> Self {
        self.invocation_adapters
            .insert(command.into(), Arc::new(handler));
        self
    }

    pub(crate) fn execute_pipeline(
        &self,
        first: Commands,
        invocation: Option<&CommandInvocation>,
        stages: Vec<PipelineStage>,
    ) -> anyhow::Result<CommandReport> {
        crate::cli::execution::execute_pipeline_with_host(
            &self.context,
            first,
            invocation,
            stages,
            self.engine.clone(),
            self.resource_binding.clone(),
        )
    }

    /// Execute a language-validated invocation through a registered adapter.
    /// Host adapters override built-ins; the legacy Clap path is only a final
    /// compatibility fallback for commands without a semantic adapter.
    pub(crate) fn execute_invocation(
        &self,
        invocation: &CommandInvocation,
        legacy: Commands,
    ) -> anyhow::Result<CommandReport> {
        if let Some(adapter) = self.invocation_adapters.get(&invocation.canonical_command) {
            return adapter(&self.context, invocation);
        }
        if let Some(adapter) = self.builtin_invocation_adapters.get(&invocation.canonical_command) {
            return adapter(&self.context, invocation);
        }
        if let Some(adapter) = self.builtin_adapters.get(&invocation.canonical_command) {
            return adapter(self, invocation);
        }
        self.execute(legacy)
    }

    fn execute_create(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let arguments = invocation_arguments(invocation);
        anyhow::ensure!(!arguments.is_empty(), "provide at least one path to create");
        let targets = arguments.iter()
            .map(|path| self.resource_binding.resolve_locator(&self.context, path))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut request = OperationRequest::new(OperationKind::Create)
            .with_parameter("targets", serde_json::json!(targets));
        if let Some(kind) = invocation_option(invocation, "kind") {
            request = request.with_parameter("kind", kind);
        }
        self.execute_provider(request)
    }

    fn execute_copy_move(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        // The language schema assigns source/destination roles. With --to
        // present, every positional is a source; otherwise the final
        // positional is the destination.
        let destination = invocation_option(invocation, "to").or_else(|| {
            invocation.arguments.iter()
                .find(|argument| argument.name == "destination")
                .map(|argument| argument.value.as_str())
        }).context("copy/move requires a destination path or --to/-t")?;
        let sources = invocation.arguments.iter()
            .filter(|argument| argument.name == "source")
            .map(|argument| argument.value.as_str())
            .collect::<Vec<_>>();
        anyhow::ensure!(!sources.is_empty(), "provide at least one source path");
        let kind = invocation_option(invocation, "kind").unwrap_or("resource");
        let inputs = sources.iter()
            .map(|source| self.resource_binding.describe(&self.context, source, kind))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let operation = if invocation.canonical_command == "copy" {
            OperationKind::Copy
        } else {
            OperationKind::Move
        };
        let mut request = OperationRequest::new(operation).with_inputs(inputs)
            .with_parameter(
                "destination",
                self.resource_binding.resolve_locator(&self.context, destination)?,
            );
        if let Some(kind) = invocation_option(invocation, "kind") {
            request = request.with_parameter("kind", kind);
        }
        self.execute_provider(request)
    }

    fn execute_delete(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let arguments = invocation_arguments(invocation);
        anyhow::ensure!(!arguments.is_empty(), "provide at least one path to delete");
        let kind = invocation_option(invocation, "kind").unwrap_or("resource");
        let inputs = arguments.iter()
            .map(|input| self.resource_binding.describe(&self.context, input, kind))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut request = OperationRequest::new(OperationKind::Delete).with_inputs(inputs)
            .with_parameter(
                "permanent",
                invocation.options.iter().any(|option| option.name == "permanent"),
            );
        if let Some(kind) = invocation_option(invocation, "kind") {
            request = request.with_parameter("kind", kind);
        }
        self.execute_provider(request)
    }

    fn execute_write(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let content = invocation_option(invocation, "content")
            .context("write requires --content/-c")?;
        let inputs = invocation_arguments(invocation).iter()
            .map(|input| self.resource_binding.describe(&self.context, input, "file"))
            .collect::<anyhow::Result<Vec<_>>>()?;
        anyhow::ensure!(!inputs.is_empty(), "provide at least one file path to write");
        let request = OperationRequest::new(OperationKind::Write).with_inputs(inputs)
            .with_parameter("content", content);
        self.execute_provider(request)
    }

    fn execute_find(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let query = invocation.arguments.iter()
            .find(|argument| argument.name == "query")
            .map(|argument| argument.value.as_str());
        let search_from = invocation.arguments.iter()
            .find(|argument| argument.name == "search-from")
            .map(|argument| argument.value.as_str())
            .unwrap_or(".");
        if query == Some("") {
            anyhow::bail!("search query cannot be empty");
        }
        let request = OperationRequest::new(OperationKind::Search)
            .with_parameter(
                "root",
                self.resource_binding.resolve_locator(&self.context, search_from)?,
            )
            .with_parameter(
                "query",
                query.map(serde_json::Value::from).unwrap_or(serde_json::Value::Null),
            )
            .with_parameter(
                "case_insensitive",
                invocation.options.iter().any(|option| option.name == "auto"),
            );
        let request = if let Some(kind) = invocation_option(invocation, "kind") {
            request.with_parameter("kind", kind)
        } else {
            request
        };
        self.execute_provider(request)
    }

    fn execute_list(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let root = invocation.arguments.iter()
            .find(|argument| argument.name == "path")
            .map(|argument| argument.value.as_str())
            .unwrap_or(".");
        let mut request = OperationRequest::new(OperationKind::Discover)
            .with_parameter(
                "root",
                self.resource_binding.resolve_locator(&self.context, root)?,
            )
            .with_parameter("recursive", self.context.recursive);
        if let Some(kind) = invocation_option(invocation, "kind") {
            request = request.with_parameter("kind", kind);
        }
        let report = self.execute_provider(request)?;
        let listing = crate::cli::list::ListArgs::from_invocation(invocation)?;
        crate::cli::list::ListManager::from_provider_report(&self.context, listing, report)
    }

    fn execute_recover(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let action = invocation.arguments.iter()
            .find(|argument| argument.name == "action")
            .map(|argument| argument.value.as_str())
            .context("recover requires an action")?;
        let path = invocation.arguments.iter()
            .find(|argument| argument.name == "path")
            .map(|argument| argument.value.as_str());
        let options = invocation.options.iter()
            .map(|option| (option.name.clone(), option.value.clone()))
            .collect::<Vec<_>>();
        RecoverManager.execute_invocation(&self.context, action, path, &options)
    }

    fn execute_restore(&self, invocation: &CommandInvocation) -> anyhow::Result<CommandReport> {
        let recovery_path = invocation.arguments.iter()
            .find(|argument| argument.name == "recovery-path")
            .map(|argument| std::path::PathBuf::from(&argument.value))
            .context("restore requires a recovery path")?;
        let destination = invocation.arguments.iter()
            .find(|argument| argument.name == "destination")
            .map(|argument| std::path::PathBuf::from(&argument.value));
        RestoreManager.execute(&self.context, crate::cli::restore::RestoreArgs {
            recovery_path,
            destination,
        })
    }

    pub fn execute(&self, command: Commands) -> anyhow::Result<CommandReport> {
        match command {
            Commands::Create(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Copy(args) => self.execute_provider(args.into_provider_request(&self.context)?),

            Commands::Delete(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Restore(args) => RestoreManager.execute(&self.context, args),
            Commands::Recover(args) => RecoverManager.execute(&self.context, args),
            Commands::Move(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Find(args) => self.execute_provider(args.provider_request(&self.context)?),
            Commands::List(args) => {
                let request = args.provider_request(&self.context)?;
                let report = self.execute_provider(request)?;
                ListManager::from_provider_report(&self.context, args, report)
            },
            Commands::Write(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Config(_) | Commands::Env(_) => Ok(CommandReport::failure("config and env commands are handled by the CLI configuration layer")),
            Commands::Completions => Ok(CommandReport::failure("completions are handled by the CLI completion layer")),
        }
    }

    /// Execute a provider operation through the selected host execution engine.
    fn execute_provider(&self, request: OperationRequest) -> anyhow::Result<CommandReport> {
        let uses_default_engine = self.engine.is_none();
        let engine: Arc<dyn ExecutionEngine> = if let Some(engine) = &self.engine {
            engine.clone()
        } else {
            let filesystem = Arc::new(FilesystemProvider::new(clone_context(&self.context)));
            let mut engine = ProviderExecutionEngine::empty();
            engine.register_provider(filesystem)?;
            Arc::new(engine)
        };
        let provider = request.inputs.first()
            .and_then(|resource| resource.provider.as_deref())
            .unwrap_or_else(|| self.resource_binding.provider_id());
        anyhow::ensure!(!provider.trim().is_empty(), "resource binding selected an empty provider identifier");
        anyhow::ensure!(request.inputs.iter().all(|resource| resource.provider.as_deref() == Some(provider)),
            "one operation cannot span multiple resource providers; split the operation into provider-specific steps");
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: provider.to_owned(), request });
        if let Err(error) = engine.preview(&plan) {
            return Ok(CommandReport::failure(format_message(&format!("{error:#}"))));
        }
        let results = match engine.execute(&plan) {
            Ok(results) => results,
            Err(error) => return Ok(CommandReport::failure(format_message(&format!("{error:#}")))),
        };
        anyhow::ensure!(results.len() == 1,
            "execution engine '{}' returned {} results for a one-step plan",
            engine.id(), results.len());
        if uses_default_engine && results[0].metadata.is_some() {
            return FilesystemProvider::report_from_execution(&results[0]);
        }
        let mut report = CommandReport::empty();
        report.output = Some(crate::output::contract::CommandOutput::new(results[0].output.clone()));
        report.data = results[0].metadata.clone();
        Ok(report)
    }
}


fn invocation_role<'a>(invocation: &'a CommandInvocation, role: &str) -> Option<&'a str> {
    invocation.arguments.iter().find(|argument| argument.name == role)
        .map(|argument| argument.value.as_str())
}

fn builtin_invocation_adapters(
    config: Arc<Mutex<ConfigFile>>,
) -> HashMap<String, Arc<CommandInvocationHandler>> {
    let config_handler = {
        let config = config.clone();
        Arc::new(move |context: &AppContext, invocation: &CommandInvocation| {
            let Some(path) = context.config_path.as_deref() else {
                return Ok(CommandReport::failure("configuration persistence path is unavailable"));
            };
            let mut state = config.lock()
                .map_err(|_| anyhow::anyhow!("configuration state lock is poisoned"))?;
            Ok(crate::cli::execution::execute_config_invocation(
                invocation_role(invocation, "action").unwrap_or_default(),
                invocation_role(invocation, "key"),
                invocation_role(invocation, "value"),
                &mut state,
                path,
            ))
        }) as Arc<CommandInvocationHandler>
    };
    let env_handler = Arc::new(move |context: &AppContext, invocation: &CommandInvocation| {
        let Some(path) = context.config_path.as_deref() else {
            return Ok(CommandReport::failure("configuration persistence path is unavailable"));
        };
        let mut state = config.lock()
            .map_err(|_| anyhow::anyhow!("configuration state lock is poisoned"))?;
        Ok(crate::cli::execution::execute_env_invocation(
            invocation_role(invocation, "action").unwrap_or_default(),
            invocation_role(invocation, "name"),
            invocation_role(invocation, "value"),
            &mut state,
            path,
        ))
    }) as Arc<CommandInvocationHandler>;
    [
        ("config".to_owned(), config_handler),
        ("env".to_owned(), env_handler),
    ].into_iter().collect()
}

fn builtin_command_adapters() -> HashMap<String, BuiltinCommandHandler> {
    [
        ("create", Application::execute_create as BuiltinCommandHandler),
        ("copy", Application::execute_copy_move as BuiltinCommandHandler),
        ("move", Application::execute_copy_move as BuiltinCommandHandler),
        ("delete", Application::execute_delete as BuiltinCommandHandler),
        ("write", Application::execute_write as BuiltinCommandHandler),
        ("find", Application::execute_find as BuiltinCommandHandler),
        ("list", Application::execute_list as BuiltinCommandHandler),
        ("recover", Application::execute_recover as BuiltinCommandHandler),
        ("restore", Application::execute_restore as BuiltinCommandHandler),
    ]
    .into_iter()
    .map(|(command, handler)| (command.to_owned(), handler))
    .collect()
}

fn invocation_arguments(invocation: &CommandInvocation) -> Vec<&str> {
    invocation.arguments.iter()
        .map(|argument| argument.value.as_str())
        .collect()
}

fn invocation_option<'a>(invocation: &'a CommandInvocation, name: &str) -> Option<&'a str> {
    invocation.options.iter()
        .find(|option| option.name == name)
        .and_then(|option| option.value.as_deref())
}

fn clone_context(context: &AppContext) -> AppContext {
    AppContext {
        cwd: context.cwd.clone(),
        config_path: context.config_path.clone(),
        config: context.config.clone(),
        env: context.env.clone(),
        verbose: context.verbose,
        quiet: context.quiet,
        force: context.force,
        recursive: context.recursive,
        yes: context.yes,
        json: context.json,
        dry_run: context.dry_run,
        excludes: context.excludes.clone(),
        exclude_defaults: context.exclude_defaults,
        ui: context.ui.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::command::{Cli, Commands};
    use crate::utils::ui::Ui;
    use clap::Parser;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::tempdir;

    fn context(cwd: PathBuf, force: bool, dry_run: bool) -> AppContext {
        AppContext {
            cwd, config_path: None, config: crate::config::ConfigFile::default(),
            env: Default::default(), verbose: false, quiet: true, force,
            recursive: false, yes: true, json: true, dry_run,
            excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false),
        }
    }

    #[test]
    fn host_resource_binding_routes_opaque_locators_to_non_filesystem_provider() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};
        use platform::provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult};
        use std::sync::Mutex;

        struct Binding;
        impl ResourceBinding for Binding {
            fn provider_id(&self) -> &str { "object-store" }
            fn resolve_locator(&self, _context: &AppContext, locator: &str) -> anyhow::Result<String> {
                Ok(format!("s3://tenant/{locator}"))
            }
        }
        struct Engine(Arc<Mutex<Vec<ExecutionPlan>>>);
        impl ExecutionEngine for Engine {
            fn id(&self) -> &str { "test.object-store" }
            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview { version: plan.version, steps: plan.steps.iter().enumerate().map(|(i, step)| ExecutionPlanStepPreview {
                    step_index: i, provider: step.provider.clone(), operation: step.request.kind,
                    inputs: step.request.inputs.clone(), parameters: step.request.parameters.clone(),
                }).collect() })
            }
            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                self.0.lock().unwrap().push(plan.clone());
                Ok(vec![ExecutionStepResult { step_index: 0, provider: plan.steps[0].provider.clone(),
                    output: plan.steps[0].request.inputs.clone(), payloads: vec![], metadata: None }])
            }
        }
        let temp = tempdir()?;
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = Application::with_execution_engine(
            context(temp.path().to_path_buf(), false, false),
            Arc::new(Engine(captured.clone())),
        ).with_resource_binding(Arc::new(Binding));
        let tokens = ["copy", "reports/annual.csv", "archive/"].map(str::to_owned);
        let invocation = parse_command_tokens(&tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let legacy = Cli::try_parse_from(["bro", "copy", "reports/annual.csv", "archive/"])?.command;
        let report = app.execute_invocation(&invocation, legacy)?;
        assert_eq!(report.exit_code, 0);
        let plans = captured.lock().unwrap();
        let step = &plans[0].steps[0];
        assert_eq!(step.provider, "object-store");
        assert_eq!(step.request.inputs[0].id, "reports/annual.csv");
        assert_eq!(step.request.inputs[0].location.as_deref(), Some("s3://tenant/reports/annual.csv"));
        assert_eq!(step.request.inputs[0].provider.as_deref(), Some("object-store"));
        assert_eq!(step.request.parameters["destination"], "s3://tenant/archive/");
        assert!(!temp.path().join("reports/annual.csv").exists());
        Ok(())
    }

    #[test]
    fn pipeline_uses_host_binding_for_first_invocation_and_provider_owned_stages() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};
        use platform::provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult};
        use std::sync::Mutex;

        struct Binding;
        impl ResourceBinding for Binding {
            fn provider_id(&self) -> &str { "object-store" }
            fn resolve_locator(&self, _context: &AppContext, locator: &str) -> anyhow::Result<String> {
                Ok(format!("s3://tenant/{locator}"))
            }
        }
        struct Engine(Arc<Mutex<Vec<ExecutionPlan>>>);
        impl ExecutionEngine for Engine {
            fn id(&self) -> &str { "test.pipeline-object-store" }
            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview {
                    version: plan.version,
                    steps: plan.steps.iter().enumerate().map(|(index, step)| ExecutionPlanStepPreview {
                        step_index: index,
                        provider: step.provider.clone(),
                        operation: step.request.kind,
                        inputs: step.request.inputs.clone(),
                        parameters: step.request.parameters.clone(),
                    }).collect(),
                })
            }
            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                self.0.lock().unwrap().push(plan.clone());
                let mut results = Vec::new();
                for (index, step) in plan.steps.iter().enumerate() {
                    let output = if step.request.kind == OperationKind::Search {
                        vec![platform::resource::ResourceDescriptor::new(
                            "reports/annual.csv",
                            "file",
                            Some("s3://tenant/reports/annual.csv"),
                        )?.with_provider("object-store")]
                    } else {
                        Vec::new()
                    };
                    results.push(ExecutionStepResult {
                        step_index: index,
                        provider: step.provider.clone(),
                        output,
                        payloads: Vec::new(),
                        metadata: None,
                    });
                }
                Ok(results)
            }
        }

        let temp = tempdir()?;
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = Application::with_execution_engine(
            context(temp.path().to_path_buf(), false, false),
            Arc::new(Engine(captured.clone())),
        ).with_resource_binding(Arc::new(Binding));
        let tokens = ["find", "needle", "."].map(str::to_owned);
        let invocation = parse_command_tokens(&tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let legacy = Cli::try_parse_from(["bro", "find", "needle", "."])?.command;

        let report = app.execute_pipeline(
            legacy,
            Some(&invocation),
            vec![crate::language::PipelineStage::Delete(None)],
        )?;
        assert_eq!(report.exit_code, 0);

        let plans = captured.lock().unwrap();
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].steps[0].request.kind, OperationKind::Search);
        assert_eq!(plans[0].steps[0].provider, "object-store");
        assert_eq!(plans[0].steps[0].request.parameters["root"], "s3://tenant/.");
        assert_eq!(plans[1].steps[0].request.kind, OperationKind::Delete);
        assert_eq!(plans[1].steps[0].provider, "object-store");
        assert_eq!(plans[1].steps[0].request.inputs[0].id, "reports/annual.csv");
        assert!(!temp.path().join("reports/annual.csv").exists());
        Ok(())
    }

    #[test]
    fn host_command_adapter_overrides_builtin_execution_from_validated_invocation() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};

        let temp = tempdir()?;
        let app = Application::new(context(temp.path().to_path_buf(), false, false))
            .with_command_adapter("create", |_context, invocation| {
                anyhow::ensure!(invocation.canonical_command == "create");
                let mut report = CommandReport::empty();
                report.success("handled by host adapter");
                report.data = Some(serde_json::json!({"adapter": "host"}));
                Ok(report)
            });
        let tokens = ["create", "file", "must-not-exist.txt"].map(str::to_owned);
        let invocation = parse_command_tokens(&tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let legacy = Cli::try_parse_from(["bro", "create", "file", "must-not-exist.txt"])?.command;

        let report = app.execute_invocation(&invocation, legacy)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.unwrap()["adapter"], "host");
        assert!(!temp.path().join("must-not-exist.txt").exists());
        Ok(())
    }

    #[test]
    fn invocation_adapter_remains_execution_engine_replaceable() -> anyhow::Result<()> {
        use platform::provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult, OperationRequest};
        use platform::language::{builtin_command_catalog, parse_command_tokens};
        use std::sync::Mutex;

        struct CapturingEngine(Arc<Mutex<Vec<OperationRequest>>>);
        impl ExecutionEngine for CapturingEngine {
            fn id(&self) -> &str { "test.invocation-engine" }
            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview {
                    version: plan.version,
                    steps: plan.steps.iter().enumerate().map(|(index, step)| ExecutionPlanStepPreview {
                        step_index: index, provider: step.provider.clone(), operation: step.request.kind,
                        inputs: step.request.inputs.clone(), parameters: step.request.parameters.clone(),
                    }).collect(),
                })
            }
            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                let mut requests = self.0.lock().unwrap();
                Ok(plan.steps.iter().enumerate().map(|(index, step)| {
                    requests.push(step.request.clone());
                    ExecutionStepResult {
                        step_index: index, provider: step.provider.clone(), output: Vec::new(),
                        payloads: Vec::new(), metadata: None,
                    }
                }).collect())
            }
        }

        let temp = tempdir()?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let engine: Arc<dyn ExecutionEngine> = Arc::new(CapturingEngine(requests.clone()));
        let app = Application::with_execution_engine(context(temp.path().to_path_buf(), false, false), engine);
        let tokens = ["create", "file", "virtual.txt"].map(str::to_owned);
        let invocation = parse_command_tokens(&tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let legacy = Cli::try_parse_from(["bro", "create", "file", "virtual.txt"])?.command;
        let report = app.execute_invocation(&invocation, legacy)?;

        assert_eq!(report.exit_code, 0);
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].kind, OperationKind::Create);
        assert_eq!(captured[0].parameters["kind"], "file");
        assert_eq!(captured[0].parameters["targets"][0], temp.path().join("virtual.txt").to_string_lossy().as_ref());
        assert!(!temp.path().join("virtual.txt").exists());
        drop(captured);

        let typed_tokens = ["create", "virtual-job", "--kind", "queue_record"].map(str::to_owned);
        let typed_invocation = parse_command_tokens(&typed_tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let typed_legacy = Cli::try_parse_from([
            "bro", "create", "virtual-job", "--kind", "queue_record",
        ])?.command;
        app.execute_invocation(&typed_invocation, typed_legacy)?;
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[1].parameters["kind"], "queue_record");
        assert_eq!(captured[1].parameters["targets"][0],
            temp.path().join("virtual-job").to_string_lossy().as_ref());
        assert!(!temp.path().join("virtual-job").exists());
        Ok(())
    }

    #[test]
    fn language_invocations_drive_create_write_copy_move_and_delete_execution() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};

        let temp = tempdir()?;
        let ctx = context(temp.path().to_path_buf(), true, false);
        let app = Application::new(ctx);
        let parse = |tokens: &[&str]| -> anyhow::Result<CommandInvocation> {
            let values = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            parse_command_tokens(&values, &builtin_command_catalog())
                .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))
        };

        let create = parse(&["create", "file", "source.txt"])?;
        app.execute_invocation(&create, Cli::try_parse_from(["bro", "create", "file", "source.txt"])?.command)?;
        assert!(temp.path().join("source.txt").is_file());

        let write = parse(&["write", "source.txt", "--content", "language-owned"])?;
        app.execute_invocation(&write, Cli::try_parse_from(["bro", "write", "source.txt", "--content", "language-owned"])?.command)?;
        assert_eq!(fs::read_to_string(temp.path().join("source.txt"))?, "language-owned");

        let copy = parse(&["copy", "source.txt", "copy.txt"])?;
        app.execute_invocation(&copy, Cli::try_parse_from(["bro", "copy", "source.txt", "copy.txt"])?.command)?;
        assert_eq!(fs::read_to_string(temp.path().join("copy.txt"))?, "language-owned");

        let move_invocation = parse(&["move", "copy.txt", "moved.txt"])?;
        app.execute_invocation(&move_invocation, Cli::try_parse_from(["bro", "move", "copy.txt", "moved.txt"])?.command)?;
        assert!(!temp.path().join("copy.txt").exists());
        assert_eq!(fs::read_to_string(temp.path().join("moved.txt"))?, "language-owned");

        let delete = parse(&["delete", "--permanent", "moved.txt"])?;
        app.execute_invocation(&delete, Cli::try_parse_from(["bro", "delete", "--permanent", "moved.txt"])?.command)?;
        assert!(!temp.path().join("moved.txt").exists());
        Ok(())
    }

    #[test]
    fn language_invocation_preserves_batch_sources_and_resource_kind_intent() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};

        let temp = tempdir()?;
        fs::write(temp.path().join("one.txt"), "one")?;
        fs::write(temp.path().join("two.txt"), "two")?;
        fs::create_dir(temp.path().join("destination"))?;
        fs::create_dir(temp.path().join("source-dir"))?;
        fs::write(temp.path().join("source-dir/child.txt"), "child")?;
        let app = Application::new(context(temp.path().to_path_buf(), true, false));
        let parse = |tokens: &[&str]| -> anyhow::Result<CommandInvocation> {
            let values = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            parse_command_tokens(&values, &builtin_command_catalog())
                .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))
        };

        let batch = parse(&["copy", "one.txt", "two.txt", "--to", "destination"])?;
        app.execute_invocation(&batch, Cli::try_parse_from([
            "bro", "copy", "one.txt", "two.txt", "--to", "destination",
        ])?.command)?;
        assert_eq!(fs::read_to_string(temp.path().join("destination/one.txt"))?, "one");
        assert_eq!(fs::read_to_string(temp.path().join("destination/two.txt"))?, "two");

        let directory = parse(&["copy", "dir", "source-dir", "--to", "directory-copy"])?;
        app.execute_invocation(&directory, Cli::try_parse_from([
            "bro", "copy", "dir", "source-dir", "--to", "directory-copy",
        ])?.command)?;
        assert_eq!(fs::read_to_string(temp.path().join("directory-copy/child.txt"))?, "child");
        Ok(())
    }

    #[test]
    fn restore_executes_from_language_invocation_without_clap_argument_reinterpretation() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};

        let temp = tempdir()?;
        let original = temp.path().join("recover-me.txt");
        fs::write(&original, "restore through invocation")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let app = Application::new(context(temp.path().to_path_buf(), false, false));
        let tokens = ["restore", recovery.file_name().unwrap().to_str().unwrap()]
            .map(str::to_owned);
        let invocation = parse_command_tokens(&tokens, &builtin_command_catalog())
            .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))?;
        let legacy = Cli::try_parse_from([
            "bro", "restore", recovery.file_name().unwrap().to_str().unwrap(),
        ])?.command;
        let report = app.execute_invocation(&invocation, legacy)?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(fs::read_to_string(&original)?, "restore through invocation");
        assert!(!recovery.exists());
        Ok(())
    }

    #[test]
    fn language_invocations_drive_find_and_list_without_clap_argument_reinterpretation() -> anyhow::Result<()> {
        use platform::language::{builtin_command_catalog, parse_command_tokens};

        let temp = tempdir()?;
        fs::create_dir(temp.path().join("nested"))?;
        fs::write(temp.path().join("nested/item.txt"), "needle")?;
        let mut ctx = context(temp.path().to_path_buf(), false, false);
        ctx.recursive = true;
        let app = Application::new(ctx);
        let parse = |tokens: &[&str]| -> anyhow::Result<CommandInvocation> {
            let values = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            parse_command_tokens(&values, &builtin_command_catalog())
                .map_err(|diagnostics| anyhow::anyhow!("{diagnostics:?}"))
        };

        let find = parse(&["find", "file", "needle", "."])?;
        let find_report = app.execute_invocation(&find, Cli::try_parse_from(["bro", "find", "file", "needle", "."])?.command)?;
        assert_eq!(find_report.exit_code, 0);
        assert!(find_report.output.as_ref().is_some_and(|output| output.items.iter().any(|item| item.id.ends_with("item.txt"))));

        let list = parse(&["list", "file", "."])?;
        let list_report = app.execute_invocation(&list, Cli::try_parse_from(["bro", "list", "file", "."])?.command)?;
        assert_eq!(list_report.exit_code, 0);
        assert!(list_report.output.as_ref().is_some_and(|output| output.items.iter().any(|item| item.id.ends_with("item.txt"))));
        Ok(())
    }

    #[test]
    fn host_engine_is_shared_by_the_initial_command_and_pipeline_stages() -> anyhow::Result<()> {
        use platform::provider::{ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult, OperationKind};
        use std::sync::Mutex;
        use std::ffi::OsString;

        struct HostEngine(Arc<Mutex<Vec<OperationKind>>>);
        impl ExecutionEngine for HostEngine {
            fn id(&self) -> &str { "test.pipeline-engine" }

            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview {
                    version: plan.version,
                    steps: plan.steps.iter().enumerate().map(|(index, step)| ExecutionPlanStepPreview {
                        step_index: index,
                        provider: step.provider.clone(),
                        operation: step.request.kind,
                        inputs: step.request.inputs.clone(),
                        parameters: step.request.parameters.clone(),
                    }).collect(),
                })
            }

            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                let mut calls = self.0.lock().unwrap();
                plan.steps.iter().enumerate().map(|(index, step)| {
                    calls.push(step.request.kind);
                    Ok(ExecutionStepResult {
                        step_index: index,
                        provider: step.provider.clone(),
                        output: step.request.inputs.clone(),
                        payloads: Vec::new(),
                        metadata: None,
                    })
                }).collect()
            }
        }

        let temp = tempdir()?;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine: Arc<dyn ExecutionEngine> = Arc::new(HostEngine(calls.clone()));
        let app = Application::with_execution_engine(context(temp.path().to_path_buf(), false, false), engine);
        let parsed = Cli::try_parse_from(["bro", "write", "virtual.txt", "--content", "host-owned"])?;
        let Commands::Write(first) = parsed.command else { unreachable!() };
        let stage = crate::language::PipelineStage::parse(&[
            OsString::from("copy"), OsString::from("to"), OsString::from("destination.txt"),
        ])?;

        let report = app.execute_pipeline(Commands::Write(first), None, vec![stage])?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(*calls.lock().unwrap(), vec![OperationKind::Write, OperationKind::Copy]);
        assert!(!temp.path().join("virtual.txt").exists());
        assert!(!temp.path().join("destination.txt").exists());
        Ok(())
    }

    #[test]
    fn application_accepts_a_host_engine_without_registering_filesystem_providers() -> anyhow::Result<()> {
        use platform::provider::{ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult};
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct HostEngine(Arc<AtomicUsize>);
        impl ExecutionEngine for HostEngine {
            fn id(&self) -> &str { "test.host-engine" }

            fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
                plan.validate()?;
                Ok(ExecutionPlanPreview {
                    version: plan.version,
                    steps: plan.steps.iter().enumerate().map(|(index, step)| ExecutionPlanStepPreview {
                        step_index: index,
                        provider: step.provider.clone(),
                        operation: step.request.kind,
                        inputs: step.request.inputs.clone(),
                        parameters: step.request.parameters.clone(),
                    }).collect(),
                })
            }

            fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(plan.steps.iter().enumerate().map(|(index, step)| ExecutionStepResult {
                    step_index: index,
                    provider: step.provider.clone(),
                    output: Vec::new(),
                    payloads: Vec::new(),
                    metadata: None,
                }).collect())
            }
        }

        let temp = tempdir()?;
        let calls = Arc::new(AtomicUsize::new(0));
        let engine: Arc<dyn ExecutionEngine> = Arc::new(HostEngine(calls.clone()));
        let app = Application::with_execution_engine(context(temp.path().to_path_buf(), false, false), engine);
        let args = Cli::try_parse_from(["bro", "write", "virtual.txt", "--content", "handled by host"])?;
        let Commands::Write(args) = args.command else { unreachable!() };
        let report = app.execute(Commands::Write(args))?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!temp.path().join("virtual.txt").exists());
        Ok(())
    }

    #[test]
    fn top_level_list_uses_provider_discovery_and_preserves_list_contract() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::create_dir_all(root.join("src/nested"))?;
        std::fs::create_dir_all(root.join("ignored"))?;
        std::fs::write(root.join("README.md"), "readme")?;
        std::fs::write(root.join("src/main.rs"), "main")?;
        std::fs::write(root.join("src/nested/lib.rs"), "library")?;
        std::fs::write(root.join("ignored/secret.txt"), "secret")?;

        let mut app_context = context(root.to_path_buf(), false, false);
        app_context.recursive = true;
        app_context.excludes = vec!["ignored/**".into()];
        let app = Application::new(app_context);

        let files = Cli::try_parse_from(["bro", "list", "file"])?;
        let Commands::List(files) = files.command else { unreachable!() };
        let report = app.execute(Commands::List(files))?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.as_ref().unwrap()["resource_type"], "file");
        assert_eq!(report.data.as_ref().unwrap()["total"], 3);
        assert!(report.data.as_ref().unwrap()["entries"].as_array().unwrap().iter()
            .all(|entry| entry["resource_type"] == "file"));
        assert!(report.data.as_ref().unwrap()["entries"].as_array().unwrap().iter()
            .all(|entry| !entry["path"].as_str().unwrap().contains("ignored")));

        let directories = Cli::try_parse_from(["bro", "list", "dir"])?;
        let Commands::List(directories) = directories.command else { unreachable!() };
        let report = app.execute(Commands::List(directories))?;
        assert_eq!(report.data.as_ref().unwrap()["resource_type"], "directory");
        assert_eq!(report.data.as_ref().unwrap()["total"], 2);
        assert!(report.data.as_ref().unwrap()["entries"].as_array().unwrap().iter()
            .all(|entry| entry["resource_type"] == "directory"));
        Ok(())
    }

    #[test]
    fn top_level_find_executes_through_provider_search_and_preserves_match_data() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::create_dir_all(root.join("src/nested"))?;
        std::fs::create_dir_all(root.join("ignored"))?;
        std::fs::write(root.join("src/main.rs"), "needle in source")?;
        std::fs::write(root.join("src/nested/other.rs"), "ordinary text")?;
        std::fs::write(root.join("ignored/secret.txt"), "needle hidden")?;

        let mut app_context = context(root.to_path_buf(), false, false);
        app_context.excludes = vec!["ignored/**".into()];
        let app = Application::new(app_context);
        let args = Cli::try_parse_from(["bro", "find", "file", "needle", ".", "--auto"])?;
        let Commands::Find(args) = args.command else { unreachable!() };
        let report = app.execute(Commands::Find(args))?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert_eq!(report.data.as_ref().unwrap()["matches"][0]["matched_by"], "content");
        assert!(report.data.as_ref().unwrap()["matches"][0]["path"]
            .as_str().unwrap().ends_with("src/main.rs"));
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        assert_eq!(report.output.as_ref().unwrap().items[0].provider.as_deref(), Some("filesystem"));
        Ok(())
    }

    #[test]
    fn top_level_directory_find_uses_search_kind_filter() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::create_dir_all(root.join("packages/core"))?;
        std::fs::create_dir_all(root.join("packages/ui"))?;
        std::fs::write(root.join("packages/README.md"), "packages")?;
        let app = Application::new(context(root.to_path_buf(), false, false));
        let args = Cli::try_parse_from(["bro", "find", "dir", "pack", ".", "--auto"])?;
        let Commands::Find(args) = args.command else { unreachable!() };
        let report = app.execute(Commands::Find(args))?;

        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert_eq!(report.data.as_ref().unwrap()["matches"][0]["matched_by"], "name");
        assert!(report.data.as_ref().unwrap()["matches"][0]["path"]
            .as_str().unwrap().ends_with("packages"));
        Ok(())
    }

    #[test]
    fn top_level_copy_move_and_write_execute_through_the_provider_registry() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::write(root.join("source.txt"), "provider source")?;
        std::fs::create_dir(root.join("copies"))?;
        let app = Application::new(context(root.to_path_buf(), false, false));

        let copy = Cli::try_parse_from(["bro", "copy", "source.txt", "copies/"])?;
        let Commands::Copy(copy) = copy.command else { unreachable!() };
        let copied = app.execute(Commands::Copy(copy))?;
        assert_eq!(copied.exit_code, 0);
        assert_eq!(std::fs::read_to_string(root.join("copies/source.txt"))?, "provider source");

        let move_args = Cli::try_parse_from(["bro", "move", "copies/source.txt", "moved.txt"])?;
        let Commands::Move(move_args) = move_args.command else { unreachable!() };
        let moved = app.execute(Commands::Move(move_args))?;
        assert_eq!(moved.exit_code, 0);
        assert!(!root.join("copies/source.txt").exists());
        assert_eq!(std::fs::read_to_string(root.join("moved.txt"))?, "provider source");

        let write_args = Cli::try_parse_from(["bro", "write", "written.txt", "--content", "updated"])?;
        let Commands::Write(write_args) = write_args.command else { unreachable!() };
        let written = app.execute(Commands::Write(write_args))?;
        assert_eq!(written.exit_code, 0);
        assert_eq!(std::fs::read_to_string(root.join("written.txt"))?, "updated");
        Ok(())
    }

    #[test]
    fn provider_translation_preserves_explicit_copy_and_move_kind_constraints() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::create_dir(root.join("directory"))?;
        let app = Application::new(context(root.to_path_buf(), false, false));

        let copy = Cli::try_parse_from(["bro", "copy", "file", "directory", "--to", "copy-target"])?;
        let Commands::Copy(copy) = copy.command else { unreachable!() };
        let report = app.execute(Commands::Copy(copy))?;
        assert_ne!(report.exit_code, 0);
        assert!(root.join("directory").is_dir());
        assert!(!root.join("copy-target").exists());

        let move_args = Cli::try_parse_from(["bro", "move", "file", "directory", "--to", "move-target"])?;
        let Commands::Move(move_args) = move_args.command else { unreachable!() };
        let report = app.execute(Commands::Move(move_args))?;
        assert_ne!(report.exit_code, 0);
        assert!(root.join("directory").is_dir());
        assert!(!root.join("move-target").exists());
        Ok(())
    }

    #[test]
    fn provider_backed_top_level_commands_preserve_dry_run_semantics() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::write(root.join("source.txt"), "source")?;
        std::fs::create_dir(root.join("copies"))?;
        let app = Application::new(context(root.to_path_buf(), false, true));
        let copy = Cli::try_parse_from(["bro", "copy", "source.txt", "copies/"])?;
        let Commands::Copy(copy) = copy.command else { unreachable!() };
        let report = app.execute(Commands::Copy(copy))?;
        assert_eq!(report.exit_code, 0);
        assert!(!root.join("copies/source.txt").exists());
        Ok(())
    }

    #[test]
    fn top_level_create_and_reversible_delete_execute_through_provider_registry() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        let app = Application::new(context(root.to_path_buf(), false, false));

        let make_directory = Cli::try_parse_from(["bro", "create", "dir", "nested/"])?;
        let Commands::Create(make_directory) = make_directory.command else { unreachable!() };
        assert_eq!(app.execute(Commands::Create(make_directory))?.exit_code, 0);
        let create = Cli::try_parse_from(["bro", "create", "file", "notes.txt", "nested/data.json"])?;
        let Commands::Create(create) = create.command else { unreachable!() };
        let created = app.execute(Commands::Create(create))?;
        assert_eq!(created.exit_code, 0);
        assert!(root.join("notes.txt").is_file());
        assert!(root.join("nested/data.json").is_file());

        let delete = Cli::try_parse_from(["bro", "delete", "file", "notes.txt"])?;
        let Commands::Delete(delete) = delete.command else { unreachable!() };
        let deleted = app.execute(Commands::Delete(delete))?;
        assert_eq!(deleted.exit_code, 0);
        assert!(!root.join("notes.txt").exists());
        let recovery = PathBuf::from(
            deleted.data.as_ref().unwrap()["items"][0]["recovery_path"].as_str().unwrap()
        );
        assert!(recovery.is_file());
        assert!(recovery.file_name().unwrap().to_string_lossy().starts_with(".bro-trash-"));
        Ok(())
    }

    #[test]
    fn top_level_permanent_delete_flag_is_preserved_by_provider_translation() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::write(root.join("discard.txt"), "discard")?;
        let app = Application::new(context(root.to_path_buf(), false, false));
        let delete = Cli::try_parse_from(["bro", "delete", "--permanent", "file", "discard.txt"])?;
        let Commands::Delete(delete) = delete.command else { unreachable!() };
        let report = app.execute(Commands::Delete(delete))?;
        assert_eq!(report.exit_code, 0);
        assert!(!root.join("discard.txt").exists());
        assert_eq!(report.data.as_ref().unwrap()["items"][0]["status"], "deleted");
        Ok(())
    }

    #[test]
    fn provider_backed_write_keeps_force_conflict_policy() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::write(root.join("existing.txt"), "preserve")?;
        let app = Application::new(context(root.to_path_buf(), false, false));
        let write = Cli::try_parse_from(["bro", "write", "existing.txt", "--content", "replace"])?;
        let Commands::Write(write) = write.command else { unreachable!() };
        let report = app.execute(Commands::Write(write))?;
        assert_ne!(report.exit_code, 0);
        assert_eq!(std::fs::read_to_string(root.join("existing.txt"))?, "preserve");
        Ok(())
    }
}

#[cfg(test)]
mod configuration_adapter_registry_tests {
    use super::*;
    use crate::utils::ui::Ui;
    use platform::language::{BuiltinLanguageFrontend, LanguageRegistry, parse_command_tokens};
    use tempfile::tempdir;

    fn validated(tokens: &[&str]) -> CommandInvocation {
        let mut registry = LanguageRegistry::new();
        registry.register(Arc::new(BuiltinLanguageFrontend::bro())).unwrap();
        let profile = registry.resolve(["bro.native"]).unwrap();
        let catalog = profile.command_catalog().unwrap();
        parse_command_tokens(&tokens.iter().map(|token| (*token).to_owned()).collect::<Vec<_>>(), &catalog).unwrap()
    }

    fn app(path: std::path::PathBuf) -> Application {
        Application::new(AppContext {
            cwd: path.parent().unwrap().to_path_buf(),
            config_path: Some(path),
            config: ConfigFile::default(),
            env: Default::default(),
            verbose: false, quiet: true, force: false, recursive: false,
            yes: true, json: true, dry_run: false, excludes: vec![],
            exclude_defaults: false, ui: Ui::new(true, false),
        })
    }

    fn legacy(tokens: &[&str]) -> Commands {
        use clap::Parser;
        let mut argv = vec!["bro"];
        argv.extend_from_slice(tokens);
        crate::cli::command::Cli::try_parse_from(argv).unwrap().command
    }

    #[test]
    fn config_and_env_execute_through_application_registry_and_persist() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("bro.json");
        let application = app(path.clone());

        assert_eq!(application.execute_invocation(&validated(&["config","set","recovery.retention_days","30"]), legacy(&["config","set","recovery.retention_days","30"])).unwrap().exit_code, 0);
        let got = application.execute_invocation(&validated(&["config","get","recovery.retention_days"]), legacy(&["config","get","recovery.retention_days"])).unwrap();
        assert_eq!(got.data.as_ref().unwrap()["value"], 30);
        assert_eq!(application.execute_invocation(&validated(&["env","set","APP_MODE","production"]), legacy(&["env","set","APP_MODE","production"])).unwrap().exit_code, 0);
        let env = application.execute_invocation(&validated(&["env","get","APP_MODE"]), legacy(&["env","get","APP_MODE"])).unwrap();
        assert_eq!(env.data.as_ref().unwrap()["value"], "production");

        let persisted = ConfigFile::load(&path).unwrap();
        assert_eq!(persisted.get_setting("recovery.retention_days").and_then(serde_json::Value::as_u64), Some(30));
        assert_eq!(persisted.get_env("APP_MODE").and_then(serde_json::Value::as_str), Some("production"));
    }

    #[test]
    fn host_config_adapter_overrides_builtin_invocation_adapter() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("bro.json");
        let application = app(path.clone()).with_command_adapter("config", |_context, _invocation| {
            let mut report = CommandReport::empty();
            report.success("host config adapter");
            Ok(report)
        });
        let report = application.execute_invocation(&validated(&["config","list"]), legacy(&["config","list"])).unwrap();
        assert_eq!(report.messages[0].text, "host config adapter");
        assert!(!path.exists());
    }
}
