//! Reusable command schemas and semantic validation for language frontends.
//!
//! Schemas describe syntax-level argument contracts. They do not execute
//! commands or assign provider-specific meaning to resources.

use crate::{AstStage, Diagnostic, TextRange};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Constraint applied to one positional argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ValueConstraint {
    Any,
    NonEmpty,
    Literal(String),
    UnsignedInteger,
    ResourceKind,
    SortField,
    SortDirection,
}

/// One positional argument in a command schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionalSchema {
    pub name: String,
    pub required: bool,
    pub constraint: ValueConstraint,
}

/// Declarative syntax contract for one command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSchema {
    pub name: String,
    pub aliases: Vec<String>,
    pub positionals: Vec<PositionalSchema>,
    /// When true, values after the declared positionals are accepted.
    pub variadic: bool,
}

impl CommandSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), aliases: Vec::new(), positionals: Vec::new(), variadic: false }
    }

    pub fn positional(
        mut self,
        name: impl Into<String>,
        required: bool,
        constraint: ValueConstraint,
    ) -> Self {
        self.positionals.push(PositionalSchema { name: name.into(), required, constraint });
        self
    }

    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }

    pub fn variadic(mut self) -> Self {
        self.variadic = true;
        self
    }
}

/// Deterministic registry of command syntax contracts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandCatalog {
    schemas: BTreeMap<String, CommandSchema>,
    aliases: BTreeMap<String, String>,
}

impl CommandCatalog {
    pub fn register(&mut self, schema: CommandSchema) -> Result<(), String> {
        validate_identifier(&schema.name)?;
        if self.schemas.contains_key(&schema.name) || self.aliases.contains_key(&schema.name) {
            return Err(format!("command '{}' is already registered", schema.name));
        }
        let mut local = std::collections::BTreeSet::new();
        for alias in &schema.aliases {
            validate_identifier(alias)?;
            if alias == &schema.name || !local.insert(alias) || self.schemas.contains_key(alias)
                || self.aliases.contains_key(alias)
            {
                return Err(format!("command alias '{alias}' conflicts with an existing command"));
            }
        }
        for alias in &schema.aliases {
            self.aliases.insert(alias.clone(), schema.name.clone());
        }
        self.schemas.insert(schema.name.clone(), schema);
        Ok(())
    }

    /// Explicitly replace a command schema and all aliases owned by it.
    pub fn replace(&mut self, schema: CommandSchema) -> Result<Option<CommandSchema>, String> {
        validate_identifier(&schema.name)?;
        if let Some(owner) = self.aliases.get(&schema.name) {
            return Err(format!("'{}' is already an alias of '{owner}'", schema.name));
        }
        let mut local = std::collections::BTreeSet::new();
        for alias in &schema.aliases {
            validate_identifier(alias)?;
            if alias == &schema.name || !local.insert(alias) {
                return Err(format!("duplicate or self-referential alias '{alias}'"));
            }
            if self.schemas.contains_key(alias) {
                return Err(format!("alias '{alias}' conflicts with a registered command"));
            }
            if self.aliases.get(alias).is_some_and(|owner| owner != &schema.name) {
                return Err(format!("alias '{alias}' belongs to another command"));
            }
        }
        let previous = self.schemas.remove(&schema.name);
        self.aliases.retain(|_, owner| owner != &schema.name);
        for alias in &schema.aliases {
            self.aliases.insert(alias.clone(), schema.name.clone());
        }
        self.schemas.insert(schema.name.clone(), schema);
        Ok(previous)
    }

    pub fn get(&self, name: &str) -> Option<&CommandSchema> {
        let canonical = self.aliases.get(name).map(String::as_str).unwrap_or(name);
        self.schemas.get(canonical)
    }

    pub fn schemas(&self) -> impl Iterator<Item = &CommandSchema> {
        self.schemas.values()
    }
}

/// A validated positional argument with its declared semantic role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedArgument {
    pub name: String,
    pub value: String,
    pub range: TextRange,
}

/// A command invocation validated against a registered schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInvocation {
    pub command: String,
    pub canonical_command: String,
    pub arguments: Vec<ValidatedArgument>,
    pub range: TextRange,
}

/// Validate a parsed stage against a command schema.
///
/// The source AST remains authoritative for source spelling and spans. This
/// pass only validates positional arity and declared value constraints.
pub fn validate_command_stage(
    stage: &AstStage,
    catalog: &CommandCatalog,
) -> Result<CommandInvocation, Vec<Diagnostic>> {
    let Some(schema) = catalog.get(&stage.command) else {
        return Err(vec![Diagnostic::error(
            "SEM_UNKNOWN_COMMAND",
            format!("unknown command '{}'", stage.command),
            stage.command_range,
            Some("Register the command in the active language profile or correct its name."),
        )]);
    };

    let values = stage.arguments.iter().map(|argument| match argument {
        crate::AstArgument::Positional { value } => Some(value),
        crate::AstArgument::Option { .. } | crate::AstArgument::EndOfOptions { .. } => None,
    }).collect::<Vec<_>>();

    if values.iter().any(Option::is_none) {
        return Err(vec![Diagnostic::error(
            "SEM_UNSUPPORTED_COMMAND_OPTION",
            "this command schema does not declare options",
            stage.range,
            Some("Declare supported options in the command schema before using them."),
        )]);
    }

    let values = values.into_iter().flatten().collect::<Vec<_>>();
    let required = schema.positionals.iter().filter(|argument| argument.required).count();
    let maximum = if schema.variadic { usize::MAX } else { schema.positionals.len() };
    if values.len() < required || values.len() > maximum {
        let expected = if schema.variadic {
            format!("{required} or more")
        } else if required == schema.positionals.len() {
            required.to_string()
        } else {
            format!("{required} to {}", schema.positionals.len())
        };
        return Err(vec![Diagnostic::error(
            "SEM_COMMAND_ARITY",
            format!(
                "command '{}' expects {expected} positional arguments but received {}",
                schema.name,
                values.len()
            ),
            stage.range,
            Some("Check the command's required and optional arguments."),
        )]);
    }

    let mut arguments = Vec::with_capacity(values.len());
    let mut diagnostics = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let Some(argument_schema) = schema.positionals.get(index) else {
            arguments.push(ValidatedArgument {
                name: format!("argument_{}", index + 1),
                value: value.value.clone(),
                range: value.range,
            });
            continue;
        };
        if let Err(message) = validate_value(&argument_schema.constraint, &value.value) {
            diagnostics.push(Diagnostic::error(
                "SEM_INVALID_COMMAND_ARGUMENT",
                format!("invalid {}: {message}", argument_schema.name),
                value.range,
                Some("Provide a value that satisfies the command's declared argument contract."),
            ));
        } else {
            arguments.push(ValidatedArgument {
                name: argument_schema.name.clone(),
                value: value.value.clone(),
                range: value.range,
            });
        }
    }

    if diagnostics.is_empty() {
        Ok(CommandInvocation {
            command: stage.command.clone(),
            canonical_command: schema.name.clone(),
            arguments,
            range: stage.range,
        })
    } else {
        Err(diagnostics)
    }
}

fn validate_value(constraint: &ValueConstraint, value: &str) -> Result<(), String> {
    match constraint {
        ValueConstraint::Any => Ok(()),
        ValueConstraint::NonEmpty if !value.trim().is_empty() => Ok(()),
        ValueConstraint::NonEmpty => Err("value cannot be empty".to_owned()),
        ValueConstraint::Literal(expected) if value == expected => Ok(()),
        ValueConstraint::Literal(expected) => Err(format!("expected '{expected}'")),
        ValueConstraint::UnsignedInteger if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
            value.parse::<usize>().map(|_| ()).map_err(|_| "integer is too large".to_owned())
        }
        ValueConstraint::UnsignedInteger => Err("expected a non-negative integer".to_owned()),
        // Resource kinds are provider-defined. The language validates only
        // that a kind is present; providers decide which kinds they support.
        ValueConstraint::ResourceKind if !value.trim().is_empty() => Ok(()),
        ValueConstraint::ResourceKind => Err("resource kind cannot be empty".to_owned()),
        ValueConstraint::SortField if matches!(value, "name" | "path") => Ok(()),
        ValueConstraint::SortField => Err("expected 'name' or 'path'".to_owned()),
        ValueConstraint::SortDirection if matches!(value, "asc" | "desc") => Ok(()),
        ValueConstraint::SortDirection => Err("expected 'asc' or 'desc'".to_owned()),
    }
}

fn validate_identifier(value: &str) -> Result<(), String> {
    if value.is_empty() || !value.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
    }) || !value.as_bytes()[0].is_ascii_lowercase() {
        return Err(format!("invalid command identifier '{value}'"));
    }
    Ok(())
}


/// Validate a shell-tokenized command invocation using the same schema model
/// used by source AST semantic analysis. Token strings are supplied without
/// shell expansion; hosts remain responsible for their own quoting rules.
pub fn parse_command_tokens(
    tokens: &[String],
    catalog: &CommandCatalog,
) -> Result<CommandInvocation, Vec<Diagnostic>> {
    let Some(command) = tokens.first() else {
        return Err(vec![Diagnostic::error(
            "PARSE_EMPTY_COMMAND",
            "command invocation is empty",
            TextRange::default(),
            Some("Provide a command name."),
        )]);
    };
    let mut offset = 0usize;
    let mut arguments = Vec::with_capacity(tokens.len().saturating_sub(1));
    for value in tokens.iter().skip(1) {
        let start = offset;
        offset += value.len();
        arguments.push(crate::AstArgument::Positional {
            value: crate::AstValue {
                value: value.clone(),
                token_kind: crate::TokenKind::Word,
                range: TextRange::new(start, offset),
            },
        });
        offset += 1;
    }
    let stage = AstStage {
        command: command.clone(),
        command_range: TextRange::new(0, command.len()),
        arguments,
        expression: None,
        range: TextRange::new(0, offset.saturating_sub(1)),
    };
    validate_command_stage(&stage, catalog)
}

/// Built-in syntax contracts for Bro's composable pipeline stages.
pub fn builtin_pipeline_catalog() -> CommandCatalog {
    use ValueConstraint::*;
    let mut catalog = CommandCatalog::default();
    let schemas = [
        CommandSchema::new("copy").positional("operation", true, Literal("to".into()))
            .positional("destination", true, NonEmpty),
        CommandSchema::new("move").positional("operation", true, Literal("to".into()))
            .positional("destination", true, NonEmpty),
        CommandSchema::new("delete").positional("kind", false, ResourceKind),
        CommandSchema::new("create").positional("kind", true, ResourceKind)
            .positional("name", true, NonEmpty),
        CommandSchema::new("write").positional("target", true, Literal("file".into()))
            .positional("content", true, Any),
        CommandSchema::new("take").positional("count", true, UnsignedInteger),
        CommandSchema::new("skip").positional("count", true, UnsignedInteger),
        CommandSchema::new("reverse"),
        CommandSchema::new("sort").positional("field", true, SortField)
            .positional("direction", false, SortDirection),
    ];
    for schema in schemas {
        catalog.register(schema).expect("built-in command schemas are valid");
    }
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(command: &str, values: &[&str]) -> AstStage {
        let mut offset = command.len() + 1;
        let arguments = values.iter().map(|value| {
            let start = offset;
            offset += value.len() + 1;
            crate::AstArgument::Positional {
                value: crate::AstValue {
                    value: (*value).to_owned(),
                    token_kind: crate::TokenKind::Word,
                    range: TextRange::new(start, offset - 1),
                },
            }
        }).collect();
        AstStage {
            command: command.to_owned(),
            command_range: TextRange::new(0, command.len()),
            arguments,
            expression: None,
            range: TextRange::new(0, offset.saturating_sub(1)),
        }
    }

    #[test]
    fn built_in_schemas_validate_pipeline_stage_shapes() {
        let catalog = builtin_pipeline_catalog();
        let invocation = validate_command_stage(&stage("take", &["12"]), &catalog).unwrap();
        assert_eq!(invocation.canonical_command, "take");
        assert_eq!(invocation.arguments[0].name, "count");
        assert!(validate_command_stage(&stage("take", &["many"]), &catalog).is_err());
        assert!(validate_command_stage(&stage("reverse", &["unexpected"]), &catalog).is_err());
        assert!(validate_command_stage(&stage("sort", &["name", "desc"]), &catalog).is_ok());
        assert!(validate_command_stage(&stage("sort", &["unknown"]), &catalog).is_err());
        // Resource kinds are provider-owned and must not be hard-coded by the language.
        assert!(validate_command_stage(&stage("create", &["queue_record", "job"]), &catalog).is_ok());
    }

    #[test]
    fn aliases_are_deterministic_and_replacement_is_explicit() {
        let mut catalog = CommandCatalog::default();
        catalog.register(CommandSchema::new("inspect").alias("show")).unwrap();
        assert_eq!(catalog.get("show").unwrap().name, "inspect");
        assert!(catalog.register(CommandSchema::new("show")).is_err());
        let previous = catalog.replace(CommandSchema::new("inspect").alias("view")).unwrap();
        assert!(previous.is_some());
        assert!(catalog.get("show").is_none());
        assert_eq!(catalog.get("view").unwrap().name, "inspect");
    }

    #[test]
    fn schema_validation_reports_unknown_commands_and_argument_spans() {
        let catalog = builtin_pipeline_catalog();
        let unknown = validate_command_stage(&stage("invent", &[]), &catalog).unwrap_err();
        assert_eq!(unknown[0].code, "SEM_UNKNOWN_COMMAND");
        let invalid = validate_command_stage(&stage("take", &["abc"]), &catalog).unwrap_err();
        assert_eq!(invalid[0].code, "SEM_INVALID_COMMAND_ARGUMENT");
        assert_eq!(invalid[0].range, TextRange::new(5, 8));
    }
}
