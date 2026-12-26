use crate::cli::{command::Commands, copy::CopyManager, create::CreateManager, delete::DeleteManager, find::FindManager, list::ListManager, r#move::MoveManager, restore::RestoreManager, recover::{RecoverArgs, RecoverManager}, write::WriteManager};
use crate::output::report::CommandReport;
use super::context::AppContext;

pub struct Application { context: AppContext }
impl Application {
    pub fn new(context: AppContext) -> Self { Self { context } }
    pub fn execute(&self, command: Commands) -> anyhow::Result<CommandReport> {
        match command {
            Commands::Create(args) => CreateManager.execute(&self.context, args),
            Commands::Copy(args) => CopyManager.execute(&self.context, args),
            Commands::Delete(args) => DeleteManager.execute(&self.context, args),
            Commands::Restore(args) => RestoreManager.execute(&self.context, args),
            Commands::Recover(args) => RecoverManager.execute(&self.context, args),
            Commands::Move(args) => MoveManager.execute(&self.context, args),
            Commands::Find(args) => FindManager.execute(&self.context, args),
            Commands::List(args) => ListManager.execute(&self.context, args),
            Commands::Write(args) => WriteManager.execute(&self.context, args),
            Commands::Config(_) | Commands::Env(_) => Ok(CommandReport::failure("config and env commands are handled by the CLI configuration layer")),
            Commands::Completions => Ok(CommandReport::failure("completions are handled by the CLI completion layer")),
        }
    }
}
