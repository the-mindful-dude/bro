use crate::cli::{
    command::Commands,
    create::CreateManager,
    delete::DeleteManager,
    copy::CopyManager,
};

use super::context::AppContext;

/// Application entry point after CLI parsing.
///
/// It owns the shared context and dispatches parsed commands to their managers.
pub struct Application {
    context: AppContext,
}

impl Application {
    pub fn new(context: AppContext) -> Self {
        Self { context }
    }

    pub fn execute(&self, command: Commands) -> anyhow::Result<()> {
        match command {
            Commands::Create(args) => CreateManager.execute(&self.context, args),
            Commands::Delete(args) =>  DeleteManager.execute(&self.context, args),
            Commands::Copy(args) => CopyManager.execute(&self.context, args),
        }
    }
}
