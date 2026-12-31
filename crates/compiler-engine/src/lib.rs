//! Bro Compiler Engine Protocol (BCEP) host contracts.
//!
//! The Rust trait is an in-process adapter. Out-of-process and cross-language
//! providers implement the normative protobuf service and map to these logical
//! request/response semantics.

use ir::{DialectDescriptor, DialectRegistry, InstructionKind, ProgramModule};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub mod transport;
pub mod remote;
pub mod trust;
pub mod cancellation;
pub use cancellation::CompileContext;
pub use transport::BcepGrpcService;
pub use remote::{RemoteCompilerEngine, RemoteCompilerLimits};
pub use trust::{ProviderTrustPolicy, RemoteTlsConfig, RemoteTransportSecurity};

pub const BCEP_MAJOR: u32 = 1;
pub const BCEP_MINOR: u32 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolVersion {
    pub major: u32,
    pub minor: u32,
}

impl Default for ProtocolVersion {
    fn default() -> Self { Self { major: BCEP_MAJOR, minor: BCEP_MINOR } }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerTarget {
    pub triple: String,
    pub abi: String,
    pub artifact_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerEngineDescriptor {
    pub provider_id: String,
    pub provider_version: String,
    pub protocol: ProtocolVersion,
    pub supported_ir_schemas: BTreeSet<u32>,
    pub targets: Vec<CompilerTarget>,
    #[serde(default)]
    pub supported_dialects: BTreeMap<String, u32>,
    pub capabilities: BTreeSet<String>,
}

impl CompilerEngineDescriptor {
    pub fn validate(&self) -> Result<(), CompilerHostError> {
        if self.provider_id.trim().is_empty() || self.provider_version.trim().is_empty() {
            return Err(CompilerHostError::new("BCEP_DESCRIPTOR_IDENTITY", "provider identity and version must be non-empty"));
        }
        if self.protocol.major == 0 || self.supported_ir_schemas.is_empty() || self.targets.is_empty() {
            return Err(CompilerHostError::new("BCEP_DESCRIPTOR_INCOMPLETE", "provider must declare a non-zero protocol major, at least one IR schema, and at least one target"));
        }
        let mut targets = BTreeSet::new();
        for target in &self.targets {
            if target.triple.trim().is_empty() || target.abi.trim().is_empty() || target.artifact_format.trim().is_empty()
                || !targets.insert((&target.triple, &target.abi, &target.artifact_format)) {
                return Err(CompilerHostError::new("BCEP_TARGET_INVALID", "provider target descriptors must be complete and unique"));
            }
        }
        if self.supported_dialects.iter().any(|(id, version)| id.trim().is_empty() || *version == 0) {
            return Err(CompilerHostError::new("BCEP_DIALECT_DESCRIPTOR_INVALID", "supported dialect identities and contract versions must be non-empty and non-zero"));
        }
        Ok(())
    }

    pub fn supports_target(&self, requested: &CompilerTarget) -> bool {
        self.targets.iter().any(|target| target == requested)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompileRequest {
    pub request_id: String,
    pub module: ProgramModule,
    pub ir_schema: u32,
    pub target: CompilerTarget,
    #[serde(default)]
    pub dialects: Vec<DialectDescriptor>,
    #[serde(default)]
    pub required_capabilities: BTreeSet<String>,
    #[serde(default)]
    pub options: BTreeMap<String, serde_json::Value>,
}

impl CompileRequest {
    pub fn validate(&self) -> Result<(), CompilerHostError> {
        if self.request_id.trim().is_empty() {
            return Err(CompilerHostError::new("BCEP_REQUEST_ID_EMPTY", "compile request id cannot be empty"));
        }
        if self.ir_schema != self.module.schema_version {
            return Err(CompilerHostError::new("BCEP_IR_SCHEMA_MISMATCH", "request IR schema does not match the supplied module"));
        }
        let mut dialect_registry = DialectRegistry::new();
        for dialect in &self.dialects {
            dialect_registry.register(dialect.clone()).map_err(|error| CompilerHostError::new(error.code, error.message))?;
        }
        let diagnostics = self.module.verify_with_dialects(&dialect_registry);
        if !diagnostics.is_empty() {
            return Err(CompilerHostError::new("BCEP_IR_INVALID", format!("compiler input failed ProgramIR verification with {} diagnostic(s)", diagnostics.len())));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity { Info, Warning, Error }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub message: String,
    pub function: Option<String>,
    pub block: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerArtifact {
    pub artifact_id: String,
    pub media_type: String,
    pub target: CompilerTarget,
    pub content_sha256: String,
    pub bytes: Vec<u8>,
}

impl CompilerArtifact {
    pub fn validate_digest(&self) -> bool {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(&self.bytes);
        self.content_sha256 == format!("{digest:x}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileResponse {
    pub request_id: String,
    pub provider_id: String,
    pub provider_version: String,
    pub artifacts: Vec<CompilerArtifact>,
    pub diagnostics: Vec<CompilerDiagnostic>,
}

pub trait CompilerEngine: Send + Sync {
    fn descriptor(&self) -> CompilerEngineDescriptor;
    fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError>;

    /// Cancellation-aware entry point. Existing providers remain source-compatible;
    /// long-running providers should override this method and poll at safe checkpoints.
    fn compile_with_context(&self, request: &CompileRequest, context: &CompileContext) -> Result<CompileResponse, CompilerHostError> {
        context.check_cancelled()?;
        let response = self.compile(request)?;
        context.check_cancelled()?;
        Ok(response)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompilerHostError {
    pub code: String,
    pub message: String,
}

impl CompilerHostError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

impl std::fmt::Display for CompilerHostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for CompilerHostError {}

struct RegisteredCompiler {
    descriptor: CompilerEngineDescriptor,
    engine: Box<dyn CompilerEngine>,
}

#[derive(Default)]
pub struct CompilerRegistry {
    providers: BTreeMap<String, RegisteredCompiler>,
}

fn required_dialects(module: &ProgramModule) -> BTreeMap<String, u32> {
    let mut required = BTreeMap::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let InstructionKind::Dialect { dialect, dialect_version, .. } = &instruction.operation {
                    required.insert(dialect.clone(), *dialect_version);
                }
            }
        }
    }
    required
}

impl CompilerRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, provider: Box<dyn CompilerEngine>) -> Result<(), CompilerHostError> {
        let descriptor = provider.descriptor();
        descriptor.validate()?;
        if descriptor.protocol.major != BCEP_MAJOR {
            return Err(CompilerHostError::new("BCEP_PROTOCOL_MAJOR_UNSUPPORTED", format!("provider '{}' implements BCEP major {}, host supports {}", descriptor.provider_id, descriptor.protocol.major, BCEP_MAJOR)));
        }
        if self.providers.contains_key(&descriptor.provider_id) {
            return Err(CompilerHostError::new("BCEP_PROVIDER_DUPLICATE", format!("provider '{}' is already registered", descriptor.provider_id)));
        }
        self.providers.insert(descriptor.provider_id.clone(), RegisteredCompiler { descriptor, engine: provider });
        Ok(())
    }

    pub fn descriptors(&self) -> Vec<CompilerEngineDescriptor> {
        self.providers.values().map(|provider| provider.descriptor.clone()).collect()
    }

    pub fn compile(&self, provider_id: &str, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError> {
        self.compile_with_context(provider_id, request, &CompileContext::new())
    }

    pub fn compile_with_context(&self, provider_id: &str, request: &CompileRequest, context: &CompileContext) -> Result<CompileResponse, CompilerHostError> {
        context.check_cancelled()?;
        request.validate()?;
        let provider = self.providers.get(provider_id)
            .ok_or_else(|| CompilerHostError::new("BCEP_PROVIDER_NOT_FOUND", format!("compiler provider '{}' is not installed", provider_id)))?;
        let descriptor = &provider.descriptor;
        if !descriptor.supported_ir_schemas.contains(&request.ir_schema) {
            return Err(CompilerHostError::new("BCEP_IR_SCHEMA_UNSUPPORTED", format!("provider '{}' does not support ProgramIR schema {}", provider_id, request.ir_schema)));
        }
        if !descriptor.supports_target(&request.target) {
            return Err(CompilerHostError::new("BCEP_TARGET_UNSUPPORTED", format!("provider '{}' does not support target '{}'", provider_id, request.target.triple)));
        }
        for (dialect, version) in required_dialects(&request.module) {
            if descriptor.supported_dialects.get(&dialect) != Some(&version) {
                return Err(CompilerHostError::new("BCEP_DIALECT_UNSUPPORTED", format!("provider {} does not support dialect {} contract version {}", provider_id, dialect, version)));
            }
        }
        let missing: Vec<_> = request.required_capabilities.difference(&descriptor.capabilities).cloned().collect();
        if !missing.is_empty() {
            return Err(CompilerHostError::new("BCEP_CAPABILITY_UNSUPPORTED", format!("provider '{}' lacks required capabilities: {}", provider_id, missing.join(", "))));
        }

        context.check_cancelled()?;
        let response = provider.engine.compile_with_context(request, context)?;
        context.check_cancelled()?;
        if response.request_id != request.request_id || response.provider_id != descriptor.provider_id
            || response.provider_version != descriptor.provider_version {
            return Err(CompilerHostError::new("BCEP_RESPONSE_IDENTITY_MISMATCH", "provider response identity does not match the request and negotiated descriptor"));
        }
        for artifact in &response.artifacts {
            if artifact.artifact_id.trim().is_empty() || artifact.media_type.trim().is_empty() {
                return Err(CompilerHostError::new("BCEP_ARTIFACT_METADATA_INVALID", "artifact id and media type must be non-empty"));
            }
            if artifact.target != request.target {
                return Err(CompilerHostError::new("BCEP_ARTIFACT_TARGET_MISMATCH", "provider returned an artifact for a different target or ABI"));
            }
            if !artifact.validate_digest() {
                return Err(CompilerHostError::new("BCEP_ARTIFACT_DIGEST_INVALID", format!("artifact '{}' failed SHA-256 validation", artifact.artifact_id)));
            }
        }
        let has_error = response.diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error);
        if has_error && !response.artifacts.is_empty() {
            return Err(CompilerHostError::new("BCEP_ARTIFACT_ON_FAILURE", "provider returned artifacts together with error diagnostics"));
        }
        if response.artifacts.is_empty() && !has_error {
            return Err(CompilerHostError::new("BCEP_EMPTY_SUCCESS", "provider returned neither an artifact nor an error diagnostic"));
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{Block, BlockId, BlockTerminator, Function, IrType, ProgramModule, TerminatorKind, Visibility};

    struct FakeProvider { id: &'static str, target: CompilerTarget }
    impl CompilerEngine for FakeProvider {
        fn descriptor(&self) -> CompilerEngineDescriptor {
            CompilerEngineDescriptor {
                provider_id: self.id.into(), provider_version: "1.0.0".into(),
                protocol: ProtocolVersion::default(), supported_ir_schemas: [1].into_iter().collect(),
                targets: vec![self.target.clone()], supported_dialects: BTreeMap::new(), capabilities: ["debug-info".into()].into_iter().collect(),
            }
        }
        fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError> {
            Ok(CompileResponse { request_id: request.request_id.clone(), provider_id: self.id.into(),
                provider_version: "1.0.0".into(), artifacts: vec![], diagnostics: vec![
                    CompilerDiagnostic { severity: DiagnosticSeverity::Error, code: "TEST".into(), message: "expected test failure".into(), function: None, block: None }
                ] })
        }
    }

    fn target() -> CompilerTarget {
        CompilerTarget { triple: "bro-portable".into(), abi: "bro-vm-v1".into(), artifact_format: "bro-bytecode-v1".into() }
    }
    fn request() -> CompileRequest {
        let module = ProgramModule { schema_version: 1, id: "test.module".into(), source: None, functions: vec![Function {
            id: "fn.main".into(), name: "main".into(), visibility: Visibility::Public,
            parameters: vec![], result_type: IrType::Unit, effects: Default::default(),
            entry: BlockId("entry".into()), blocks: vec![Block {
                id: BlockId("entry".into()), parameters: vec![], instructions: vec![],
                terminator: Some(BlockTerminator { operation: TerminatorKind::Return { value: None }, source: None }), source: None,
            }], source: None,
        }] };
        CompileRequest { request_id: "req-1".into(), ir_schema: 1, module, target: target(),
            dialects: vec![], required_capabilities: BTreeSet::new(), options: BTreeMap::new() }
    }

    #[test]
    fn registration_and_explicit_provider_selection_are_deterministic() {
        let mut registry = CompilerRegistry::new();
        registry.register(Box::new(FakeProvider { id: "z.provider", target: target() })).unwrap();
        registry.register(Box::new(FakeProvider { id: "a.provider", target: target() })).unwrap();
        assert_eq!(registry.descriptors().iter().map(|d| d.provider_id.as_str()).collect::<Vec<_>>(), vec!["a.provider", "z.provider"]);
        assert_eq!(registry.compile("missing", &request()).unwrap_err().code, "BCEP_PROVIDER_NOT_FOUND");
    }

    #[test]
    fn capability_preflight_happens_before_provider_invocation() {
        let mut registry = CompilerRegistry::new();
        registry.register(Box::new(FakeProvider { id: "test.provider", target: target() })).unwrap();
        let mut req = request();
        req.required_capabilities.insert("native-debugger".into());
        assert_eq!(registry.compile("test.provider", &req).unwrap_err().code, "BCEP_CAPABILITY_UNSUPPORTED");
    }

    #[test]
    fn exact_dialect_contract_is_preflighted_before_provider_invocation() {
        let mut registry = CompilerRegistry::new();
        registry.register(Box::new(FakeProvider { id: "test.provider", target: target() })).unwrap();
        let mut req = request();
        req.module.functions[0].blocks[0].instructions.push(ir::Instruction {
            result: None,
            operation: InstructionKind::Dialect {
                dialect: "sample.math".into(), dialect_version: 2, operation: "special".into(),
                attributes: BTreeMap::new(),
            },
            operands: vec![],
            source: None,
        });
        req.dialects = vec![ir::DialectDescriptor {
            id: "sample.math".into(), contract_version: 2,
            operations: vec![ir::DialectOperation {
                id: "special".into(), operands: vec![], result: None,
                effects: BTreeSet::new(), required_attributes: BTreeMap::new(),
            }],
        }];
        // FakeProvider returns a diagnostic response if invoked. The host must
        // reject the missing dialect capability before calling it.
        assert_eq!(registry.compile("test.provider", &req).unwrap_err().code, "BCEP_DIALECT_UNSUPPORTED");
    }

    #[test]
    fn rejects_invalid_program_ir_before_provider_invocation() {
        let mut registry = CompilerRegistry::new();
        registry.register(Box::new(FakeProvider { id: "test.provider", target: target() })).unwrap();
        let mut req = request();
        req.module.schema_version = 99;
        req.ir_schema = 99;
        assert_eq!(registry.compile("test.provider", &req).unwrap_err().code, "BCEP_IR_INVALID");
    }
}
