//! First-party portable-bytecode compiler provider.
//!
//! This provider is deliberately ordinary: it implements the same BCEP
//! provider contract that third-party native providers use.

use compiler_engine::{
    CompileRequest, CompileResponse, CompilerArtifact, CompilerDiagnostic,
    CompilerEngine, CompilerEngineDescriptor, CompilerHostError, CompileContext,
    ProtocolVersion,
};
use ir::{InstructionKind, ProgramModule, TerminatorKind, PROGRAM_IR_SCHEMA_VERSION};
use serde::Serialize;
use std::collections::BTreeSet;

pub const DEFAULT_PROVIDER_ID: &str = "bro.default.portable";
pub const DEFAULT_PROVIDER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PORTABLE_TARGET: &str = "bro-portable";
pub const PORTABLE_ABI: &str = "bro-vm-v1";
pub const PORTABLE_FORMAT: &str = "bro-bytecode-v1";
pub const PORTABLE_MEDIA_TYPE: &str = "application/vnd.bro.bytecode+json;version=1";

#[derive(Debug, Clone, Serialize)]
pub struct PortableModule {
    pub format_version: u32,
    pub module_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ir::SourceSpan>,
    pub source_ir_schema: u32,
    pub functions: Vec<PortableFunction>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortableFunction {
    pub id: String,
    pub visibility: ir::Visibility,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ir::SourceSpan>,
    pub name: String,
    pub parameters: Vec<ir::FunctionParameter>,
    pub result_type: ir::IrType,
    pub effects: BTreeSet<ir::EffectId>,
    pub entry: String,
    pub blocks: Vec<PortableBlock>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortableBlock {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ir::SourceSpan>,
    pub parameters: Vec<ir::ValueDefinition>,
    pub instructions: Vec<PortableInstruction>,
    pub terminator: PortableTerminator,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortableInstruction {
    pub result: Option<ir::ValueDefinition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ir::SourceSpan>,
    pub opcode: PortableOpcode,
    pub operands: Vec<ir::ValueId>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PortableOpcode {
    Constant { literal: ir::Literal },
    AddI64OrF64,
    Equal,
    Call { function: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PortableTerminator {
    Branch { target: String, arguments: Vec<ir::ValueId> },
    ConditionalBranch {
        condition: ir::ValueId,
        then_target: String,
        then_arguments: Vec<ir::ValueId>,
        else_target: String,
        else_arguments: Vec<ir::ValueId>,
    },
    Return { value: Option<ir::ValueId> },
}

pub struct DefaultCompiler;

impl DefaultCompiler {
    pub fn new() -> Self { Self }
    pub fn target() -> compiler_engine::CompilerTarget {
        compiler_engine::CompilerTarget {
            triple: PORTABLE_TARGET.into(), abi: PORTABLE_ABI.into(), artifact_format: PORTABLE_FORMAT.into(),
        }
    }

    fn lower(module: &ProgramModule, context: &CompileContext) -> Result<PortableModule, CompilerHostError> {
        context.check_cancelled()?;
        let diagnostics = module.verify();
        if !diagnostics.is_empty() {
            return Err(CompilerHostError::new("BCEP_IR_INVALID", format!("ProgramIR verification failed with {} diagnostic(s)", diagnostics.len())));
        }
        let mut functions = Vec::with_capacity(module.functions.len());
        for function in &module.functions {
            context.check_cancelled()?;
            let mut blocks = Vec::with_capacity(function.blocks.len());
            for block in &function.blocks {
                context.check_cancelled()?;
                let mut instructions = Vec::with_capacity(block.instructions.len());
                for instruction in &block.instructions {
                    context.check_cancelled()?;
                    let opcode = match &instruction.operation {
                        InstructionKind::Constant { literal } => PortableOpcode::Constant { literal: literal.clone() },
                        InstructionKind::Add => PortableOpcode::AddI64OrF64,
                        InstructionKind::Equal => PortableOpcode::Equal,
                        InstructionKind::Call { function } => PortableOpcode::Call { function: function.clone() },
                        InstructionKind::Dialect { dialect, operation, .. } => {
                            return Err(CompilerHostError::new("BCEP_UNSUPPORTED_DIALECT", format!("default portable compiler does not implement dialect operation '{}.{}'", dialect, operation)));
                        }
                    };
                    instructions.push(PortableInstruction { result: instruction.result.clone(), source: instruction.source.clone(), opcode, operands: instruction.operands.clone() });
                }
                let terminator = match block.terminator.as_ref().map(|t| &t.operation) {
                    Some(TerminatorKind::Branch { target, arguments }) => PortableTerminator::Branch { target: target.0.clone(), arguments: arguments.clone() },
                    Some(TerminatorKind::ConditionalBranch { condition, then_target, then_arguments, else_target, else_arguments }) =>
                        PortableTerminator::ConditionalBranch { condition: condition.clone(), then_target: then_target.0.clone(), then_arguments: then_arguments.clone(), else_target: else_target.0.clone(), else_arguments: else_arguments.clone() },
                    Some(TerminatorKind::Return { value }) => PortableTerminator::Return { value: value.clone() },
                    None => return Err(CompilerHostError::new("BCEP_IR_TERMINATOR_MISSING", format!("block '{}' has no terminator", block.id.0))),
                };
                blocks.push(PortableBlock { id: block.id.0.clone(), source: block.source.clone(), parameters: block.parameters.clone(), instructions, terminator });
            }
            functions.push(PortableFunction { id: function.id.clone(), name: function.name.clone(), visibility: function.visibility, source: function.source.clone(), parameters: function.parameters.clone(),
                result_type: function.result_type.clone(), effects: function.effects.clone(), entry: function.entry.0.clone(), blocks });
        }
        Ok(PortableModule { format_version: 1, module_id: module.id.clone(), source: module.source.clone(), source_ir_schema: module.schema_version, functions })
    }
}

impl Default for DefaultCompiler {
    fn default() -> Self { Self::new() }
}

impl CompilerEngine for DefaultCompiler {
    fn descriptor(&self) -> CompilerEngineDescriptor {
        CompilerEngineDescriptor {
            provider_id: DEFAULT_PROVIDER_ID.into(),
            provider_version: DEFAULT_PROVIDER_VERSION.into(),
            protocol: ProtocolVersion::default(),
            supported_ir_schemas: [PROGRAM_IR_SCHEMA_VERSION].into_iter().collect(),
            targets: vec![Self::target()],
            supported_dialects: Default::default(),
            capabilities: ["portable-bytecode".into(), "structured-diagnostics".into()].into_iter().collect(),
        }
    }

    fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError> {
        self.compile_with_context(request, &CompileContext::new())
    }

    fn compile_with_context(
        &self,
        request: &CompileRequest,
        context: &CompileContext,
    ) -> Result<CompileResponse, CompilerHostError> {
        context.check_cancelled()?;
        // Report missing provider capability before generic IR verification.
        for function in &request.module.functions {
            context.check_cancelled()?;
            for block in &function.blocks {
                context.check_cancelled()?;
                for instruction in &block.instructions {
                    context.check_cancelled()?;
                    if let InstructionKind::Dialect { dialect, operation, .. } = &instruction.operation {
                        return Err(CompilerHostError::new("BCEP_UNSUPPORTED_DIALECT", format!("default portable compiler does not implement dialect operation {}.{}", dialect, operation)));
                    }
                }
            }
        }
        request.validate()?;
        if request.target != Self::target() {
            return Err(CompilerHostError::new("BCEP_TARGET_UNSUPPORTED", "default compiler only emits the bro-portable target"));
        }
        context.check_cancelled()?;
        let portable = Self::lower(&request.module, context)?;
        context.check_cancelled()?;
        let bytes = serde_json::to_vec(&portable)
            .map_err(|error| CompilerHostError::new("BCEP_ARTIFACT_SERIALIZATION", error.to_string()))?;
        context.check_cancelled()?;
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let artifact = CompilerArtifact {
            artifact_id: format!("{}:{}", request.module.id, PORTABLE_FORMAT),
            media_type: PORTABLE_MEDIA_TYPE.into(),
            target: request.target.clone(),
            content_sha256: digest,
            bytes,
        };
        context.check_cancelled()?;
        Ok(CompileResponse {
            request_id: request.request_id.clone(),
            provider_id: DEFAULT_PROVIDER_ID.into(),
            provider_version: DEFAULT_PROVIDER_VERSION.into(),
            artifacts: vec![artifact],
            diagnostics: Vec::<CompilerDiagnostic>::new(),
        })
    }
}

/// Construct a host registry containing the shipped default compiler.
pub fn registry_with_default() -> Result<compiler_engine::CompilerRegistry, CompilerHostError> {
    let mut registry = compiler_engine::CompilerRegistry::new();
    registry.register(Box::new(DefaultCompiler::new()))?;
    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_engine::{CompileRequest, CompilerEngine};
    use ir::{Block, BlockId, BlockTerminator, Function, IrType, ProgramModule, TerminatorKind, Visibility};
    use std::collections::BTreeMap;

    fn sample() -> ProgramModule {
        ProgramModule { schema_version: PROGRAM_IR_SCHEMA_VERSION, id: "example".into(), source: None, functions: vec![Function {
            id: "fn.main".into(), name: "main".into(), visibility: Visibility::Public,
            parameters: vec![], result_type: IrType::Unit, effects: BTreeSet::new(), entry: BlockId("entry".into()),
            blocks: vec![Block { id: BlockId("entry".into()), parameters: vec![], instructions: vec![],
                terminator: Some(BlockTerminator { operation: TerminatorKind::Return { value: None }, source: None }), source: None }],
            source: None,
        }] }
    }

    fn request() -> CompileRequest {
        CompileRequest { request_id: "compile-1".into(), ir_schema: PROGRAM_IR_SCHEMA_VERSION,
            module: sample(), target: DefaultCompiler::target(), dialects: vec![], required_capabilities: BTreeSet::new(), options: Default::default() }
    }

    #[test]
    fn default_provider_honors_pre_cancelled_compile_context() {
        let provider = DefaultCompiler::new();
        let context = CompileContext::new();
        context.cancel();
        let error = provider.compile_with_context(&request(), &context).unwrap_err();
        assert_eq!(error.code, "BCEP_COMPILE_CANCELLED");
    }

    #[test]
    fn default_provider_is_registered_and_compiles_through_shared_host_contract() {
        let registry = registry_with_default().unwrap();
        let output = registry.compile(DEFAULT_PROVIDER_ID, &request()).unwrap();
        assert_eq!(output.artifacts.len(), 1);
        assert!(output.artifacts[0].validate_digest());
        assert_eq!(output.artifacts[0].target.abi, PORTABLE_ABI);
    }

    #[test]
    fn portable_artifact_preserves_source_spans_and_visibility() {
        let registry = registry_with_default().unwrap();
        let mut req = request();
        req.module.source = Some(ir::SourceSpan { source_id: "example.bro".into(), start_byte: 0, end_byte: 12 });
        req.module.functions[0].source = Some(ir::SourceSpan { source_id: "example.bro".into(), start_byte: 0, end_byte: 12 });
        req.module.functions[0].blocks[0].source = Some(ir::SourceSpan { source_id: "example.bro".into(), start_byte: 5, end_byte: 12 });
        let output = registry.compile(DEFAULT_PROVIDER_ID, &req).unwrap();
        let artifact: serde_json::Value = serde_json::from_slice(&output.artifacts[0].bytes).unwrap();
        assert_eq!(artifact["source"]["source_id"], "example.bro");
        assert_eq!(artifact["functions"][0]["visibility"], "public");
        assert_eq!(artifact["functions"][0]["source"]["source_id"], "example.bro");
        assert_eq!(artifact["functions"][0]["blocks"][0]["source"]["start_byte"], 5);
    }

    #[test]
    fn provider_descriptor_is_the_same_public_contract_as_third_party_providers() {
        let provider = DefaultCompiler::new();
        let descriptor = provider.descriptor();
        descriptor.validate().unwrap();
        assert_eq!(descriptor.provider_id, DEFAULT_PROVIDER_ID);
        assert_eq!(descriptor.protocol, ProtocolVersion::default());
    }

    #[test]
    fn unsupported_dialect_is_a_hard_error_not_silently_discarded() {
        let provider = DefaultCompiler::new();
        let mut module = sample();
        module.functions[0].blocks[0].instructions.push(ir::Instruction {
            result: None,
            operation: InstructionKind::Dialect { dialect: "vendor.math".into(), dialect_version: 1, operation: "special".into(), attributes: BTreeMap::new() },
            operands: vec![], source: None,
        });
        let mut req = request();
        req.module = module;
        req.dialects = vec![ir::DialectDescriptor { id: "vendor.math".into(), contract_version: 1, operations: vec![ir::DialectOperation {
            id: "special".into(), operands: vec![], result: None, effects: BTreeSet::new(), required_attributes: Default::default(),
        }] }];
        assert_eq!(provider.compile(&req).unwrap_err().code, "BCEP_UNSUPPORTED_DIALECT");
    }
}
