//! Versioned language frontend contracts and isolated project profiles.
//!
//! The registry stores native Rust frontend implementations. A resolved
//! profile is an immutable snapshot: resolving another project never mutates
//! an existing profile or its frontend instances.

use crate::{
    AstDocument, CompletionContext, CompletionItem, Document, HoverInfo, LanguageService,
    LexResult, CommandCatalog,
};
use serde::{Deserialize, Serialize};
use ir::{DialectDescriptor, DialectRegistry, IrDiagnostic, ProgramModule};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

/// Semantic version used by language and syntax contracts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LanguageVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl LanguageVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self { major, minor, patch }
    }
}

impl fmt::Display for LanguageVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// An exact dependency on another language contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageDependency {
    pub language_id: String,
    pub syntax_version: LanguageVersion,
    pub semantic_version: LanguageVersion,
}

/// Serializable metadata describing one independently implemented language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageDescriptor {
    /// Stable reverse-domain or package-style identifier, e.g. `bro.native`.
    pub id: String,
    pub display_name: String,
    pub syntax_version: LanguageVersion,
    pub semantic_version: LanguageVersion,
    #[serde(default)]
    pub features: BTreeSet<String>,
    #[serde(default)]
    pub entry_conventions: Vec<String>,
    /// Required dialect IDs mapped to exact dialect contract versions.
    #[serde(default)]
    pub required_dialects: BTreeMap<String, u32>,
    #[serde(default)]
    pub dependencies: Vec<LanguageDependency>,
    pub documentation: Option<String>,
}

impl LanguageDescriptor {
    /// Validate metadata before it enters a host registry.
    pub fn validate(&self) -> Result<(), LanguageRegistryError> {
        if !valid_identifier(&self.id) {
            return Err(LanguageRegistryError::new(
                "LANG_INVALID_ID",
                format!("invalid language identifier '{}'", self.id),
            ));
        }
        if self.display_name.trim().is_empty() {
            return Err(LanguageRegistryError::new(
                "LANG_EMPTY_DISPLAY_NAME",
                format!("language '{}' has an empty display name", self.id),
            ));
        }
        let mut dependencies = BTreeSet::new();
        for dependency in &self.dependencies {
            if !valid_identifier(&dependency.language_id) {
                return Err(LanguageRegistryError::new(
                    "LANG_INVALID_DEPENDENCY_ID",
                    format!("language '{}' declares invalid dependency '{}'", self.id, dependency.language_id),
                ));
            }
            if dependency.language_id == self.id {
                return Err(LanguageRegistryError::new(
                    "LANG_SELF_DEPENDENCY",
                    format!("language '{}' cannot depend on itself", self.id),
                ));
            }
            if !dependencies.insert(dependency.language_id.as_str()) {
                return Err(LanguageRegistryError::new(
                    "LANG_DUPLICATE_DEPENDENCY",
                    format!("language '{}' declares dependency '{}' more than once", self.id, dependency.language_id),
                ));
            }
        }
        for (dialect, version) in &self.required_dialects {
            if !valid_identifier(dialect) {
                return Err(LanguageRegistryError::new(
                    "LANG_INVALID_DIALECT_ID",
                    format!("language '{}' requires invalid dialect identifier '{dialect}'", self.id),
                ));
            }
            if *version == 0 {
                return Err(LanguageRegistryError::new(
                    "LANG_INVALID_DIALECT_VERSION",
                    format!("language '{}' requires dialect '{}' with invalid version 0", self.id, dialect),
                ));
            }
        }
        if self.features.iter().any(|feature| feature.trim().is_empty())
            || self.entry_conventions.iter().any(|entry| entry.trim().is_empty())
        {
            return Err(LanguageRegistryError::new(
                "LANG_EMPTY_CONTRACT_VALUE",
                format!("language '{}' contains an empty feature or entry convention", self.id),
            ));
        }
        Ok(())
    }
}

/// Language-neutral frontend contract consumed by CLI, editor, and build hosts.
///
/// Frontends own their grammar and semantics. The host owns selection, profile
/// isolation, compiler choice, execution, and runtime lifecycle.
pub trait LanguageFrontend: Send + Sync {
    fn descriptor(&self) -> &LanguageDescriptor;

    /// Syntax contracts contributed by this language package. The default is
    /// empty so existing independent frontends do not inherit Bro commands.
    fn command_catalog(&self) -> CommandCatalog { CommandCatalog::default() }

    /// Tokenize source while retaining exact UTF-8 byte ranges.
    fn lex(&self, source: &str) -> LexResult;

    /// Parse source into the frontend's language-specific syntax document.
    fn parse(&self, source: &str) -> Document;

    /// Build a serializable AST without imposing host or provider semantics.
    fn ast(&self, source: &str) -> AstDocument;

    /// Run semantic analysis over the parsed source document.
    fn analyze(&self, source: &str) -> Document;

    /// Lower analyzed source into Bro's semantic ProgramIR. Frontends that
    /// only provide editor or command-language services may leave this
    /// unsupported; hosts must never infer an IR from syntax they cannot lower.
    fn lower(&self, _source: &str) -> Result<ProgramModule, LanguageLoweringError> {
        Err(LanguageLoweringError::Unsupported {
            language_id: self.descriptor().id.clone(),
        })
    }
    fn complete(
        &self,
        source: &str,
        offset: usize,
        context: &CompletionContext,
    ) -> Vec<CompletionItem>;
    fn hover(&self, source: &str, offset: usize) -> Option<HoverInfo>;
}

/// Adapter exposing the built-in Bro language service through the same
/// replaceable frontend contract used by independently authored languages.
#[derive(Debug, Clone)]
pub struct BuiltinLanguageFrontend {
    descriptor: LanguageDescriptor,
    service: LanguageService,
}

impl BuiltinLanguageFrontend {
    pub fn new(descriptor: LanguageDescriptor) -> Result<Self, LanguageRegistryError> {
        descriptor.validate()?;
        Ok(Self { descriptor, service: LanguageService })
    }

    pub fn bro() -> Self {
        Self::new(LanguageDescriptor {
            id: "bro.native".to_owned(),
            display_name: "Bro Native".to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
            features: ["pipelines", "where-expressions", "resource-commands"]
                .into_iter().map(str::to_owned).collect(),
            entry_conventions: vec!["command-pipeline".to_owned()],
            required_dialects: BTreeMap::new(),
            dependencies: Vec::new(),
            documentation: Some("https://github.com/the-mindful-dude/bro".to_owned()),
        }).expect("built-in language descriptor is valid")
    }
}

impl LanguageFrontend for BuiltinLanguageFrontend {
    fn descriptor(&self) -> &LanguageDescriptor { &self.descriptor }

    fn command_catalog(&self) -> CommandCatalog { crate::builtin_command_catalog() }

    fn lex(&self, source: &str) -> LexResult {
        crate::lex(source)
    }

    fn parse(&self, source: &str) -> Document {
        crate::parse(source)
    }

    fn ast(&self, source: &str) -> AstDocument {
        crate::parse_ast(source)
    }

    fn analyze(&self, source: &str) -> Document {
        self.service.analyze(source)
    }

    fn complete(
        &self,
        source: &str,
        offset: usize,
        context: &CompletionContext,
    ) -> Vec<CompletionItem> {
        self.service.complete_with_context(source, offset, context)
    }

    fn hover(&self, source: &str, offset: usize) -> Option<HoverInfo> {
        self.service.hover(source, offset)
    }
}

/// Deterministic native frontend registry. Registration never replaces an
/// existing implementation implicitly.
#[derive(Default, Clone)]
pub struct LanguageRegistry {
    frontends: BTreeMap<String, Arc<dyn LanguageFrontend>>,
    dialects: DialectRegistry,
}

impl LanguageRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(
        &mut self,
        frontend: Arc<dyn LanguageFrontend>,
    ) -> Result<(), LanguageRegistryError> {
        let descriptor = frontend.descriptor();
        descriptor.validate()?;
        if self.frontends.contains_key(&descriptor.id) {
            return Err(LanguageRegistryError::new(
                "LANG_DUPLICATE_REGISTRATION",
                format!("language '{}' is already registered", descriptor.id),
            ));
        }
        self.frontends.insert(descriptor.id.clone(), frontend);
        Ok(())
    }

    /// Explicit replacement is separate from registration so host policy is
    /// visible at the call site.
    pub fn replace(
        &mut self,
        frontend: Arc<dyn LanguageFrontend>,
    ) -> Result<Option<Arc<dyn LanguageFrontend>>, LanguageRegistryError> {
        let descriptor = frontend.descriptor();
        descriptor.validate()?;
        Ok(self.frontends.insert(descriptor.id.clone(), frontend))
    }

    /// Register a versioned IR dialect required by one or more language frontends.
    /// Duplicate registration is rejected; replacement requires a new host registry.
    pub fn register_dialect(&mut self, descriptor: DialectDescriptor) -> Result<(), LanguageRegistryError> {
        self.dialects.register(descriptor).map_err(|error| {
            LanguageRegistryError::new("LANG_DIALECT_REGISTRATION_FAILED", error.to_string())
        })
    }

    pub fn get(&self, language_id: &str) -> Option<&Arc<dyn LanguageFrontend>> {
        self.frontends.get(language_id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.frontends.keys().map(String::as_str)
    }

    /// Resolve requested languages and their exact-version dependencies into
    /// an isolated immutable profile. Dependency traversal and profile ordering
    /// are deterministic because identifiers are stored in ordered maps.
    pub fn resolve(
        &self,
        requested: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<LanguageProfile, LanguageRegistryError> {
        let mut selected = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        for id in requested {
            self.resolve_one(id.as_ref(), &mut visiting, &mut selected)?;
        }
        Ok(LanguageProfile { frontends: selected, dialects: self.dialects.clone() })
    }

    fn resolve_one(
        &self,
        id: &str,
        visiting: &mut BTreeSet<String>,
        selected: &mut BTreeMap<String, Arc<dyn LanguageFrontend>>,
    ) -> Result<(), LanguageRegistryError> {
        if selected.contains_key(id) { return Ok(()); }
        let frontend = self.frontends.get(id).ok_or_else(|| LanguageRegistryError::new(
            "LANG_NOT_REGISTERED",
            format!("language '{id}' is not registered"),
        ))?;
        for (dialect_id, required_version) in &frontend.descriptor().required_dialects {
            let Some(dialect) = self.dialects.get(dialect_id) else {
                return Err(LanguageRegistryError::new(
                    "LANG_DIALECT_NOT_REGISTERED",
                    format!("language '{id}' requires unregistered dialect '{dialect_id}' version {required_version}"),
                ));
            };
            if dialect.contract_version != *required_version {
                return Err(LanguageRegistryError::new(
                    "LANG_DIALECT_VERSION_MISMATCH",
                    format!("language '{id}' requires dialect '{dialect_id}' version {required_version}, but version {} is registered", dialect.contract_version),
                ));
            }
        }
        if !visiting.insert(id.to_owned()) {
            return Err(LanguageRegistryError::new(
                "LANG_DEPENDENCY_CYCLE",
                format!("language dependency cycle includes '{id}'"),
            ));
        }

        for dependency in &frontend.descriptor().dependencies {
            let dependency_frontend = self.frontends.get(&dependency.language_id).ok_or_else(|| {
                LanguageRegistryError::new(
                    "LANG_MISSING_DEPENDENCY",
                    format!("language '{id}' requires unregistered language '{}'", dependency.language_id),
                )
            })?;
            let actual = dependency_frontend.descriptor();
            if actual.syntax_version != dependency.syntax_version
                || actual.semantic_version != dependency.semantic_version
            {
                return Err(LanguageRegistryError::new(
                    "LANG_INCOMPATIBLE_DEPENDENCY",
                    format!(
                        "language '{id}' requires '{}@syntax-{} semantic-{}', found syntax-{} semantic-{}",
                        dependency.language_id, dependency.syntax_version, dependency.semantic_version,
                        actual.syntax_version, actual.semantic_version,
                    ),
                ));
            }
            self.resolve_one(&dependency.language_id, visiting, selected)?;
        }

        visiting.remove(id);
        selected.insert(id.to_owned(), Arc::clone(frontend));
        Ok(())
    }
}

/// Immutable set of frontends selected for one project or analysis session.
#[derive(Clone, Default)]
pub struct LanguageProfile {
    frontends: BTreeMap<String, Arc<dyn LanguageFrontend>>,
    dialects: DialectRegistry,
}

impl fmt::Debug for LanguageProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("LanguageProfile")
            .field("languages", &self.frontends.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl LanguageProfile {
    pub fn get(&self, language_id: &str) -> Option<&Arc<dyn LanguageFrontend>> {
        self.frontends.get(language_id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.frontends.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize { self.frontends.len() }
    pub fn is_empty(&self) -> bool { self.frontends.is_empty() }

    /// Lower source with the selected frontend and verify its output before
    /// exposing it to compiler passes. This is the host-facing boundary
    /// between language-specific semantics and the language-neutral IR.
    pub fn lower(&self, language_id: &str, source: &str) -> Result<ProgramModule, LanguageLoweringError> {
        let frontend = self.frontends.get(language_id).ok_or_else(|| {
            LanguageLoweringError::LanguageNotSelected { language_id: language_id.to_owned() }
        })?;
        let module = frontend.lower(source)?;
        let diagnostics = module.verify_with_dialects(&self.dialects);
        if diagnostics.is_empty() { Ok(module) } else { Err(LanguageLoweringError::InvalidIr(diagnostics)) }
    }

    /// Compose command syntax from the selected language packages. Conflicting
    /// command names and aliases are rejected instead of depending on package
    /// registration order. Hosts can apply explicit overrides separately.
    pub fn command_catalog(&self) -> Result<CommandCatalog, LanguageRegistryError> {
        let mut catalog = CommandCatalog::default();
        for (language_id, frontend) in &self.frontends {
            let contributed = frontend.command_catalog();
            for schema in contributed.schemas() {
                catalog.register(schema.clone()).map_err(|error| LanguageRegistryError::new(
                    "LANG_COMMAND_CONFLICT",
                    format!("language '{language_id}' contributes an incompatible command contract: {error}"),
                ))?;
            }
        }
        Ok(catalog)
    }

    /// Apply deliberate host-owned replacements after language composition.
    /// This keeps override policy explicit and independent from registration
    /// order while allowing project-specific command adapters.
    pub fn command_catalog_with_overrides(
        &self,
        overrides: &CommandCatalog,
    ) -> Result<CommandCatalog, LanguageRegistryError> {
        let mut catalog = self.command_catalog()?;
        for schema in overrides.schemas() {
            catalog.replace(schema.clone()).map_err(|error| LanguageRegistryError::new(
                "LANG_COMMAND_OVERRIDE_INVALID", error,
            ))?;
        }
        Ok(catalog)
    }
}

/// Failure while a frontend lowers source into the shared semantic IR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageLoweringError {
    Unsupported { language_id: String },
    LanguageNotSelected { language_id: String },
    Frontend { code: String, message: String },
    InvalidIr(Vec<IrDiagnostic>),
}

impl fmt::Display for LanguageLoweringError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { language_id } => write!(formatter, "language '{language_id}' does not implement ProgramIR lowering"),
            Self::LanguageNotSelected { language_id } => write!(formatter, "language '{language_id}' is not selected in this profile"),
            Self::Frontend { code, message } => write!(formatter, "{code}: {message}"),
            Self::InvalidIr(diagnostics) => write!(formatter, "frontend produced invalid ProgramIR ({} diagnostic(s))", diagnostics.len()),
        }
    }
}

impl std::error::Error for LanguageLoweringError {}

/// Stable machine-readable registry or resolution failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageRegistryError {
    pub code: &'static str,
    pub message: String,
}

impl LanguageRegistryError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl fmt::Display for LanguageRegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for LanguageRegistryError {}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment.as_bytes()[0].is_ascii_lowercase()
                && segment.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::PROGRAM_IR_SCHEMA_VERSION;

    fn descriptor(id: &str) -> LanguageDescriptor {
        LanguageDescriptor {
            id: id.to_owned(),
            display_name: id.to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
            features: BTreeSet::new(),
            entry_conventions: vec!["source".to_owned()],
            required_dialects: BTreeMap::new(),
            dependencies: Vec::new(),
            documentation: None,
        }
    }

    #[derive(Clone)]
    struct TestFrontend {
        descriptor: LanguageDescriptor,
        commands: CommandCatalog,
        invalid_lowering: bool,
        lowered_module: Option<ProgramModule>,
    }

    impl LanguageFrontend for TestFrontend {
        fn descriptor(&self) -> &LanguageDescriptor { &self.descriptor }
        fn command_catalog(&self) -> CommandCatalog { self.commands.clone() }
        fn lower(&self, _source: &str) -> Result<ProgramModule, LanguageLoweringError> {
            let mut module = self.lowered_module.clone().unwrap_or_else(|| ProgramModule::new("frontend.test"));
            if self.invalid_lowering { module.schema_version = PROGRAM_IR_SCHEMA_VERSION + 1; }
            Ok(module)
        }
        fn lex(&self, source: &str) -> LexResult { crate::lex(source) }
        fn parse(&self, source: &str) -> Document { crate::parse(source) }
        fn ast(&self, source: &str) -> AstDocument { crate::parse_ast(source) }
        fn analyze(&self, source: &str) -> Document { LanguageService.analyze(source) }
        fn complete(&self, source: &str, offset: usize, context: &CompletionContext) -> Vec<CompletionItem> {
            LanguageService.complete_with_context(source, offset, context)
        }
        fn hover(&self, source: &str, offset: usize) -> Option<HoverInfo> {
            LanguageService.hover(source, offset)
        }
    }

    fn frontend(descriptor: LanguageDescriptor) -> Arc<dyn LanguageFrontend> {
        Arc::new(TestFrontend { descriptor, commands: CommandCatalog::default(), invalid_lowering: false, lowered_module: None })
    }

    fn frontend_with_commands(
        descriptor: LanguageDescriptor,
        commands: CommandCatalog,
    ) -> Arc<dyn LanguageFrontend> {
        Arc::new(TestFrontend { descriptor, commands, invalid_lowering: false, lowered_module: None })
    }

    fn frontend_lowering_module(descriptor: LanguageDescriptor, module: ProgramModule) -> Arc<dyn LanguageFrontend> {
        Arc::new(TestFrontend {
            descriptor,
            commands: CommandCatalog::default(),
            invalid_lowering: false,
            lowered_module: Some(module),
        })
    }

    #[test]
    fn language_resolution_requires_exact_registered_dialect_contracts() {
        let mut invalid = descriptor("sample.invalid-dialect-language");
        invalid.required_dialects.insert("sample.effects".into(), 0);
        assert_eq!(invalid.validate().unwrap_err().code, "LANG_INVALID_DIALECT_VERSION");
        let mut language_descriptor = descriptor("sample.dialect-language");
        language_descriptor.required_dialects.insert("sample.effects".into(), 3);
        let mut registry = LanguageRegistry::new();
        registry.register(frontend(language_descriptor)).unwrap();
        let missing = registry.resolve(["sample.dialect-language"]).unwrap_err();
        assert_eq!(missing.code, "LANG_DIALECT_NOT_REGISTERED");

        registry.register_dialect(DialectDescriptor {
            id: "sample.effects".into(),
            contract_version: 2,
            operations: vec![ir::DialectOperation {
                id: "emit".into(),
                operands: vec![],
                result: None,
                effects: BTreeSet::new(),
                required_attributes: BTreeMap::new(),
            }],
        }).unwrap();
        let mismatch = registry.resolve(["sample.dialect-language"]).unwrap_err();
        assert_eq!(mismatch.code, "LANG_DIALECT_VERSION_MISMATCH");

        let mut exact_registry = LanguageRegistry::new();
        let mut descriptor = descriptor("sample.dialect-language");
        descriptor.required_dialects.insert("sample.effects".into(), 3);
        exact_registry.register(frontend(descriptor)).unwrap();
        exact_registry.register_dialect(DialectDescriptor {
            id: "sample.effects".into(),
            contract_version: 3,
            operations: vec![ir::DialectOperation {
                id: "emit".into(),
                operands: vec![],
                result: None,
                effects: BTreeSet::new(),
                required_attributes: BTreeMap::new(),
            }],
        }).unwrap();
        assert!(exact_registry.resolve(["sample.dialect-language"]).is_ok());
    }

    #[test]
    fn language_profile_verifies_frontend_lowering_with_selected_dialect_registry() {
        let dialect = DialectDescriptor {
            id: "sample.compute".into(),
            contract_version: 4,
            operations: vec![ir::DialectOperation {
                id: "double".into(),
                operands: vec![ir::IrType::I64],
                result: Some(ir::IrType::I64),
                effects: BTreeSet::new(),
                required_attributes: BTreeMap::new(),
            }],
        };
        let mut module = ProgramModule::new("dialect.module");
        module.functions.push(ir::Function {
            id: "fn.main".into(),
            name: "main".into(),
            visibility: ir::Visibility::Public,
            parameters: vec![ir::FunctionParameter { name: "input".into(), ty: ir::IrType::I64 }],
            result_type: ir::IrType::I64,
            effects: BTreeSet::new(),
            entry: ir::BlockId("entry".into()),
            blocks: vec![ir::Block {
                id: ir::BlockId("entry".into()),
                parameters: vec![ir::ValueDefinition { id: ir::ValueId("v.input".into()), ty: ir::IrType::I64 }],
                instructions: vec![ir::Instruction {
                    result: Some(ir::ValueDefinition { id: ir::ValueId("v.output".into()), ty: ir::IrType::I64 }),
                    operation: ir::InstructionKind::Dialect {
                        dialect: "sample.compute".into(),
                        dialect_version: 4,
                        operation: "double".into(),
                        attributes: BTreeMap::new(),
                    },
                    operands: vec![ir::ValueId("v.input".into())],
                    source: None,
                }],
                terminator: Some(ir::BlockTerminator {
                    operation: ir::TerminatorKind::Return { value: Some(ir::ValueId("v.output".into())) },
                    source: None,
                }),
                source: None,
            }],
            source: None,
        });
        let mut descriptor = descriptor("sample.frontend");
        descriptor.required_dialects.insert("sample.compute".into(), 4);
        let mut registry = LanguageRegistry::new();
        registry.register(frontend_lowering_module(descriptor, module.clone())).unwrap();
        registry.register_dialect(dialect).unwrap();
        let profile = registry.resolve(["sample.frontend"]).unwrap();
        assert_eq!(profile.lower("sample.frontend", "input").unwrap(), module);
    }

    #[test]
    fn registration_rejects_duplicate_and_invalid_language_ids() {
        let mut registry = LanguageRegistry::new();
        registry.register(frontend(descriptor("sample.lang"))).unwrap();
        let duplicate = registry.register(frontend(descriptor("sample.lang"))).unwrap_err();
        assert_eq!(duplicate.code, "LANG_DUPLICATE_REGISTRATION");

        let invalid = registry.register(frontend(descriptor("Sample"))).unwrap_err();
        assert_eq!(invalid.code, "LANG_INVALID_ID");
    }

    #[test]
    fn profiles_resolve_exact_dependencies_without_mutating_registry_or_other_profiles() {
        let mut registry = LanguageRegistry::new();
        registry.register(frontend(descriptor("base.lang"))).unwrap();

        let mut app = descriptor("app.lang");
        app.dependencies.push(LanguageDependency {
            language_id: "base.lang".to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
        });
        registry.register(frontend(app)).unwrap();

        let first = registry.resolve(["app.lang"]).unwrap();
        let second = registry.resolve(["base.lang"]).unwrap();
        assert_eq!(first.ids().collect::<Vec<_>>(), vec!["app.lang", "base.lang"]);
        assert_eq!(second.ids().collect::<Vec<_>>(), vec!["base.lang"]);
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 1);
        assert_eq!(registry.ids().collect::<Vec<_>>(), vec!["app.lang", "base.lang"]);
    }

    #[test]
    fn resolution_rejects_missing_and_incompatible_dependencies() {
        let mut registry = LanguageRegistry::new();
        let mut app = descriptor("app.lang");
        app.dependencies.push(LanguageDependency {
            language_id: "missing.lang".to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
        });
        registry.register(frontend(app)).unwrap();
        assert_eq!(registry.resolve(["app.lang"]).unwrap_err().code, "LANG_MISSING_DEPENDENCY");

        let mut registry = LanguageRegistry::new();
        registry.register(frontend(descriptor("base.lang"))).unwrap();
        let mut app = descriptor("app.lang");
        app.dependencies.push(LanguageDependency {
            language_id: "base.lang".to_owned(),
            syntax_version: LanguageVersion::new(2, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
        });
        registry.register(frontend(app)).unwrap();
        assert_eq!(registry.resolve(["app.lang"]).unwrap_err().code, "LANG_INCOMPATIBLE_DEPENDENCY");
    }

    #[test]
    fn resolution_rejects_dependency_cycles() {
        let mut registry = LanguageRegistry::new();
        let mut a = descriptor("a.lang");
        a.dependencies.push(LanguageDependency {
            language_id: "b.lang".to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
        });
        let mut b = descriptor("b.lang");
        b.dependencies.push(LanguageDependency {
            language_id: "a.lang".to_owned(),
            syntax_version: LanguageVersion::new(1, 0, 0),
            semantic_version: LanguageVersion::new(1, 0, 0),
        });
        registry.register(frontend(a)).unwrap();
        registry.register(frontend(b)).unwrap();
        assert_eq!(registry.resolve(["a.lang"]).unwrap_err().code, "LANG_DEPENDENCY_CYCLE");
    }

    #[test]
    fn language_profiles_compose_command_catalogs_and_reject_collisions() {
        let mut registry = LanguageRegistry::new();
        let mut first_commands = CommandCatalog::default();
        first_commands.register(crate::CommandSchema::new("inspect").alias("show")).unwrap();
        registry.register(frontend_with_commands(descriptor("tools.inspect"), first_commands)).unwrap();

        let mut second_commands = CommandCatalog::default();
        second_commands.register(crate::CommandSchema::new("publish")).unwrap();
        registry.register(frontend_with_commands(descriptor("tools.publish"), second_commands)).unwrap();

        let profile = registry.resolve(["tools.inspect", "tools.publish"]).unwrap();
        let composed = profile.command_catalog().unwrap();
        assert_eq!(composed.get("show").unwrap().name, "inspect");
        assert_eq!(composed.get("publish").unwrap().name, "publish");

        let mut overrides = CommandCatalog::default();
        overrides.register(crate::CommandSchema::new("inspect").alias("view")).unwrap();
        let replaced = profile.command_catalog_with_overrides(&overrides).unwrap();
        assert!(replaced.get("show").is_none());
        assert_eq!(replaced.get("view").unwrap().name, "inspect");
    }

    #[test]
    fn language_profile_command_conflicts_are_independent_of_registration_order() {
        let mut registry = LanguageRegistry::new();
        for id in ["tools.alpha", "tools.beta"] {
            let mut commands = CommandCatalog::default();
            commands.register(crate::CommandSchema::new("inspect")).unwrap();
            registry.register(frontend_with_commands(descriptor(id), commands)).unwrap();
        }
        let error = registry.resolve(["tools.alpha", "tools.beta"]).unwrap()
            .command_catalog().unwrap_err();
        assert_eq!(error.code, "LANG_COMMAND_CONFLICT");
        assert!(error.message.contains("inspect"));
    }

    #[test]
    fn profile_lowering_verifies_frontend_ir_and_reports_unsupported_frontends() {
        let mut registry = LanguageRegistry::new();
        registry.register(frontend(descriptor("test.lowerer"))).unwrap();
        let profile = registry.resolve(["test.lowerer"]).unwrap();
        let module = profile.lower("test.lowerer", "source").unwrap();
        assert_eq!(module.id, "frontend.test");
        assert!(matches!(profile.lower("not.selected", "source"), Err(LanguageLoweringError::LanguageNotSelected { .. })));

        let mut invalid_registry = LanguageRegistry::new();
        invalid_registry.register(Arc::new(TestFrontend {
            descriptor: descriptor("test.invalid"),
            commands: CommandCatalog::default(),
            invalid_lowering: true,
            lowered_module: None,
        })).unwrap();
        let invalid_profile = invalid_registry.resolve(["test.invalid"]).unwrap();
        assert!(matches!(invalid_profile.lower("test.invalid", "source"),
            Err(LanguageLoweringError::InvalidIr(diagnostics)) if diagnostics.iter().any(|d| d.code == "IR_UNSUPPORTED_SCHEMA")));

        let mut builtin_registry = LanguageRegistry::new();
        builtin_registry.register(Arc::new(BuiltinLanguageFrontend::bro())).unwrap();
        let builtin = builtin_registry.resolve(["bro.native"]).unwrap();
        assert!(matches!(builtin.lower("bro.native", "find file ."), Err(LanguageLoweringError::Unsupported { .. })));
    }

    #[test]
    fn builtin_frontend_uses_the_same_contract_as_external_frontends() {
        let frontend = BuiltinLanguageFrontend::bro();
        assert_eq!(frontend.descriptor().id, "bro.native");
        assert!(frontend.analyze("find file .").diagnostics.is_empty());
        assert!(!frontend.complete("fin", 3, &CompletionContext::default()).is_empty());
    }
}
