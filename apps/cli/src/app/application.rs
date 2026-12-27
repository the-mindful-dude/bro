use crate::cli::{command::Commands, list::ListManager, restore::RestoreManager, recover::RecoverManager};
use crate::output::report::CommandReport;
use crate::utils::diagnostics::format_message;
use crate::cli::filesystem_provider::FilesystemProvider;
use platform::provider::{ExecutionPlan, OperationRequest, PlannedOperation};
use platform::execution::{ExecutionEngine, ProviderExecutionEngine};
use std::sync::Arc;
use super::context::AppContext;
use crate::language::PipelineStage;

pub struct Application {
    context: AppContext,
    engine: Option<Arc<dyn ExecutionEngine>>,
}
impl Application {
    pub fn new(context: AppContext) -> Self { Self { context, engine: None } }

    /// Construct the CLI application with a host-supplied execution engine.
    /// The default constructor selects Bro's provider-backed filesystem engine.
    pub fn with_execution_engine(
        context: AppContext,
        engine: Arc<dyn ExecutionEngine>,
    ) -> Self {
        Self { context, engine: Some(engine) }
    }
    pub(crate) fn execute_pipeline(
        &self,
        first: Commands,
        stages: Vec<PipelineStage>,
    ) -> anyhow::Result<CommandReport> {
        crate::cli::execution::execute_pipeline_with_engine(
            &self.context,
            first,
            stages,
            self.engine.clone(),
        )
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
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "filesystem".into(), request });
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

        let report = app.execute_pipeline(Commands::Write(first), vec![stage])?;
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
