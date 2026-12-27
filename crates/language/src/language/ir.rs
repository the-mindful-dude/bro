//! Target-neutral intermediate representation for composed programs.
//!
//! This module models program structure and compilation boundaries. It does
//! not launch processes, schedule work, load modules, or depend on a runtime.
//! Language-specific compiler backends consume validated units and return
//! opaque artifacts; a host decides what to do with those artifacts.

use super::TextRange;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A complete compilation unit assembled from one or more language components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilationUnit {
    pub id: String,
    pub components: Vec<Component>,
    pub bindings: Vec<Binding>,
}

/// A separately compiled or interpreted component written in a named language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    /// Language identifier such as `rust`, `go`, or `c`. It is an opaque
    /// identifier, not a hard-coded enum of languages supported by Bro.
    pub language: String,
    pub source: SourceUnit,
    pub interface: ComponentInterface,
    /// Explicit build-order dependencies, independent of data bindings.
    pub depends_on: Vec<String>,
    /// Optional backend-specific options. Language semantics must not inspect
    /// these unless a selected backend owns the corresponding namespace.
    #[serde(default)]
    pub options: BTreeMap<String, serde_json::Value>,
}

/// Source content and provenance for diagnostics and generated-code mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceUnit {
    /// Opaque source identifier (URI, virtual document ID, or logical name).
    pub id: String,
    pub text: String,
}

/// Public component boundary. Only declared ports are visible to other components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ComponentInterface {
    #[serde(default)]
    pub inputs: Vec<Port>,
    #[serde(default)]
    pub outputs: Vec<Port>,
}

/// A typed input or output at a component boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Port {
    pub name: String,
    pub ty: ValueType,
    pub required: bool,
    /// Optional source range of the declaration in the owning source unit.
    pub origin: Option<SourceOrigin>,
}

/// A deliberately small, language-neutral boundary type system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ValueType {
    Any,
    Boolean,
    Integer,
    Number,
    String,
    Bytes,
    Json,
    List(Box<ValueType>),
    Optional(Box<ValueType>),
    /// A named type whose schema is owned by the composition host or backend.
    Named(String),
}

impl ValueType {
    /// Whether a value of `source` can be supplied to a port of `target`.
    pub fn accepts(&self, source: &ValueType) -> bool {
        if matches!(self, Self::Any | Self::Json) { return true; }
        if self == source { return true; }
        match (self, source) {
            (Self::Number, Self::Integer) => true,
            (Self::Optional(target), Self::Optional(source)) => target.accepts(source),
            (Self::Optional(target), source) => target.accepts(source),
            (Self::List(target), Self::List(source)) => target.accepts(source),
            _ => false,
        }
    }
}

/// Connects one component's output to another component's input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub from: PortReference,
    pub to: PortReference,
    /// Declares how values cross a language boundary. The core never assumes
    /// that two languages share an ABI or memory representation.
    pub boundary: BoundaryContract,
    pub origin: Option<SourceOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortReference {
    pub component: String,
    pub port: String,
}

/// Explicit interoperability contract between independently implemented languages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoundaryContract {
    /// The host/backend guarantees a compatible direct call boundary.
    Direct,
    /// Values are encoded using an explicitly named interchange format.
    Serialized { format: String },
    /// A backend-defined foreign-function ABI.
    ForeignFunction { abi: String },
}

/// Maps an IR declaration back to source text for diagnostics and editor navigation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceOrigin {
    pub source_id: String,
    pub range: TextRange,
}

/// Stable, machine-readable validation issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrDiagnostic {
    pub code: String,
    pub message: String,
    pub origin: Option<SourceOrigin>,
}

/// A backend's requested compilation target and opaque options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompileOptions {
    pub target: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, serde_json::Value>,
}

/// Opaque generated output. The compiler does not interpret or execute it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilationArtifact {
    pub id: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// Output from a selected compiler backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompilationOutput {
    pub artifacts: Vec<CompilationArtifact>,
    pub diagnostics: Vec<IrDiagnostic>,
}

/// A replaceable language-specific code-generation implementation.
///
/// Implementations may invoke or embed their own compiler toolchains, but the
/// Bro core only sees this contract and the opaque artifacts it returns.
pub trait CompilerBackend: Send + Sync {
    fn id(&self) -> &str;
    fn supports(&self, language: &str, target: Option<&str>) -> bool;

    /// Whether this backend can implement a particular inter-component
    /// boundary. The conservative default permits direct calls only within
    /// one language; serialization and foreign ABIs require an explicit
    /// backend opt-in.
    fn supports_boundary(
        &self,
        from_language: &str,
        to_language: &str,
        boundary: &BoundaryContract,
    ) -> bool {
        matches!(boundary, BoundaryContract::Direct) && from_language == to_language
    }

    fn compile(
        &self,
        unit: &CompilationUnit,
        options: &CompileOptions,
    ) -> Result<CompilationOutput, Vec<IrDiagnostic>>;
}


/// Result of compiling one component with its selected backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentCompilation {
    pub component_id: String,
    pub language: String,
    pub backend_id: String,
    pub artifacts: Vec<CompilationArtifact>,
    pub diagnostics: Vec<IrDiagnostic>,
}

/// Result of compiling a composition with independently selected backends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompositionCompilationOutput {
    pub components: Vec<ComponentCompilation>,
}

/// Selects a compiler backend independently for each language.
///
/// Registration is explicit and duplicate language registrations are rejected.
/// This permits a host to replace the compiler for one language without changing
/// the source language, semantic contract, or compiler for unrelated components.
#[derive(Default)]
pub struct CompilerRegistry {
    backends: BTreeMap<String, std::sync::Arc<dyn CompilerBackend>>,
}

impl CompilerRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(
        &mut self,
        language: impl Into<String>,
        backend: std::sync::Arc<dyn CompilerBackend>,
    ) -> Result<(), IrDiagnostic> {
        let language = language.into();
        if language.trim().is_empty() {
            return Err(issue("IR_EMPTY_BACKEND_LANGUAGE", "backend language identifier cannot be empty", None));
        }
        if !backend.supports(&language, None) {
            return Err(issue("IR_BACKEND_LANGUAGE_MISMATCH",
                format!("backend '{}' does not advertise support for registered language '{}'", backend.id(), language), None));
        }
        if self.backends.contains_key(&language) {
            return Err(issue("IR_DUPLICATE_BACKEND", format!("a backend is already registered for language '{language}'"), None));
        }
        self.backends.insert(language, backend);
        Ok(())
    }

    pub fn replace(
        &mut self,
        language: impl Into<String>,
        backend: std::sync::Arc<dyn CompilerBackend>,
    ) -> Result<Option<std::sync::Arc<dyn CompilerBackend>>, IrDiagnostic> {
        let language = language.into();
        if language.trim().is_empty() {
            return Err(issue("IR_EMPTY_BACKEND_LANGUAGE", "backend language identifier cannot be empty", None));
        }
        if !backend.supports(&language, None) {
            return Err(issue("IR_BACKEND_LANGUAGE_MISMATCH",
                format!("backend '{}' does not advertise support for registered language '{}'", backend.id(), language), None));
        }
        Ok(self.backends.insert(language, backend))
    }

    pub fn get(&self, language: &str) -> Option<&std::sync::Arc<dyn CompilerBackend>> {
        self.backends.get(language)
    }

    /// Preflight the complete composition before invoking any backend.
    ///
    /// Each component is then compiled independently by the backend registered
    /// for its language. Cross-language boundaries must be accepted by both
    /// participating backends. Linking and runtime execution remain host concerns.
    pub fn compile(
        &self,
        unit: &CompilationUnit,
        options: &CompileOptions,
    ) -> Result<CompositionCompilationOutput, Vec<IrDiagnostic>> {
        validate(unit)?;
        let mut diagnostics = Vec::new();
        for component in &unit.components {
            match self.backends.get(&component.language) {
                None => diagnostics.push(issue("IR_NO_BACKEND",
                    format!("no compiler backend is registered for language '{}'", component.language), None)),
                Some(backend) if !backend.supports(&component.language, options.target.as_deref()) =>
                    diagnostics.push(issue("IR_BACKEND_UNSUPPORTED_TARGET",
                        format!("backend '{}' does not support target {:?} for language '{}'",
                            backend.id(), options.target, component.language), None)),
                Some(_) => {}
            }
        }
        for binding in &unit.bindings {
            let source = unit.components.iter().find(|component| component.id == binding.from.component);
            let target = unit.components.iter().find(|component| component.id == binding.to.component);
            if let (Some(source), Some(target)) = (source, target) {
                let source_backend = self.backends.get(&source.language);
                let target_backend = self.backends.get(&target.language);
                if let (Some(source_backend), Some(target_backend)) = (source_backend, target_backend) {
                    let source_supports = source_backend.supports_boundary(&source.language, &target.language, &binding.boundary);
                    let target_supports = target_backend.supports_boundary(&source.language, &target.language, &binding.boundary);
                    if !source_supports || !target_supports {
                        diagnostics.push(issue("IR_BACKEND_BOUNDARY_MISMATCH",
                            format!("the '{}' and '{}' backends do not both support the {:?} boundary",
                                source_backend.id(), target_backend.id(), binding.boundary),
                            binding.origin.clone()));
                    }
                }
            }
        }
        if !diagnostics.is_empty() { return Err(diagnostics); }

        let mut output = CompositionCompilationOutput::default();
        for component in &unit.components {
            let backend = self.backends.get(&component.language).expect("preflight checked backend registration");
            let isolated = CompilationUnit {
                id: format!("{}::{}", unit.id, component.id),
                components: vec![component.clone()],
                bindings: Vec::new(),
            };
            let compiled = backend.compile(&isolated, options)?;
            output.components.push(ComponentCompilation {
                component_id: component.id.clone(),
                language: component.language.clone(),
                backend_id: backend.id().to_owned(),
                artifacts: compiled.artifacts,
                diagnostics: compiled.diagnostics,
            });
        }
        Ok(output)
    }
}

/// Validate composition invariants before any compiler backend is called.
pub fn validate(unit: &CompilationUnit) -> Result<(), Vec<IrDiagnostic>> {
    let mut diagnostics = Vec::new();
    if unit.id.trim().is_empty() {
        diagnostics.push(issue("IR_EMPTY_UNIT_ID", "compilation unit ID cannot be empty", None));
    }

    let mut components = BTreeMap::new();
    for component in &unit.components {
        if component.id.trim().is_empty() {
            diagnostics.push(issue("IR_EMPTY_COMPONENT_ID", "component ID cannot be empty", None));
        } else if components.insert(component.id.as_str(), component).is_some() {
            diagnostics.push(issue("IR_DUPLICATE_COMPONENT", format!("duplicate component ID '{}'", component.id), None));
        }
        if component.language.trim().is_empty() {
            diagnostics.push(issue("IR_EMPTY_LANGUAGE", format!("component '{}' has no language identifier", component.id), None));
        }
        if component.source.id.trim().is_empty() {
            diagnostics.push(issue("IR_EMPTY_SOURCE_ID", format!("component '{}' has no source identifier", component.id), None));
        }
        validate_ports(component, &mut diagnostics);
    }

    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for component in &unit.components {
        for dependency in &component.depends_on {
            if !components.contains_key(dependency.as_str()) {
                diagnostics.push(issue("IR_UNKNOWN_DEPENDENCY",
                    format!("component '{}' depends on unknown component '{dependency}'", component.id), None));
            } else {
                graph.entry(component.id.as_str()).or_default().insert(dependency.as_str());
            }
        }
    }

    for binding in &unit.bindings {
        let source = components.get(binding.from.component.as_str());
        let target = components.get(binding.to.component.as_str());
        let (Some(source), Some(target)) = (source, target) else {
            diagnostics.push(issue("IR_UNKNOWN_BINDING_COMPONENT",
                format!("binding references unknown component '{} or {}'", binding.from.component, binding.to.component),
                binding.origin.clone()));
            continue;
        };
        let source_port = source.interface.outputs.iter().find(|port| port.name == binding.from.port);
        let target_port = target.interface.inputs.iter().find(|port| port.name == binding.to.port);
        let (Some(source_port), Some(target_port)) = (source_port, target_port) else {
            diagnostics.push(issue("IR_UNKNOWN_BINDING_PORT",
                format!("binding references an undeclared output or input ('{}' -> '{}')", binding.from.port, binding.to.port),
                binding.origin.clone()));
            continue;
        };
        if !target_port.ty.accepts(&source_port.ty) {
            diagnostics.push(issue("IR_BINDING_TYPE_MISMATCH",
                format!("cannot bind {}.{} ({:?}) to {}.{} ({:?})",
                    source.id, source_port.name, source_port.ty, target.id, target_port.name, target_port.ty),
                binding.origin.clone()));
        }
        match &binding.boundary {
            BoundaryContract::Serialized { format } if format.trim().is_empty() =>
                diagnostics.push(issue("IR_EMPTY_BOUNDARY_FORMAT", "serialized boundary format cannot be empty", binding.origin.clone())),
            BoundaryContract::ForeignFunction { abi } if abi.trim().is_empty() =>
                diagnostics.push(issue("IR_EMPTY_BOUNDARY_ABI", "foreign-function ABI cannot be empty", binding.origin.clone())),
            _ => {}
        }
    }

    if has_dependency_cycle(&graph) {
        diagnostics.push(issue("IR_DEPENDENCY_CYCLE", "component dependencies contain a cycle", None));
    }

    if diagnostics.is_empty() { Ok(()) } else { Err(diagnostics) }
}

/// Validate first, then delegate code generation to the selected backend.
pub fn compile(
    backend: &dyn CompilerBackend,
    unit: &CompilationUnit,
    options: &CompileOptions,
) -> Result<CompilationOutput, Vec<IrDiagnostic>> {
    validate(unit)?;
    let unsupported = unit.components.iter()
        .filter(|component| !backend.supports(&component.language, options.target.as_deref()))
        .map(|component| issue("IR_BACKEND_UNSUPPORTED_LANGUAGE",
            format!("backend '{}' does not support language '{}' for target {:?}",
                backend.id(), component.language, options.target), None))
        .collect::<Vec<_>>();
    if !unsupported.is_empty() { return Err(unsupported); }
    let mut unsupported_boundaries = Vec::new();
    for binding in &unit.bindings {
        let from = unit.components.iter().find(|component| component.id == binding.from.component);
        let to = unit.components.iter().find(|component| component.id == binding.to.component);
        if let (Some(from), Some(to)) = (from, to) {
            if !backend.supports_boundary(&from.language, &to.language, &binding.boundary) {
                unsupported_boundaries.push(issue(
                    "IR_BACKEND_UNSUPPORTED_BOUNDARY",
                    format!("backend '{}' does not support the {:?} boundary from '{}' to '{}'",
                        backend.id(), binding.boundary, from.language, to.language),
                    binding.origin.clone(),
                ));
            }
        }
    }
    if !unsupported_boundaries.is_empty() { return Err(unsupported_boundaries); }
    backend.compile(unit, options)
}

fn validate_ports(component: &Component, diagnostics: &mut Vec<IrDiagnostic>) {
    for (label, ports) in [("input", &component.interface.inputs), ("output", &component.interface.outputs)] {
        let mut names = BTreeSet::new();
        for port in ports {
            if port.name.trim().is_empty() {
                diagnostics.push(issue("IR_EMPTY_PORT_NAME", format!("component '{}' has an empty {label} port name", component.id), port.origin.clone()));
            } else if !names.insert(port.name.as_str()) {
                diagnostics.push(issue("IR_DUPLICATE_PORT", format!("component '{}' has duplicate {label} port '{}'", component.id, port.name), port.origin.clone()));
            }
            if let ValueType::Named(name) = &port.ty {
                if name.trim().is_empty() {
                    diagnostics.push(issue("IR_EMPTY_NAMED_TYPE", format!("component '{}' has an empty named type", component.id), port.origin.clone()));
                }
            }
        }
    }
}

fn has_dependency_cycle(graph: &BTreeMap<&str, BTreeSet<&str>>) -> bool {
    fn visit<'a>(
        node: &'a str,
        graph: &BTreeMap<&'a str, BTreeSet<&'a str>>,
        visiting: &mut BTreeSet<&'a str>,
        visited: &mut BTreeSet<&'a str>,
    ) -> bool {
        if visiting.contains(node) { return true; }
        if visited.contains(node) { return false; }
        visiting.insert(node);
        if let Some(edges) = graph.get(node) {
            for next in edges {
                if visit(next, graph, visiting, visited) { return true; }
            }
        }
        visiting.remove(node);
        visited.insert(node);
        false
    }
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    graph.keys().any(|node| visit(node, graph, &mut visiting, &mut visited))
}

fn issue(code: &str, message: impl Into<String>, origin: Option<SourceOrigin>) -> IrDiagnostic {
    IrDiagnostic { code: code.into(), message: message.into(), origin }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn component(id: &str, language: &str, input: Option<ValueType>, output: Option<ValueType>) -> Component {
        Component {
            id: id.into(),
            language: language.into(),
            source: SourceUnit { id: format!("memory://{id}"), text: "component source".into() },
            interface: ComponentInterface {
                inputs: input.map(|ty| vec![Port { name: "input".into(), ty, required: true, origin: None }]).unwrap_or_default(),
                outputs: output.map(|ty| vec![Port { name: "output".into(), ty, required: true, origin: None }]).unwrap_or_default(),
            },
            depends_on: Vec::new(),
            options: BTreeMap::new(),
        }
    }

    fn unit() -> CompilationUnit {
        CompilationUnit {
            id: "app".into(),
            components: vec![
                component("producer", "rust", None, Some(ValueType::Integer)),
                component("consumer", "go", Some(ValueType::Number), None),
            ],
            bindings: vec![Binding {
                from: PortReference { component: "producer".into(), port: "output".into() },
                to: PortReference { component: "consumer".into(), port: "input".into() },
                boundary: BoundaryContract::Serialized { format: "json".into() },
                origin: Some(SourceOrigin { source_id: "app.bro".into(), range: TextRange::new(10, 24) }),
            }],
        }
    }

    struct FakeBackend { calls: AtomicUsize }
    impl CompilerBackend for FakeBackend {
        fn id(&self) -> &str { "fake" }
        fn supports(&self, language: &str, _: Option<&str>) -> bool { matches!(language, "rust" | "go") }
        fn supports_boundary(&self, from: &str, to: &str, boundary: &BoundaryContract) -> bool {
            from == "rust" && to == "go" && matches!(boundary, BoundaryContract::Serialized { format } if format == "json")
        }
        fn compile(&self, unit: &CompilationUnit, _: &CompileOptions) -> Result<CompilationOutput, Vec<IrDiagnostic>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(CompilationOutput { artifacts: unit.components.iter().map(|component| CompilationArtifact {
                id: component.id.clone(), media_type: "application/octet-stream".into(),
                bytes: component.source.text.as_bytes().to_vec(), metadata: BTreeMap::new(),
            }).collect(), diagnostics: Vec::new() })
        }
    }

    #[test]
    fn validates_and_compiles_composed_rust_and_go_components_through_custom_backend() {
        let backend = FakeBackend { calls: AtomicUsize::new(0) };
        let output = compile(&backend, &unit(), &CompileOptions::default()).unwrap();
        assert_eq!(output.artifacts.len(), 2);
        assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn numeric_ports_accept_integer_producers_without_erasing_declared_types() {
        assert!(ValueType::Number.accepts(&ValueType::Integer));
        assert!(!ValueType::Integer.accepts(&ValueType::Number));
    }

    #[test]
    fn invalid_binding_stops_before_backend_invocation_and_retains_source_origin() {
        let backend = FakeBackend { calls: AtomicUsize::new(0) };
        let mut program = unit();
        program.components[1].interface.inputs[0].ty = ValueType::Boolean;
        let errors = compile(&backend, &program, &CompileOptions::default()).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_BINDING_TYPE_MISMATCH"));
        assert_eq!(errors.iter().find(|error| error.code == "IR_BINDING_TYPE_MISMATCH").unwrap().origin.as_ref().unwrap().range,
            TextRange::new(10, 24));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn detects_unknown_ports_duplicate_ids_and_dependency_cycles() {
        let mut program = unit();
        program.components[0].depends_on.push("consumer".into());
        program.components[1].depends_on.push("producer".into());
        program.bindings[0].to.port = "missing".into();
        program.components.push(program.components[0].clone());
        let errors = validate(&program).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_DUPLICATE_COMPONENT"));
        assert!(errors.iter().any(|error| error.code == "IR_UNKNOWN_BINDING_PORT"));
        assert!(errors.iter().any(|error| error.code == "IR_DEPENDENCY_CYCLE"));
    }

    #[test]
    fn rejects_cross_language_direct_calls_without_an_explicit_abi_capability() {
        let backend = FakeBackend { calls: AtomicUsize::new(0) };
        let mut program = unit();
        program.bindings[0].boundary = BoundaryContract::Direct;
        let errors = compile(&backend, &program, &CompileOptions::default()).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_BACKEND_UNSUPPORTED_BOUNDARY"));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    }

    struct TaggedBackend {
        id: &'static str,
        language: &'static str,
        calls: AtomicUsize,
    }

    impl CompilerBackend for TaggedBackend {
        fn id(&self) -> &str { self.id }
        fn supports(&self, language: &str, _: Option<&str>) -> bool { language == self.language }
        fn supports_boundary(&self, from: &str, to: &str, boundary: &BoundaryContract) -> bool {
            from == "rust" && to == "go"
                && matches!(boundary, BoundaryContract::Serialized { format } if format == "json")
        }
        fn compile(&self, unit: &CompilationUnit, _: &CompileOptions) -> Result<CompilationOutput, Vec<IrDiagnostic>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(CompilationOutput {
                artifacts: vec![CompilationArtifact {
                    id: format!("{}:{}", self.id, unit.components[0].id),
                    media_type: "application/octet-stream".into(),
                    bytes: Vec::new(),
                    metadata: BTreeMap::new(),
                }],
                diagnostics: Vec::new(),
            })
        }
    }

    #[test]
    fn registry_selects_a_different_backend_for_each_component_language() {
        let rust = std::sync::Arc::new(TaggedBackend { id: "rust-compiler", language: "rust", calls: AtomicUsize::new(0) });
        let go = std::sync::Arc::new(TaggedBackend { id: "go-compiler", language: "go", calls: AtomicUsize::new(0) });
        let mut registry = CompilerRegistry::new();
        registry.register("rust", rust.clone()).unwrap();
        registry.register("go", go.clone()).unwrap();

        let output = registry.compile(&unit(), &CompileOptions::default()).unwrap();
        assert_eq!(output.components.len(), 2);
        assert_eq!(output.components[0].backend_id, "rust-compiler");
        assert_eq!(output.components[1].backend_id, "go-compiler");
        assert_eq!(rust.calls.load(Ordering::SeqCst), 1);
        assert_eq!(go.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn replacing_one_language_backend_does_not_replace_other_language_backends() {
        let rust = std::sync::Arc::new(TaggedBackend { id: "rust-v1", language: "rust", calls: AtomicUsize::new(0) });
        let go_v1 = std::sync::Arc::new(TaggedBackend { id: "go-v1", language: "go", calls: AtomicUsize::new(0) });
        let go_v2 = std::sync::Arc::new(TaggedBackend { id: "go-v2", language: "go", calls: AtomicUsize::new(0) });
        let mut registry = CompilerRegistry::new();
        registry.register("rust", rust.clone()).unwrap();
        registry.register("go", go_v1.clone()).unwrap();
        assert_eq!(registry.replace("go", go_v2.clone()).unwrap().unwrap().id(), "go-v1");

        let output = registry.compile(&unit(), &CompileOptions::default()).unwrap();
        assert_eq!(output.components[0].backend_id, "rust-v1");
        assert_eq!(output.components[1].backend_id, "go-v2");
        assert_eq!(rust.calls.load(Ordering::SeqCst), 1);
        assert_eq!(go_v1.calls.load(Ordering::SeqCst), 0);
        assert_eq!(go_v2.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn registry_preflights_all_languages_and_boundaries_before_invoking_any_backend() {
        let rust = std::sync::Arc::new(TaggedBackend { id: "rust", language: "rust", calls: AtomicUsize::new(0) });
        let mut registry = CompilerRegistry::new();
        registry.register("rust", rust.clone()).unwrap();
        let errors = registry.compile(&unit(), &CompileOptions::default()).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_NO_BACKEND"));
        assert_eq!(rust.calls.load(Ordering::SeqCst), 0);

        let go = std::sync::Arc::new(TaggedBackend { id: "go", language: "go", calls: AtomicUsize::new(0) });
        registry.register("go", go.clone()).unwrap();
        let mut incompatible = unit();
        incompatible.bindings[0].boundary = BoundaryContract::Direct;
        let errors = registry.compile(&incompatible, &CompileOptions::default()).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_BACKEND_BOUNDARY_MISMATCH"));
        assert_eq!(rust.calls.load(Ordering::SeqCst), 0);
        assert_eq!(go.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn registry_rejects_duplicate_and_mismatched_language_registrations() {
        let rust = std::sync::Arc::new(TaggedBackend { id: "rust", language: "rust", calls: AtomicUsize::new(0) });
        let go = std::sync::Arc::new(TaggedBackend { id: "go", language: "go", calls: AtomicUsize::new(0) });
        let mut registry = CompilerRegistry::new();
        registry.register("rust", rust).unwrap();
        let mismatched: std::sync::Arc<dyn CompilerBackend> = go;
        assert_eq!(registry.register("rust", mismatched).unwrap_err().code, "IR_BACKEND_LANGUAGE_MISMATCH");
        let other = std::sync::Arc::new(TaggedBackend { id: "rust-other", language: "rust", calls: AtomicUsize::new(0) });
        assert_eq!(registry.register("rust", other).unwrap_err().code, "IR_DUPLICATE_BACKEND");
    }

    #[test]
    fn rejects_backends_that_cannot_compile_every_component_language() {
        struct RustOnly;
        impl CompilerBackend for RustOnly {
            fn id(&self) -> &str { "rust-only" }
            fn supports(&self, language: &str, _: Option<&str>) -> bool { language == "rust" }
            fn compile(&self, _: &CompilationUnit, _: &CompileOptions) -> Result<CompilationOutput, Vec<IrDiagnostic>> {
                panic!("unsupported backend must not be invoked")
            }
        }
        let errors = compile(&RustOnly, &unit(), &CompileOptions::default()).unwrap_err();
        assert!(errors.iter().any(|error| error.code == "IR_BACKEND_UNSUPPORTED_LANGUAGE"));
    }
}
