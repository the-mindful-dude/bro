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

/// A positional layout selected by the presence or absence of an option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionalVariant {
    pub when_option: String,
    pub option_present: bool,
    pub positionals: Vec<PositionalSchema>,
    pub variadic: bool,
}

/// A positional layout selected by the literal value of an earlier positional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgumentVariant {
    /// Zero-based index of the discriminator positional.
    pub when_argument_index: usize,
    /// Exact discriminator value, such as "purge" or "set".
    pub when_argument_value: String,
    pub positionals: Vec<PositionalSchema>,
    pub variadic: bool,
}

/// One named option accepted by a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionSchema {
    /// Canonical option name without leading dashes.
    pub name: String,
    /// Optional single-character spelling, for example `-f`.
    pub short: Option<char>,
    /// Additional long spellings without leading dashes.
    pub aliases: Vec<String>,
    pub takes_value: bool,
    pub required: bool,
    pub repeatable: bool,
    pub constraint: ValueConstraint,
    /// Canonical option names that cannot appear in the same invocation.
    pub conflicts_with: Vec<String>,
    /// Value inserted when the option is omitted. Defaults are semantic values,
    /// not shell arguments, and therefore have no source token range.
    #[serde(default)]
    pub default_value: Option<String>,
}

impl OptionSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(), short: None, aliases: Vec::new(), takes_value: false,
            required: false, repeatable: false, constraint: ValueConstraint::Any,
            conflicts_with: Vec::new(), default_value: None,
        }
    }

    pub fn short(mut self, short: char) -> Self { self.short = Some(short); self }
    pub fn alias(mut self, alias: impl Into<String>) -> Self { self.aliases.push(alias.into()); self }
    pub fn takes_value(mut self, constraint: ValueConstraint) -> Self {
        self.takes_value = true; self.constraint = constraint; self
    }
    pub fn required(mut self) -> Self { self.required = true; self }
    pub fn repeatable(mut self) -> Self { self.repeatable = true; self }
    pub fn conflicts_with(mut self, name: impl Into<String>) -> Self {
        self.conflicts_with.push(name.into()); self
    }
    pub fn default_value(mut self, value: impl Into<String>) -> Self {
        self.default_value = Some(value.into()); self
    }
}

/// Declarative syntax contract for one command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSchema {
    pub name: String,
    pub aliases: Vec<String>,
    pub positionals: Vec<PositionalSchema>,
    pub options: Vec<OptionSchema>,
    /// When true, values after the declared positionals are accepted.
    pub variadic: bool,
    /// Conditional positional layouts, evaluated before argument roles are assigned.
    #[serde(default)]
    pub positional_variants: Vec<PositionalVariant>,
    /// Positional layouts selected by a literal subcommand/action token.
    #[serde(default)]
    pub argument_variants: Vec<ArgumentVariant>,
    /// Accept a leading `file`/`dir` selector and normalize it to `--kind`.
    #[serde(default)]
    pub resource_kind_prefix: bool,
}

impl CommandSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), aliases: Vec::new(), positionals: Vec::new(), options: Vec::new(), variadic: false, positional_variants: Vec::new(), argument_variants: Vec::new(), resource_kind_prefix: false }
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

    pub fn option(mut self, option: OptionSchema) -> Self {
        self.options.push(option);
        self
    }

    pub fn variadic(mut self) -> Self {
        self.variadic = true;
        self
    }

    pub fn resource_kind_prefix(mut self) -> Self {
        self.resource_kind_prefix = true;
        self
    }

    pub fn argument_variant(
        mut self,
        when_argument_index: usize,
        when_argument_value: impl Into<String>,
        positionals: Vec<PositionalSchema>,
        variadic: bool,
    ) -> Self {
        self.argument_variants.push(ArgumentVariant {
            when_argument_index,
            when_argument_value: when_argument_value.into(),
            positionals,
            variadic,
        });
        self
    }

    pub fn positional_variant(
        mut self,
        when_option: impl Into<String>,
        option_present: bool,
        positionals: Vec<PositionalSchema>,
        variadic: bool,
    ) -> Self {
        self.positional_variants.push(PositionalVariant {
            when_option: when_option.into(), option_present, positionals, variadic,
        });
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
        validate_schema(&schema)?;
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
        validate_schema(&schema)?;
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

/// A validated option and its optional value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedOption {
    pub name: String,
    pub value: Option<String>,
    pub range: TextRange,
}

/// A command invocation validated against a registered schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInvocation {
    pub command: String,
    pub canonical_command: String,
    pub arguments: Vec<ValidatedArgument>,
    pub options: Vec<ValidatedOption>,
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

    let mut positional_values = Vec::new();
    let mut option_values: BTreeMap<String, Vec<ValidatedOption>> = BTreeMap::new();
    let mut validated_options = Vec::new();
    let mut diagnostics = Vec::new();
    let mut options_enabled = true;
    let mut index = 0usize;

    while index < stage.arguments.len() {
        match &stage.arguments[index] {
            crate::AstArgument::EndOfOptions { .. } => {
                options_enabled = false;
                index += 1;
            }
            crate::AstArgument::Positional { value } => {
                positional_values.push(value);
                index += 1;
            }
            crate::AstArgument::Option { name, spelling, inline_value, range } if options_enabled => {
                let option = schema.options.iter().find(|candidate| {
                    candidate.name == *name || candidate.aliases.iter().any(|alias| alias == name)
                        || candidate.short.is_some_and(|short| name == &short.to_string())
                });
                let Some(option) = option else {
                    diagnostics.push(Diagnostic::error(
                        "SEM_UNKNOWN_COMMAND_OPTION",
                        format!("unknown option '{spelling}' for command '{}'", schema.name),
                        *range,
                        Some("Declare this option in the command schema or remove it."),
                    ));
                    index += 1;
                    continue;
                };
                let value = if option.takes_value {
                    if let Some(value) = inline_value {
                        Some(value)
                    } else if let Some(crate::AstArgument::Positional { value }) = stage.arguments.get(index + 1) {
                        index += 1;
                        Some(value)
                    } else {
                        diagnostics.push(Diagnostic::error(
                            "SEM_OPTION_VALUE_REQUIRED",
                            format!("option '--{}' requires a value", option.name),
                            *range,
                            Some("Provide the option value after the option or use --name=value."),
                        ));
                        None
                    }
                } else {
                    if inline_value.is_some() {
                        diagnostics.push(Diagnostic::error(
                            "SEM_OPTION_VALUE_UNEXPECTED",
                            format!("option '--{}' does not accept a value", option.name),
                            *range,
                            None,
                        ));
                    }
                    None
                };
                let occurrences = option_values.entry(option.name.clone()).or_default();
                if !option.repeatable && !occurrences.is_empty() {
                    diagnostics.push(Diagnostic::error(
                        "SEM_DUPLICATE_OPTION",
                        format!("option '--{}' may only be specified once", option.name),
                        *range,
                        None,
                    ));
                }
                if let Some(value) = value {
                    if let Err(message) = validate_value(&option.constraint, &value.value) {
                        diagnostics.push(Diagnostic::error(
                            "SEM_INVALID_OPTION_VALUE",
                            format!("invalid value for '--{}': {message}", option.name),
                            value.range,
                            None,
                        ));
                    }
                }
                let validated = ValidatedOption {
                    name: option.name.clone(),
                    value: value.map(|value| value.value.clone()),
                    range: *range,
                };
                occurrences.push(validated.clone());
                validated_options.push(validated);
                index += 1;
            }
            crate::AstArgument::Option { .. } => {
                // An option-like token following -- is positional by syntax;
                // AST producers normally encode it as Positional already.
                index += 1;
            }
        }
    }

    // Resource-kind prefixes are language syntax, not positional arguments.
    // Normalize them into the same semantic option used by --kind so every
    // host adapter receives one canonical invocation shape.
    if schema.resource_kind_prefix
        && positional_values.first().is_some_and(|value| matches!(value.value.as_str(), "file" | "dir" | "directory"))
    {
        let selector = positional_values.remove(0);
        let kind = if selector.value == "file" { "file" } else { "directory" };
        if option_values.get("kind").is_some_and(|values| !values.is_empty()) {
            diagnostics.push(Diagnostic::error(
                "SEM_DUPLICATE_RESOURCE_KIND",
                "a resource-kind prefix cannot be combined with '--kind'",
                selector.range,
                Some("Use either the leading file/dir selector or '--kind', not both."),
            ));
        } else {
            validated_options.push(ValidatedOption {
                name: "kind".into(),
                value: Some(kind.into()),
                range: selector.range,
            });
            option_values.entry("kind".into()).or_default().push(ValidatedOption {
                name: "kind".into(),
                value: Some(kind.into()),
                range: selector.range,
            });
        }
    }

    let mut effective_option_names = option_values.iter()
        .filter(|(_, values)| !values.is_empty())
        .map(|(name, _)| name.clone())
        .collect::<std::collections::BTreeSet<_>>();

    for option in &schema.options {
        let occurrences = option_values.get(&option.name);
        if option.required && option.default_value.is_none() && occurrences.is_none_or(Vec::is_empty) {
            diagnostics.push(Diagnostic::error(
                "SEM_REQUIRED_OPTION",
                format!("required option '--{}' is missing", option.name),
                stage.range,
                None,
            ));
        }
        if occurrences.is_none_or(Vec::is_empty) {
            if let Some(default) = &option.default_value {
                effective_option_names.insert(option.name.clone());
                validated_options.push(ValidatedOption {
                    name: option.name.clone(),
                    value: Some(default.clone()),
                    range: stage.range,
                });
            }
        }
        if effective_option_names.contains(&option.name) {
            let option_range = occurrences.and_then(|values| values.first())
                .map_or(stage.range, |value| value.range);
            for conflict in &option.conflicts_with {
                if effective_option_names.contains(conflict) {
                    diagnostics.push(Diagnostic::error(
                        "SEM_CONFLICTING_OPTIONS",
                        format!("'--{}' conflicts with '--{}'", option.name, conflict),
                        option_range,
                        None,
                    ));
                }
            }
        }
    }

    // Literal action variants take precedence over option-dependent layouts.
    // This lets nested command families express their own argument contracts
    // without teaching the host CLI how each subcommand is shaped.
    let selected_argument_variant = schema.argument_variants.iter().find(|variant| {
        positional_values.get(variant.when_argument_index)
            .is_some_and(|value| value.value == variant.when_argument_value)
    });
    let selected_option_variant = schema.positional_variants.iter().find(|variant| {
        effective_option_names.contains(&variant.when_option) == variant.option_present
    });
    let positionals = selected_argument_variant
        .map(|variant| variant.positionals.as_slice())
        .or_else(|| selected_option_variant.map(|variant| variant.positionals.as_slice()))
        .unwrap_or(schema.positionals.as_slice());
    let variadic = selected_argument_variant.map(|variant| variant.variadic)
        .or_else(|| selected_option_variant.map(|variant| variant.variadic))
        .unwrap_or(schema.variadic);
    let required = positionals.iter().filter(|argument| argument.required).count();
    let maximum = if variadic { usize::MAX } else { positionals.len() };
    if positional_values.len() < required || positional_values.len() > maximum {
        let expected = if variadic {
            format!("{required} or more")
        } else if required == positionals.len() {
            required.to_string()
        } else {
            format!("{required} to {}", positionals.len())
        };
        diagnostics.push(Diagnostic::error(
            "SEM_COMMAND_ARITY",
            format!(
                "command '{}' expects {expected} positional arguments but received {}",
                schema.name, positional_values.len()
            ),
            stage.range,
            Some("Check the command's required and optional arguments."),
        ));
    }

    let mut arguments = Vec::with_capacity(positional_values.len());
    for (index, value) in positional_values.iter().enumerate() {
        let Some(argument_schema) = positionals.get(index).or_else(|| {
            if variadic { positionals.last() } else { None }
        }) else {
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
            options: validated_options,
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

fn validate_schema(schema: &CommandSchema) -> Result<(), String> {
    validate_identifier(&schema.name)?;
    if schema.resource_kind_prefix
        && !schema.options.iter().any(|option| option.name == "kind" && option.takes_value
            && option.constraint == ValueConstraint::ResourceKind)
    {
        return Err(format!(
            "command '{}' enables resource-kind prefixes without a resource-kind '--kind' option",
            schema.name
        ));
    }
    let mut option_names = std::collections::BTreeSet::new();
    let mut short_names = std::collections::BTreeSet::new();
    for option in &schema.options {
        validate_identifier(&option.name)?;
        if !option_names.insert(option.name.as_str()) {
            return Err(format!("duplicate option '--{}'", option.name));
        }
        if let Some(short) = option.short {
            if !short.is_ascii_alphanumeric() || !short_names.insert(short) {
                return Err(format!("invalid or duplicate short option '-{short}'"));
            }
        }
        for alias in &option.aliases {
            validate_identifier(alias)?;
            if !option_names.insert(alias.as_str()) {
                return Err(format!("duplicate option alias '--{alias}'"));
            }
        }
        if !option.takes_value && option.constraint != ValueConstraint::Any {
            return Err(format!("flag '--{}' cannot declare a value constraint", option.name));
        }
        if option.default_value.is_some() && !option.takes_value {
            return Err(format!("flag '--{}' cannot declare a default value", option.name));
        }
        if let Some(default) = &option.default_value {
            validate_value(&option.constraint, default).map_err(|message| {
                format!("default for '--{}' is invalid: {message}", option.name)
            })?;
        }
    }
    for option in &schema.options {
        for conflict in &option.conflicts_with {
            if !schema.options.iter().any(|candidate| candidate.name == *conflict) {
                return Err(format!("option '--{}' conflicts with unknown option '{conflict}'", option.name));
            }
        }
    }
    let mut argument_conditions = std::collections::BTreeSet::new();
    for variant in &schema.argument_variants {
        if variant.when_argument_value.is_empty() {
            return Err("argument variant discriminator cannot be empty".to_owned());
        }
        if !argument_conditions.insert((variant.when_argument_index, variant.when_argument_value.as_str())) {
            return Err(format!(
                "duplicate argument variant for positional {} value '{}'",
                variant.when_argument_index, variant.when_argument_value
            ));
        }
        if variant.when_argument_index >= schema.positionals.len() {
            return Err(format!(
                "argument variant discriminator index {} is outside the base positional layout",
                variant.when_argument_index
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        for positional in &variant.positionals {
            validate_identifier(&positional.name)?;
            if !names.insert(positional.name.as_str()) {
                return Err(format!("duplicate positional role '{}' in argument variant", positional.name));
            }
        }
    }
    let mut variant_conditions = std::collections::BTreeSet::new();
    for variant in &schema.positional_variants {
        if !schema.options.iter().any(|option| option.name == variant.when_option) {
            return Err(format!("positional variant references unknown option '--{}'", variant.when_option));
        }
        if !variant_conditions.insert((variant.when_option.as_str(), variant.option_present)) {
            return Err(format!(
                "duplicate positional variant for option '--{}' present={}",
                variant.when_option, variant.option_present
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        for positional in &variant.positionals {
            validate_identifier(&positional.name)?;
            if !names.insert(positional.name.as_str()) {
                return Err(format!("duplicate positional role '{}' in variant", positional.name));
            }
        }
    }
    Ok(())
}

fn validate_identifier(value: &str) -> Result<(), String> {
    if value.is_empty() || !value.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
    }) || !value.as_bytes()[0].is_ascii_lowercase() {
        return Err(format!("invalid command identifier '{value}'"));
    }
    Ok(())
}


fn split_token_option(value: &str) -> Option<(&str, Option<&str>)> {
    let stripped = value.strip_prefix("--").or_else(|| {
        let short = value.strip_prefix('-')?;
        (!short.is_empty() && short.as_bytes()[0].is_ascii_alphabetic()).then_some(short)
    })?;
    if stripped.is_empty() { return None; }
    match stripped.split_once('=') {
        Some((name, value)) if !name.is_empty() => Some((name, Some(value))),
        Some(_) => None,
        None => Some((stripped, None)),
    }
}

/// Result of source-text command validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAnalysis {
    pub ast: crate::AstDocument,
    pub invocations: Vec<CommandInvocation>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parse source text and validate every non-expression command stage against
/// the supplied catalog. This is the source-oriented counterpart to
/// `parse_command_tokens`; both paths use `validate_command_stage`.
pub fn analyze_commands(source: &str, catalog: &CommandCatalog) -> CommandAnalysis {
    let ast = crate::parse_ast(source);
    let mut invocations = Vec::new();
    let mut diagnostics = ast.diagnostics.clone();
    for stage in &ast.stages {
        if stage.expression.is_some() {
            continue;
        }
        match validate_command_stage(stage, catalog) {
            Ok(invocation) => invocations.push(invocation),
            Err(mut stage_diagnostics) => diagnostics.append(&mut stage_diagnostics),
        }
    }
    CommandAnalysis { ast, invocations, diagnostics }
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
    let mut offset = command.len() + 1;
    let mut arguments = Vec::with_capacity(tokens.len().saturating_sub(1));
    let mut options_enabled = true;
    for value in tokens.iter().skip(1) {
        let start = offset;
        offset += value.len();
        if options_enabled && value == "--" {
            arguments.push(crate::AstArgument::EndOfOptions { range: TextRange::new(start, offset) });
        } else if options_enabled {
            if let Some((name, inline)) = split_token_option(value) {
                arguments.push(crate::AstArgument::Option {
                    name: name.to_owned(),
                    spelling: value.clone(),
                    inline_value: inline.map(|inline| crate::AstValue {
                        value: inline.to_owned(),
                        token_kind: crate::TokenKind::Word,
                        range: TextRange::new(start + value.find('=').unwrap_or(value.len()) + 1, offset),
                    }),
                    range: TextRange::new(start, offset),
                });
            } else {
                arguments.push(crate::AstArgument::Positional { value: crate::AstValue {
                    value: value.clone(), token_kind: crate::TokenKind::Word,
                    range: TextRange::new(start, offset),
                }});
            }
        } else {
            arguments.push(crate::AstArgument::Positional { value: crate::AstValue {
                value: value.clone(), token_kind: crate::TokenKind::Word,
                range: TextRange::new(start, offset),
            }});
        }
        if value == "--" { options_enabled = false; }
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

/// Built-in syntax contracts for Bro's composable pipeline stages and primary CLI commands.
pub fn builtin_command_catalog() -> CommandCatalog {
    use ValueConstraint::*;
    let mut catalog = builtin_pipeline_catalog();
    let schemas = [
        CommandSchema::new("create")
            .positional("path", true, NonEmpty).variadic()
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix(),
        CommandSchema::new("copy")
            .positional("source", true, NonEmpty).variadic()
            .option(OptionSchema::new("to").short('t').takes_value(NonEmpty))
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix()
            .positional_variant("to", false, vec![
                PositionalSchema { name: "source".into(), required: true, constraint: NonEmpty },
                PositionalSchema { name: "destination".into(), required: true, constraint: NonEmpty },
            ], false),
        CommandSchema::new("move")
            .positional("source", true, NonEmpty).variadic()
            .option(OptionSchema::new("to").short('t').takes_value(NonEmpty))
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix()
            .positional_variant("to", false, vec![
                PositionalSchema { name: "source".into(), required: true, constraint: NonEmpty },
                PositionalSchema { name: "destination".into(), required: true, constraint: NonEmpty },
            ], false),
        CommandSchema::new("delete")
            .positional("path", true, NonEmpty).variadic()
            .option(OptionSchema::new("permanent"))
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix(),
        CommandSchema::new("find")
            .positional("query", false, Any)
            .positional("search-from", false, Any)
            .option(OptionSchema::new("auto"))
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix(),
        CommandSchema::new("list")
            .positional("path", false, Any)
            .option(OptionSchema::new("kind").takes_value(ResourceKind))
            .resource_kind_prefix(),
        CommandSchema::new("write")
            .positional("path", true, NonEmpty).variadic()
            .option(OptionSchema::new("content").short('c').takes_value(Any).required()),
        CommandSchema::new("restore").positional("recovery-path", true, NonEmpty)
            .positional("destination", false, Any),
        CommandSchema::new("recover")
            .positional("action", true, Literal("list".into()))
            .positional("path", false, NonEmpty)
            .argument_variant(0, "purge", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("purge".into()) },
                PositionalSchema { name: "path".into(), required: false, constraint: NonEmpty },
            ], false)
            .option(OptionSchema::new("older-than").takes_value(NonEmpty)
                .conflicts_with("retention").conflicts_with("all"))
            .option(OptionSchema::new("retention")
                .conflicts_with("older-than").conflicts_with("all"))
            .option(OptionSchema::new("all")
                .conflicts_with("older-than").conflicts_with("retention"))
            .option(OptionSchema::new("dry-run"))
            .option(OptionSchema::new("yes").short('y')),
        CommandSchema::new("config")
            .positional("action", true, Literal("list".into()))
            .argument_variant(0, "get", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("get".into()) },
                PositionalSchema { name: "key".into(), required: true, constraint: NonEmpty },
            ], false)
            .argument_variant(0, "set", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("set".into()) },
                PositionalSchema { name: "key".into(), required: true, constraint: NonEmpty },
                PositionalSchema { name: "value".into(), required: true, constraint: Any },
            ], false)
            .argument_variant(0, "unset", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("unset".into()) },
                PositionalSchema { name: "key".into(), required: true, constraint: NonEmpty },
            ], false),
        CommandSchema::new("env")
            .positional("action", true, Literal("list".into()))
            .argument_variant(0, "get", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("get".into()) },
                PositionalSchema { name: "name".into(), required: true, constraint: NonEmpty },
            ], false)
            .argument_variant(0, "set", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("set".into()) },
                PositionalSchema { name: "name".into(), required: true, constraint: NonEmpty },
                PositionalSchema { name: "value".into(), required: true, constraint: Any },
            ], false)
            .argument_variant(0, "unset", vec![
                PositionalSchema { name: "action".into(), required: true, constraint: Literal("unset".into()) },
                PositionalSchema { name: "name".into(), required: true, constraint: NonEmpty },
            ], false),
        CommandSchema::new("completions").positional("shell", false, Any),
    ];
    // Replace pipeline signatures where the primary CLI command has a broader
    // top-level grammar. Pipeline parsing retains its dedicated catalog.
    for schema in schemas {
        catalog.replace(schema).expect("built-in command schemas are valid");
    }
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;
    use ValueConstraint::*;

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
    fn nested_command_actions_have_action_specific_positional_contracts() {
        let catalog = builtin_command_catalog();
        for (tokens, expected_roles) in [
            (vec!["config", "set", "recovery.retention_days", "30"], vec!["action", "key", "value"]),
            (vec!["config", "get", "recovery.retention_days"], vec!["action", "key"]),
            (vec!["config", "unset", "recovery.retention_days"], vec!["action", "key"]),
            (vec!["config", "list"], vec!["action"]),
            (vec!["env", "set", "APP_MODE", "production"], vec!["action", "name", "value"]),
            (vec!["env", "get", "APP_MODE"], vec!["action", "name"]),
            (vec!["env", "unset", "APP_MODE"], vec!["action", "name"]),
            (vec!["env", "list"], vec!["action"]),
            (vec!["recover", "list", "."], vec!["action", "path"]),
            (vec!["recover", "purge", ".", "--older-than", "30d", "--yes"], vec!["action", "path"]),
        ] {
            let owned = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            let invocation = parse_command_tokens(&owned, &catalog)
                .unwrap_or_else(|diagnostics| panic!("{tokens:?}: {diagnostics:?}"));
            assert_eq!(
                invocation.arguments.iter().map(|argument| argument.name.as_str()).collect::<Vec<_>>(),
                expected_roles,
                "{tokens:?}"
            );
        }
    }

    #[test]
    fn resource_kind_prefixes_normalize_to_kind_options_and_preserve_argument_roles() {
        let catalog = builtin_command_catalog();
        for (tokens, expected_kind, expected_roles) in [
            (vec!["create", "file", "main.ts", "packages/"], "file", vec!["path", "path"]),
            (vec!["create", "dir", "packages/"], "directory", vec!["path"]),
            (vec!["copy", "file", "src/a.ts", "src/b.ts", "--to", "packages/"], "file", vec!["source", "source"]),
            (vec!["copy", "dir", "src/", "backup/"], "directory", vec!["source", "destination"]),
            (vec!["delete", "file", "obsolete.ts"], "file", vec!["path"]),
            (vec!["find", "dir", "needle", "src/"], "directory", vec!["query", "search-from"]),
            (vec!["list", "file", "src/"], "file", vec!["path"]),
        ] {
            let owned = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            let invocation = parse_command_tokens(&owned, &catalog)
                .unwrap_or_else(|diagnostics| panic!("{tokens:?}: {diagnostics:?}"));
            assert_eq!(
                invocation.arguments.iter().map(|argument| argument.name.as_str()).collect::<Vec<_>>(),
                expected_roles,
                "{tokens:?}"
            );
            assert_eq!(
                invocation.options.iter().find(|option| option.name == "kind")
                    .and_then(|option| option.value.as_deref()),
                Some(expected_kind),
                "{tokens:?}"
            );
        }
    }

    #[test]
    fn resource_kind_prefix_analysis_matches_token_invocations() {
        let catalog = builtin_command_catalog();
        for source in [
            "create file main.ts packages/",
            "copy dir src/ backup/",
            "copy file one.ts two.ts --to packages/",
            "find dir needle src/",
            "list file packages/",
        ] {
            let analysis = analyze_commands(source, &catalog);
            assert!(analysis.diagnostics.is_empty(), "{source}: {:?}", analysis.diagnostics);
            let tokens = source.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            let token_invocation = parse_command_tokens(&tokens, &catalog)
                .unwrap_or_else(|diagnostics| panic!("{source}: {diagnostics:?}"));
            assert_eq!(analysis.invocations[0].arguments, token_invocation.arguments, "{source}");
            assert_eq!(analysis.invocations[0].options, token_invocation.options, "{source}");
        }
    }

    #[test]
    fn resource_kind_prefix_and_kind_option_are_mutually_exclusive() {
        let catalog = builtin_command_catalog();
        let tokens = ["create", "file", "main.ts", "--kind", "file"]
            .map(str::to_owned);
        let diagnostics = parse_command_tokens(&tokens, &catalog).unwrap_err();
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.code == "SEM_DUPLICATE_RESOURCE_KIND"));
    }

    #[test]
    fn nested_action_source_analysis_matches_shell_token_validation() {
        let catalog = builtin_command_catalog();
        for source in [
            "config set recovery.retention_days 30",
            "config get recovery.retention_days",
            "env set APP_MODE production",
            "recover purge . --older-than 30d --yes",
        ] {
            let analysis = analyze_commands(source, &catalog);
            assert!(analysis.diagnostics.is_empty(), "{source}: {:?}", analysis.diagnostics);
            let tokens = source.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            let invocation = parse_command_tokens(&tokens, &catalog)
                .unwrap_or_else(|diagnostics| panic!("{source}: {diagnostics:?}"));
            let source_invocation = &analysis.invocations[0];
            assert_eq!(source_invocation.canonical_command, invocation.canonical_command, "{source}");
            assert_eq!(
                source_invocation.arguments.iter().map(|argument| (&argument.name, &argument.value)).collect::<Vec<_>>(),
                invocation.arguments.iter().map(|argument| (&argument.name, &argument.value)).collect::<Vec<_>>(),
                "{source}"
            );
            assert_eq!(
                source_invocation.options.iter().map(|option| (&option.name, &option.value)).collect::<Vec<_>>(),
                invocation.options.iter().map(|option| (&option.name, &option.value)).collect::<Vec<_>>(),
                "{source}"
            );
        }
    }

    #[test]
    fn recover_purge_rejects_conflicting_retention_scopes() {
        let catalog = builtin_command_catalog();
        for tokens in [
            vec!["recover", "purge", ".", "--all", "--retention"],
            vec!["recover", "purge", ".", "--all", "--older-than", "30d"],
            vec!["recover", "purge", ".", "--retention", "--older-than", "30d"],
        ] {
            let owned = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            assert!(parse_command_tokens(&owned, &catalog).is_err(), "{tokens:?}");
        }
    }

    #[test]
    fn nested_command_actions_reject_unknown_actions_and_invalid_arity() {
        let catalog = builtin_command_catalog();
        for tokens in [
            vec!["config", "delete", "key"],
            vec!["config", "set", "key"],
            vec!["config", "get", "key", "extra"],
            vec!["env", "delete", "NAME"],
            vec!["env", "set", "NAME"],
            vec!["env", "unset", "NAME", "extra"],
            vec!["recover", "unknown"],
            vec!["recover", "purge", ".", "--older-than"],
        ] {
            let owned = tokens.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>();
            assert!(parse_command_tokens(&owned, &catalog).is_err(), "{tokens:?}");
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
    fn source_text_and_shell_tokens_share_command_semantic_validation() {
        let catalog = builtin_command_catalog();
        let source = analyze_commands("copy src/ --to=target/ and write out.txt --content=hello", &catalog);
        assert!(source.diagnostics.is_empty(), "{:?}", source.diagnostics);
        assert_eq!(source.invocations.len(), 2);
        assert_eq!(source.invocations[0].options[0].value.as_deref(), Some("target/"));
        assert_eq!(source.invocations[1].options[0].value.as_deref(), Some("hello"));

        let tokenized = parse_command_tokens(
            &["copy".into(), "src/".into(), "--to=target/".into()],
            &catalog,
        ).unwrap();
        assert_eq!(source.invocations[0].canonical_command, tokenized.canonical_command);
        assert_eq!(source.invocations[0].arguments[0].value, tokenized.arguments[0].value);
        assert_eq!(source.invocations[0].options[0].value, tokenized.options[0].value);

        let invalid = analyze_commands("write out.txt", &catalog);
        assert!(invalid.diagnostics.iter().any(|diagnostic| diagnostic.code == "SEM_REQUIRED_OPTION"));
    }

    #[test]
    fn copy_and_move_assign_positional_destination_roles_without_host_inference() {
        let catalog = builtin_command_catalog();
        for command in ["copy", "move"] {
            let positional = parse_command_tokens(
                &[command.into(), "source".into(), "destination".into()], &catalog,
            ).unwrap();
            assert_eq!(positional.arguments.iter().map(|argument| argument.name.as_str()).collect::<Vec<_>>(),
                vec!["source", "destination"]);
            assert!(parse_command_tokens(&[command.into(), "source".into()], &catalog).is_err());

            let option_destination = parse_command_tokens(
                &[command.into(), "one".into(), "two".into(), "--to".into(), "destination".into()],
                &catalog,
            ).unwrap();
            assert_eq!(option_destination.arguments.len(), 2);
            assert!(option_destination.arguments.iter().all(|argument| argument.name == "source"));
            assert_eq!(option_destination.options[0].value.as_deref(), Some("destination"));
        }
    }

    #[test]
    fn resource_kind_is_a_provider_defined_option_across_resource_commands() {
        let catalog = builtin_command_catalog();
        for (command, args) in [
            ("create", vec!["create", "jobs", "--kind", "queue_record"]),
            ("copy", vec!["copy", "jobs/1", "backup/1", "--kind", "queue_record"]),
            ("move", vec!["move", "jobs/1", "backup/1", "--kind", "queue_record"]),
            ("delete", vec!["delete", "jobs/1", "--kind", "queue_record"]),
            ("find", vec!["find", "running", ".", "--kind", "queue_record"]),
            ("list", vec!["list", ".", "--kind", "queue_record"]),
        ] {
            let parsed = parse_command_tokens(
                &args.iter().map(|value| (*value).to_owned()).collect::<Vec<_>>(), &catalog,
            ).unwrap_or_else(|diagnostics| panic!("{command}: {diagnostics:?}"));
            assert_eq!(parsed.options.iter().find(|option| option.name == "kind")
                .and_then(|option| option.value.as_deref()), Some("queue_record"));
        }
    }

    #[test]
    fn primary_catalog_validates_options_and_separates_option_values() {
        let catalog = builtin_command_catalog();
        let invocation = parse_command_tokens(
            &["copy".into(), "src/".into(), "-t".into(), "target/".into()],
            &catalog,
        ).unwrap();
        assert_eq!(invocation.canonical_command, "copy");
        assert_eq!(invocation.arguments.len(), 1);
        assert_eq!(invocation.arguments[0].name, "source");
        assert_eq!(invocation.options[0].name, "to");
        assert_eq!(invocation.options[0].value.as_deref(), Some("target/"));

        let inline = parse_command_tokens(
            &["write".into(), "a.txt".into(), "--content=hello".into()],
            &catalog,
        ).unwrap();
        assert_eq!(inline.options[0].value.as_deref(), Some("hello"));

        let missing = parse_command_tokens(&["write".into(), "a.txt".into()], &catalog).unwrap_err();
        assert!(missing.iter().any(|diagnostic| diagnostic.code == "SEM_REQUIRED_OPTION"));

        let unknown = parse_command_tokens(
            &["find".into(), "needle".into(), "--recursive".into()],
            &catalog,
        ).unwrap_err();
        assert!(unknown.iter().any(|diagnostic| diagnostic.code == "SEM_UNKNOWN_COMMAND_OPTION"));

        let duplicate = parse_command_tokens(
            &["copy".into(), "src/".into(), "--to".into(), "a/".into(), "-t".into(), "b/".into()],
            &catalog,
        ).unwrap_err();
        assert!(duplicate.iter().any(|diagnostic| diagnostic.code == "SEM_DUPLICATE_OPTION"));
    }

    #[test]
    fn command_schema_rejects_ambiguous_positional_variant_conditions() {
        let mut catalog = CommandCatalog::default();
        let duplicate = CommandSchema::new("copy")
            .option(OptionSchema::new("to").takes_value(NonEmpty))
            .positional_variant("to", true, vec![
                PositionalSchema { name: "source".into(), required: true, constraint: NonEmpty },
            ], true)
            .positional_variant("to", true, vec![
                PositionalSchema { name: "item".into(), required: true, constraint: NonEmpty },
            ], true);
        assert!(catalog.register(duplicate).unwrap_err().contains("duplicate positional variant"));
    }

    #[test]
    fn option_schema_registration_rejects_ambiguous_contracts() {
        let mut catalog = CommandCatalog::default();
        let duplicate_short = CommandSchema::new("build")
            .option(OptionSchema::new("force").short('f'))
            .option(OptionSchema::new("fast").short('f'));
        assert!(catalog.register(duplicate_short).is_err());

        let unknown_conflict = CommandSchema::new("build")
            .option(OptionSchema::new("dry-run").conflicts_with("missing"));
        assert!(catalog.register(unknown_conflict).is_err());

        let aliases = CommandSchema::new("build")
            .option(OptionSchema::new("output").alias("out").takes_value(Any));
        catalog.register(aliases).unwrap();
        let parsed = parse_command_tokens(
            &["build".into(), "--out=result.bin".into()],
            &catalog,
        ).unwrap();
        assert_eq!(parsed.options[0].name, "output");
        assert_eq!(parsed.options[0].value.as_deref(), Some("result.bin"));

        catalog.register(
            CommandSchema::new("tag")
                .positional("resource", true, Any)
                .option(OptionSchema::new("include").takes_value(NonEmpty).repeatable())
        ).unwrap();
        let repeated = parse_command_tokens(
            &["tag".into(), "resource".into(), "--include".into(), "one".into(),
              "--include".into(), "two".into()],
            &catalog,
        ).unwrap();
        assert_eq!(repeated.options.len(), 2);
        assert_eq!(repeated.options[0].value.as_deref(), Some("one"));
        assert_eq!(repeated.options[1].value.as_deref(), Some("two"));
    }

    #[test]
    fn omitted_options_are_normalized_with_validated_defaults() {
        let mut catalog = CommandCatalog::default();
        catalog.register(
            CommandSchema::new("build")
                .positional("source", true, NonEmpty)
                .option(OptionSchema::new("target").takes_value(NonEmpty).default_value("native"))
                .option(OptionSchema::new("release"))
        ).unwrap();

        let invocation = parse_command_tokens(&["build".into(), "src/".into()], &catalog).unwrap();
        assert_eq!(invocation.options.len(), 1);
        assert_eq!(invocation.options[0].name, "target");
        assert_eq!(invocation.options[0].value.as_deref(), Some("native"));
        assert_eq!(invocation.options[0].range, invocation.range);

        let explicit = parse_command_tokens(
            &["build".into(), "src/".into(), "--target=wasm".into()], &catalog,
        ).unwrap();
        assert_eq!(explicit.options.len(), 1);
        assert_eq!(explicit.options[0].value.as_deref(), Some("wasm"));
    }

    #[test]
    fn defaulted_options_participate_in_conflict_validation() {
        let mut catalog = CommandCatalog::default();
        catalog.register(
            CommandSchema::new("deploy")
                .option(OptionSchema::new("environment").takes_value(NonEmpty).default_value("production").conflicts_with("local"))
                .option(OptionSchema::new("local"))
        ).unwrap();

        let diagnostics = parse_command_tokens(
            &["deploy".into(), "--local".into()], &catalog,
        ).unwrap_err();
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.code == "SEM_CONFLICTING_OPTIONS"));
    }

    #[test]
    fn schema_rejects_invalid_option_defaults() {
        let mut catalog = CommandCatalog::default();
        assert!(catalog.register(
            CommandSchema::new("build")
                .option(OptionSchema::new("release").default_value("true"))
        ).is_err());
        assert!(catalog.register(
            CommandSchema::new("build")
                .option(OptionSchema::new("jobs").takes_value(UnsignedInteger).default_value("many"))
        ).is_err());
    }

    #[test]
    fn option_contracts_enforce_value_arity_and_conflicts() {
        let mut catalog = CommandCatalog::default();
        catalog.register(
            CommandSchema::new("deploy")
                .positional("target", true, NonEmpty)
                .option(OptionSchema::new("region").short('r').takes_value(NonEmpty).required())
                .option(OptionSchema::new("dry-run").conflicts_with("force"))
                .option(OptionSchema::new("force"))
        ).unwrap();

        let missing_value = parse_command_tokens(
            &["deploy".into(), "production".into(), "--region".into()],
            &catalog,
        ).unwrap_err();
        assert!(missing_value.iter().any(|diagnostic| diagnostic.code == "SEM_OPTION_VALUE_REQUIRED"));

        let conflicts = parse_command_tokens(
            &["deploy".into(), "production".into(), "-r=eu".into(), "--dry-run".into(), "--force".into()],
            &catalog,
        ).unwrap_err();
        assert!(conflicts.iter().any(|diagnostic| diagnostic.code == "SEM_CONFLICTING_OPTIONS"));

        let terminator = parse_command_tokens(
            &["deploy".into(), "production".into(), "--region".into(), "eu".into(), "--".into(), "--literal".into()],
            &catalog,
        ).unwrap_err();
        assert!(terminator.iter().any(|diagnostic| diagnostic.code == "SEM_COMMAND_ARITY"));
        assert!(!terminator.iter().any(|diagnostic| diagnostic.code == "SEM_UNKNOWN_COMMAND_OPTION"));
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
