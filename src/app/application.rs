use crate::cli::{command::Commands, copy::CopyManager, create::CreateManager, delete::DeleteManager, find::FindManager, list::ListManager, r#move::MoveManager, restore::RestoreManager, recover::RecoverManager, write::WriteManager};
use crate::output::report::CommandReport;
use crate::cli::filesystem_provider::FilesystemProvider;
use bro::provider::{ExecutionPlan, OperationRequest, ProviderRegistry, plan_operation};
use std::sync::Arc;
use super::context::AppContext;

pub struct Application { context: AppContext }
impl Application {
    pub fn new(context: AppContext) -> Self { Self { context } }
    pub fn execute(&self, command: Commands) -> anyhow::Result<CommandReport> {
        match command {
            Commands::Create(args) => CreateManager.execute(&self.context, args),
            Commands::Copy(args) => self.execute_provider(args.into_provider_request(&self.context)?),

            Commands::Delete(args) => DeleteManager.execute(&self.context, args),
            Commands::Restore(args) => RestoreManager.execute(&self.context, args),
            Commands::Recover(args) => RecoverManager.execute(&self.context, args),
            Commands::Move(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Find(args) => FindManager.execute(&self.context, args),
            Commands::List(args) => ListManager.execute(&self.context, args),
            Commands::Write(args) => self.execute_provider(args.into_provider_request(&self.context)?),
            Commands::Config(_) | Commands::Env(_) => Ok(CommandReport::failure("config and env commands are handled by the CLI configuration layer")),
            Commands::Completions => Ok(CommandReport::failure("completions are handled by the CLI completion layer")),
        }
    }

    /// Execute a top-level filesystem mutation through the same provider
    /// registry used by pipeline stages and embedded library consumers.
    fn execute_provider(&self, request: OperationRequest) -> anyhow::Result<CommandReport> {
        let filesystem = Arc::new(FilesystemProvider::new(self.context.clone()));
        let mut providers = ProviderRegistry::new();
        providers.register(filesystem.clone())?;
        let planned = plan_operation(filesystem.as_ref(), request)?;
        let mut plan = ExecutionPlan::new();
        plan.push(planned);
        providers.preview(&plan)?;
        let results = providers.execute(&plan)?;
        anyhow::ensure!(results.len() == 1, "filesystem provider returned an unexpected number of execution results");
        filesystem.take_report()
    }
}
