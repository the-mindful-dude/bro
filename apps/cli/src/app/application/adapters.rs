use super::{Application, CommandInvocationHandler};
use crate::cli::{recover::RecoverManager, restore::RestoreManager};
use crate::app::context::AppContext;
use crate::config::ConfigFile;
use crate::output::report::CommandReport;
use anyhow::Context;
use platform::language::CommandInvocation;
use platform::provider::{OperationKind, OperationRequest};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(super) type BuiltinCommandHandler =
    fn(&Application, &CommandInvocation) -> anyhow::Result<CommandReport>;

impl Application {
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
        let permanent = invocation.options.iter().any(|option| option.name == "permanent");
        if self.resource_binding.provider_id() == sqlite_provider::SQLITE_PROVIDER_ID && !permanent {
            anyhow::bail!("SQLite currently supports permanent deletion only; pass --permanent. Recoverable deletion requires a configured journal backend.");
        }
        let mut request = OperationRequest::new(OperationKind::Delete).with_inputs(inputs)
            .with_parameter("permanent", permanent);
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

}
fn invocation_role<'a>(invocation: &'a CommandInvocation, role: &str) -> Option<&'a str> {
    invocation.arguments.iter().find(|argument| argument.name == role)
        .map(|argument| argument.value.as_str())
}

pub(super) fn builtin_invocation_adapters(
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
            Ok(crate::app::application::configuration::execute_config_invocation(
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
        Ok(crate::app::application::configuration::execute_env_invocation(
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

pub(super) fn builtin_command_adapters() -> HashMap<String, BuiltinCommandHandler> {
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

