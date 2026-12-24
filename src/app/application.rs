use crate::cli::{
    command::Commands, copy::CopyManager, create::CreateManager, delete::DeleteManager,
};
use crate::output::report::CommandReport;

use super::context::AppContext;

pub struct Application {
    context: AppContext,
}

impl Application {
    pub fn new(context: AppContext) -> Self {
        Self { context }
    }

    pub fn execute(&self, command: Commands) -> anyhow::Result<CommandReport> {
        match command {
            Commands::Create(args) => CreateManager.execute(&self.context, args),
            Commands::Copy(args) => CopyManager.execute(&self.context, args),
            Commands::Delete(args) => {
                if self.context.json {
                    anyhow::bail!("JSON output is currently supported for create and copy");
                }

                DeleteManager.execute(&self.context, args)?;
                Ok(CommandReport::empty())
            }
        }
    }
}
