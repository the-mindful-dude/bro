//! Bro-owned semantic ProgramIR and its verifier.
//!
//! This representation is intentionally smaller than a universal IR. It defines
//! explicit semantics for a useful typed SSA subset and rejects malformed graphs.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const PROGRAM_IR_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlockId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ValueId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IrType {
    Unit,
    Bool,
    I64,
    F64,
    String,
    Named { namespace: String, name: String },
}

impl IrType {
    fn is_numeric(&self) -> bool {
        matches!(self, Self::I64 | Self::F64)
    }

    fn validate(&self) -> Result<(), String> {
        if let Self::Named { namespace, name } = self {
            if namespace.trim().is_empty() || name.trim().is_empty() {
                return Err("named types require non-empty namespace and name".into());
            }
        }
        Ok(())
    }

    fn supports_equality(&self) -> bool {
        matches!(self, Self::Bool | Self::I64 | Self::F64 | Self::String)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Literal {
    Bool(bool),
    I64(i64),
    F64(f64),
    String(String),
}

impl Literal {
    pub fn ty(&self) -> IrType {
        match self {
            Self::Bool(_) => IrType::Bool,
            Self::I64(_) => IrType::I64,
            Self::F64(_) => IrType::F64,
            Self::String(_) => IrType::String,
        }
    }

    fn validate(&self) -> Result<(), String> {
        if matches!(self, Self::F64(value) if !value.is_finite()) {
            return Err("floating-point constants must be finite IEEE-754 binary64 values".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub source_id: String,
    pub start_byte: u32,
    pub end_byte: u32,
}

impl SourceSpan {
    fn validate(&self) -> Result<(), String> {
        if self.source_id.trim().is_empty() {
            return Err("source id cannot be empty".into());
        }
        if self.start_byte > self.end_byte {
            return Err("source span start exceeds its end".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Private,
    Public,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EffectId(pub String);

impl EffectId {
    pub fn new(value: impl Into<String>) -> Result<Self, IrDialectError> {
        let value = value.into();
        if !valid_ir_identifier(&value) || !value.contains('.') {
            return Err(IrDialectError::new("IR_EFFECT_ID_INVALID", "effect identifiers must be namespaced non-empty identifiers"));
        }
        Ok(Self(value))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionParameter {
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueDefinition {
    pub id: ValueId,
    pub ty: IrType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instruction {
    pub result: Option<ValueDefinition>,
    pub operation: InstructionKind,
    pub operands: Vec<ValueId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum InstructionKind {
    Constant { literal: Literal },
    Add,
    Equal,
    Call { function: String },
    /// Operation owned by a registered, versioned dialect contract.
    Dialect {
        dialect: String,
        dialect_version: u32,
        operation: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, serde_json::Value>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IrAttributeKind { String, Bool, I64, F64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialectOperation {
    pub id: String,
    pub operands: Vec<IrType>,
    pub result: Option<IrType>,
    #[serde(default)]
    pub effects: BTreeSet<EffectId>,
    #[serde(default)]
    pub required_attributes: BTreeMap<String, IrAttributeKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialectDescriptor {
    pub id: String,
    pub contract_version: u32,
    pub operations: Vec<DialectOperation>,
}

#[derive(Debug, Clone, Default)]
pub struct DialectRegistry {
    dialects: BTreeMap<String, DialectDescriptor>,
}

impl DialectRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, descriptor: DialectDescriptor) -> Result<(), IrDialectError> {
        if !valid_ir_identifier(&descriptor.id) {
            return Err(IrDialectError::new("IR_DIALECT_ID_INVALID", "dialect id must be a non-empty identifier"));
        }
        if descriptor.contract_version == 0 {
            return Err(IrDialectError::new("IR_DIALECT_VERSION_INVALID", "dialect contract version must be greater than zero"));
        }
        if descriptor.operations.is_empty() {
            return Err(IrDialectError::new("IR_DIALECT_EMPTY", "dialect must declare at least one operation"));
        }
        let mut operation_ids = BTreeSet::new();
        for operation in &descriptor.operations {
            if !valid_ir_identifier(&operation.id) || !operation_ids.insert(operation.id.as_str()) {
                return Err(IrDialectError::new("IR_DIALECT_OPERATION_INVALID", format!("dialect '{}' contains an empty or duplicate operation id", descriptor.id)));
            }
            if operation.operands.iter().any(|ty| matches!(ty, IrType::Unit) || ty.validate().is_err())
                || operation.result.as_ref().is_some_and(|ty| matches!(ty, IrType::Unit) || ty.validate().is_err())
            {
                return Err(IrDialectError::new("IR_DIALECT_TYPE_INVALID", format!("operation '{}.{}' contains an invalid operand or result type", descriptor.id, operation.id)));
            }
            if operation.effects.iter().any(|effect| EffectId::new(effect.0.clone()).is_err()) {
                return Err(IrDialectError::new("IR_DIALECT_EFFECT_INVALID", format!("operation '{}.{}' contains an invalid effect identifier", descriptor.id, operation.id)));
            }
            if operation.required_attributes.keys().any(|key| !valid_ir_identifier(key)) {
                return Err(IrDialectError::new("IR_DIALECT_ATTRIBUTE_INVALID", format!("operation '{}.{}' contains an invalid attribute name", descriptor.id, operation.id)));
            }
        }
        if self.dialects.contains_key(&descriptor.id) {
            return Err(IrDialectError::new("IR_DIALECT_DUPLICATE", format!("dialect '{}' is already registered", descriptor.id)));
        }
        self.dialects.insert(descriptor.id.clone(), descriptor);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&DialectDescriptor> { self.dialects.get(id) }

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrDialectError { pub code: String, pub message: String }

impl IrDialectError {
    fn new(code: &str, message: impl Into<String>) -> Self { Self { code: code.into(), message: message.into() } }
}
impl std::fmt::Display for IrDialectError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for IrDialectError {}

fn valid_ir_identifier(value: &str) -> bool {
    !value.trim().is_empty()
        && value.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-'))
}

fn attribute_matches(value: &serde_json::Value, kind: IrAttributeKind) -> bool {
    match kind {
        IrAttributeKind::String => value.is_string(),
        IrAttributeKind::Bool => value.is_boolean(),
        IrAttributeKind::I64 => value.as_i64().is_some(),
        IrAttributeKind::F64 => value.as_f64().is_some_and(f64::is_finite),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: BlockId,
    #[serde(default)]
    pub parameters: Vec<ValueDefinition>,
    #[serde(default)]
    pub instructions: Vec<Instruction>,
    pub terminator: Option<BlockTerminator>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockTerminator {
    pub operation: TerminatorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TerminatorKind {
    Branch {
        target: BlockId,
        #[serde(default)]
        arguments: Vec<ValueId>,
    },
    ConditionalBranch {
        condition: ValueId,
        then_target: BlockId,
        #[serde(default)]
        then_arguments: Vec<ValueId>,
        else_target: BlockId,
        #[serde(default)]
        else_arguments: Vec<ValueId>,
    },
    Return {
        value: Option<ValueId>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub id: String,
    pub name: String,
    pub visibility: Visibility,
    #[serde(default)]
    pub parameters: Vec<FunctionParameter>,
    pub result_type: IrType,
    /// Upper bound of effects this function is permitted to perform transitively.
    #[serde(default)]
    pub effects: BTreeSet<EffectId>,
    pub entry: BlockId,
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramModule {
    pub schema_version: u32,
    pub id: String,
    #[serde(default)]
    pub functions: Vec<Function>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrDiagnostic {
    pub code: String,
    pub message: String,
    pub function: Option<String>,
    pub block: Option<String>,
    pub instruction: Option<usize>,
}

impl IrDiagnostic {
    fn module(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), function: None, block: None, instruction: None }
    }

    fn function(function: &Function, code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), function: Some(function.id.clone()), block: None, instruction: None }
    }

    fn block(function: &Function, block: &Block, code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), function: Some(function.id.clone()), block: Some(block.id.0.clone()), instruction: None }
    }

    fn instruction(function: &Function, block: &Block, index: usize, code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), function: Some(function.id.clone()), block: Some(block.id.0.clone()), instruction: Some(index) }
    }
}

impl ProgramModule {
    pub fn new(id: impl Into<String>) -> Self {
        Self { schema_version: PROGRAM_IR_SCHEMA_VERSION, id: id.into(), functions: Vec::new(), source: None }
    }

    pub fn verify(&self) -> Vec<IrDiagnostic> {
        self.verify_with_dialects(&DialectRegistry::new())
    }

    pub fn verify_with_dialects(&self, dialects: &DialectRegistry) -> Vec<IrDiagnostic> {
        let mut diagnostics = Vec::new();
        if self.schema_version != PROGRAM_IR_SCHEMA_VERSION {
            diagnostics.push(IrDiagnostic::module(
                "IR_UNSUPPORTED_SCHEMA",
                format!("module schema {} is unsupported; this implementation supports {}", self.schema_version, PROGRAM_IR_SCHEMA_VERSION),
            ));
        }
        if self.id.trim().is_empty() {
            diagnostics.push(IrDiagnostic::module("IR_MODULE_ID_EMPTY", "module id cannot be empty"));
        }
        if let Some(source) = &self.source {
            if let Err(message) = source.validate() {
                diagnostics.push(IrDiagnostic::module("IR_SOURCE_SPAN_INVALID", message));
            }
        }

        let mut function_ids = BTreeSet::new();
        let mut functions_by_name = BTreeMap::new();
        for function in &self.functions {
            if function.id.trim().is_empty() || !function_ids.insert(function.id.as_str()) {
                diagnostics.push(IrDiagnostic::function(function, "IR_FUNCTION_ID_INVALID", "function id is empty or duplicated"));
            }
            if function.name.trim().is_empty() {
                diagnostics.push(IrDiagnostic::function(function, "IR_FUNCTION_NAME_EMPTY", "function name cannot be empty"));
            }
            if functions_by_name.insert(function.name.as_str(), function).is_some() {
                diagnostics.push(IrDiagnostic::function(function, "IR_FUNCTION_NAME_DUPLICATE", format!("function '{}' is declared more than once", function.name)));
            }
            if let Some(source) = &function.source {
                if let Err(message) = source.validate() {
                    diagnostics.push(IrDiagnostic::function(function, "IR_SOURCE_SPAN_INVALID", message));
                }
            }
            let mut parameter_names = BTreeSet::new();
            for parameter in &function.parameters {
                if parameter.name.trim().is_empty() || !parameter_names.insert(parameter.name.as_str()) {
                    diagnostics.push(IrDiagnostic::function(function, "IR_PARAMETER_NAME_INVALID", "function parameter name is empty or duplicated"));
                }
                if matches!(parameter.ty, IrType::Unit) {
                    diagnostics.push(IrDiagnostic::function(function, "IR_PARAMETER_UNIT_TYPE", "function parameters cannot have unit type"));
                }
                if let Err(message) = parameter.ty.validate() {
                    diagnostics.push(IrDiagnostic::function(function, "IR_TYPE_INVALID", message));
                }
            }
            if let Err(message) = function.result_type.validate() {
                diagnostics.push(IrDiagnostic::function(function, "IR_TYPE_INVALID", message));
            }
            if function.effects.iter().any(|effect| EffectId::new(effect.0.clone()).is_err()) {
                diagnostics.push(IrDiagnostic::function(function, "IR_EFFECT_ID_INVALID", "function contains an invalid effect identifier"));
            }
        }

        for function in &self.functions {
            verify_function(function, &functions_by_name, dialects, &mut diagnostics);
        }
        diagnostics
    }

    /// Serialize a verified module using the stable field and vector ordering
    /// represented by this schema. This is deterministic for the same IR value.
    pub fn to_canonical_json(&self) -> Result<String, Vec<IrDiagnostic>> {
        self.to_canonical_json_with_dialects(&DialectRegistry::new())
    }

    pub fn to_canonical_json_with_dialects(&self, dialects: &DialectRegistry) -> Result<String, Vec<IrDiagnostic>> {
        let diagnostics = self.verify_with_dialects(dialects);
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        serde_json::to_string(self).map_err(|error| vec![
            IrDiagnostic::module("IR_SERIALIZATION_FAILED", error.to_string())
        ])
    }

    pub fn from_json(source: &str) -> Result<Self, IrDecodeError> {
        Self::from_json_with_dialects(source, &DialectRegistry::new())
    }

    pub fn from_json_with_dialects(source: &str, dialects: &DialectRegistry) -> Result<Self, IrDecodeError> {
        let module: Self = serde_json::from_str(source).map_err(IrDecodeError::Malformed)?;
        if module.schema_version != PROGRAM_IR_SCHEMA_VERSION {
            return Err(IrDecodeError::UnsupportedSchema {
                found: module.schema_version,
                supported: PROGRAM_IR_SCHEMA_VERSION,
            });
        }
        let diagnostics = module.verify_with_dialects(dialects);
        if !diagnostics.is_empty() {
            return Err(IrDecodeError::Invalid(diagnostics));
        }
        Ok(module)
    }
}

#[derive(Debug)]
pub enum IrDecodeError {
    Malformed(serde_json::Error),
    UnsupportedSchema { found: u32, supported: u32 },
    Invalid(Vec<IrDiagnostic>),
}

impl std::fmt::Display for IrDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(error) => write!(formatter, "malformed ProgramIR JSON: {error}"),
            Self::UnsupportedSchema { found, supported } => write!(formatter, "ProgramIR schema {found} is unsupported; supported schema is {supported}"),
            Self::Invalid(diagnostics) => write!(formatter, "ProgramIR failed verification with {} diagnostic(s)", diagnostics.len()),
        }
    }
}

impl std::error::Error for IrDecodeError {}

fn verify_function(
    function: &Function,
    functions: &BTreeMap<&str, &Function>,
    dialects: &DialectRegistry,
    diagnostics: &mut Vec<IrDiagnostic>,
) {
    if function.blocks.is_empty() {
        diagnostics.push(IrDiagnostic::function(function, "IR_FUNCTION_NO_BLOCKS", "function must contain at least one block"));
        return;
    }
    let mut blocks = BTreeMap::new();
    for block in &function.blocks {
        if block.id.0.trim().is_empty() || blocks.insert(block.id.clone(), block).is_some() {
            diagnostics.push(IrDiagnostic::block(function, block, "IR_BLOCK_ID_INVALID", "block id is empty or duplicated"));
        }
        if let Some(source) = &block.source {
            if let Err(message) = source.validate() {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_SOURCE_SPAN_INVALID", message));
            }
        }
    }
    let Some(entry) = blocks.get(&function.entry) else {
        diagnostics.push(IrDiagnostic::function(function, "IR_ENTRY_BLOCK_MISSING", format!("entry block '{}' does not exist", function.entry.0)));
        return;
    };
    if entry.parameters.len() != function.parameters.len()
        || entry.parameters.iter().zip(&function.parameters).any(|(value, parameter)| value.ty != parameter.ty)
    {
        diagnostics.push(IrDiagnostic::block(function, entry, "IR_ENTRY_SIGNATURE_MISMATCH", "entry block parameters must match the function signature in count and type"));
    }

    let mut function_value_ids = BTreeSet::new();
    for block in &function.blocks {
        let mut values: BTreeMap<ValueId, IrType> = BTreeMap::new();
        for parameter in &block.parameters {
            if parameter.id.0.trim().is_empty() || !function_value_ids.insert(parameter.id.clone()) {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_VALUE_ID_DUPLICATE", "SSA value id is empty or duplicated within the function"));
            } else {
                values.insert(parameter.id.clone(), parameter.ty.clone());
            }
            if let Err(message) = parameter.ty.validate() {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_TYPE_INVALID", message));
            }
            if matches!(parameter.ty, IrType::Unit) {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_VALUE_UNIT_TYPE", "SSA values cannot have unit type"));
            }
        }

        for (index, instruction) in block.instructions.iter().enumerate() {
            if let Some(source) = &instruction.source {
                if let Err(message) = source.validate() {
                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_SOURCE_SPAN_INVALID", message));
                }
            }
            let operand_types = instruction.operands.iter().map(|operand| {
                values.get(operand).cloned().ok_or_else(|| format!("operand '{}' is undefined or used before its definition", operand.0))
            }).collect::<Result<Vec<_>, _>>();
            let operand_types = match operand_types {
                Ok(types) => types,
                Err(message) => {
                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_SSA_USE_BEFORE_DEF", message));
                    Vec::new()
                }
            };
            let expected_result = match &instruction.operation {
                InstructionKind::Constant { literal } => {
                    if !instruction.operands.is_empty() {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_CONSTANT_ARITY", "constant instruction cannot have operands"));
                    }
                    if let Err(message) = literal.validate() {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_LITERAL_INVALID", message));
                    }
                    Some(literal.ty())
                }
                InstructionKind::Add => {
                    if operand_types.len() != 2 || operand_types.first() != operand_types.get(1) || !operand_types.first().is_some_and(IrType::is_numeric) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_ADD_TYPES", "add requires two operands of the same numeric type"));
                        None
                    } else { operand_types.first().cloned() }
                }
                InstructionKind::Equal => {
                    if operand_types.len() != 2 || operand_types.first() != operand_types.get(1) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_EQUAL_TYPES", "equal requires two operands of the same type"));
                        None
                    } else if !operand_types.first().is_some_and(IrType::supports_equality) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_EQUAL_UNSUPPORTED_TYPE", "equality is defined only for bool, i64, f64, and string"));
                        None
                    } else { Some(IrType::Bool) }
                }
                InstructionKind::Call { function: target } => {
                    if let Some(callee) = functions.get(target.as_str()) {
                        if operand_types.len() != callee.parameters.len()
                            || operand_types.iter().zip(&callee.parameters).any(|(actual, expected)| actual != &expected.ty)
                        {
                            diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_CALL_ARGUMENTS", format!("call to '{}' does not match its parameter signature", target)));
                            None
                        } else {
                            for effect in &callee.effects {
                                if !function.effects.contains(effect) {
                                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_EFFECT_NOT_DECLARED", format!("call to '{}' requires undeclared effect '{}'", target, effect.0)));
                                }
                            }
                            if callee.result_type == IrType::Unit { None } else { Some(callee.result_type.clone()) }
                        }
                    } else {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_CALL_TARGET_MISSING", format!("called function '{}' is not declared in this module", target)));
                        None
                    }
                },
                InstructionKind::Dialect { dialect, dialect_version, operation, attributes } => {
                    if let Some(descriptor) = dialects.get(dialect).filter(|descriptor| descriptor.contract_version == *dialect_version) {
                        if let Some(contract) = descriptor.operations.iter().find(|candidate| candidate.id == *operation) {
                            if operand_types != contract.operands {
                                diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_DIALECT_OPERAND_TYPES", format!("dialect operation '{}.{}' expects operand types {:?}, received {:?}", dialect, operation, contract.operands, operand_types)));
                            }
                            for (name, kind) in &contract.required_attributes {
                                match attributes.get(name) {
                                    Some(value) if attribute_matches(value, *kind) => {}
                                    Some(_) => diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_DIALECT_ATTRIBUTE_TYPE", format!("attribute '{}' for '{}.{}' has the wrong type", name, dialect, operation))),
                                    None => diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_DIALECT_ATTRIBUTE_MISSING", format!("attribute '{}' is required by '{}.{}'", name, dialect, operation))),
                                }
                            }
                            for name in attributes.keys() {
                                if !contract.required_attributes.contains_key(name) {
                                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_DIALECT_ATTRIBUTE_UNKNOWN", format!("attribute '{}' is not declared by '{}.{}'", name, dialect, operation)));
                                }
                            }
                            for effect in &contract.effects {
                                if !function.effects.contains(effect) {
                                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_EFFECT_NOT_DECLARED", format!("dialect operation '{}.{}' requires undeclared effect '{}'", dialect, operation, effect.0)));
                                }
                            }
                            contract.result.clone()
                        } else {
                            diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_DIALECT_OPERATION_UNKNOWN", format!("dialect operation '{}.{}' is not registered", dialect, operation)));
                            None
                        }
                    } else {
                        let code = if dialects.get(dialect).is_some() { "IR_DIALECT_VERSION_MISMATCH" } else { "IR_DIALECT_UNKNOWN" };
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, code, format!("dialect '{}' version {} is not registered", dialect, dialect_version)));
                        None
                    }
                }
            };

            match (&instruction.result, expected_result) {
                (Some(result), Some(expected)) if result.ty == expected => {
                    if result.id.0.trim().is_empty() || !function_value_ids.insert(result.id.clone()) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_VALUE_ID_DUPLICATE", "SSA value id is empty or duplicated within the function"));
                    } else {
                        values.insert(result.id.clone(), result.ty.clone());
                    }
                    if let Err(message) = result.ty.validate() {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_TYPE_INVALID", message));
                    }
                }
                (Some(result), Some(_)) => {
                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_RESULT_TYPE_MISMATCH", "instruction result type does not match operation type"));
                    if result.id.0.trim().is_empty() || !function_value_ids.insert(result.id.clone()) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_VALUE_ID_DUPLICATE", "SSA value id is empty or duplicated within the function"));
                    } else {
                        values.insert(result.id.clone(), result.ty.clone());
                    }
                    if let Err(message) = result.ty.validate() {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_TYPE_INVALID", message));
                    }
                }
                (None, Some(_)) => diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_RESULT_MISSING", "value-producing instruction must define a result")),
                (Some(result), None) => {
                    diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_RESULT_UNEXPECTED", "unit or invalid instruction cannot define a result"));
                    if result.id.0.trim().is_empty() || !function_value_ids.insert(result.id.clone()) {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_VALUE_ID_DUPLICATE", "SSA value id is empty or duplicated within the function"));
                    } else {
                        values.insert(result.id.clone(), result.ty.clone());
                    }
                    if let Err(message) = result.ty.validate() {
                        diagnostics.push(IrDiagnostic::instruction(function, block, index, "IR_TYPE_INVALID", message));
                    }
                }
                (None, None) => {}
            }
        }

        let Some(terminator) = &block.terminator else {
            diagnostics.push(IrDiagnostic::block(function, block, "IR_TERMINATOR_MISSING", "every basic block must have a terminator"));
            continue;
        };
        if let Some(source) = &terminator.source {
            if let Err(message) = source.validate() {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_SOURCE_SPAN_INVALID", message));
            }
        }
        let lookup = |id: &ValueId| values.get(id);
        let check_edge = |target: &BlockId, arguments: &[ValueId], diagnostics: &mut Vec<IrDiagnostic>| {
            let Some(target_block) = blocks.get(target) else {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_BRANCH_TARGET_MISSING", format!("branch target '{}' does not exist", target.0)));
                return;
            };
            if arguments.len() != target_block.parameters.len() {
                diagnostics.push(IrDiagnostic::block(function, block, "IR_BRANCH_ARGUMENT_COUNT", format!("branch to '{}' supplies {} argument(s), expected {}", target.0, arguments.len(), target_block.parameters.len())));
                return;
            }
            for (argument, parameter) in arguments.iter().zip(&target_block.parameters) {
                match lookup(argument) {
                    Some(actual) if actual == &parameter.ty => {}
                    Some(_) => diagnostics.push(IrDiagnostic::block(function, block, "IR_BRANCH_ARGUMENT_TYPE", format!("branch argument '{}' has an incompatible type for target '{}'", argument.0, target.0))),
                    None => diagnostics.push(IrDiagnostic::block(function, block, "IR_BRANCH_ARGUMENT_UNDEFINED", format!("branch argument '{}' is undefined", argument.0))),
                }
            }
        };
        match &terminator.operation {
            TerminatorKind::Branch { target, arguments } => check_edge(target, arguments, diagnostics),
            TerminatorKind::ConditionalBranch { condition, then_target, then_arguments, else_target, else_arguments } => {
                match lookup(condition) {
                    Some(IrType::Bool) => {}
                    Some(_) => diagnostics.push(IrDiagnostic::block(function, block, "IR_CONDITION_NOT_BOOL", "conditional branch condition must be bool")),
                    None => diagnostics.push(IrDiagnostic::block(function, block, "IR_CONDITION_UNDEFINED", format!("condition '{}' is undefined", condition.0))),
                }
                check_edge(then_target, then_arguments, diagnostics);
                check_edge(else_target, else_arguments, diagnostics);
            }
            TerminatorKind::Return { value } => match (value.as_ref().and_then(lookup), &function.result_type, value) {
                (None, IrType::Unit, None) => {}
                (Some(actual), expected, Some(_)) if actual == expected => {}
                (None, _, Some(id)) => diagnostics.push(IrDiagnostic::block(function, block, "IR_RETURN_VALUE_UNDEFINED", format!("return value '{}' is undefined", id.0))),
                (_, IrType::Unit, Some(_)) => diagnostics.push(IrDiagnostic::block(function, block, "IR_RETURN_VALUE_UNEXPECTED", "unit function cannot return a value")),
                (_, _, None) => diagnostics.push(IrDiagnostic::block(function, block, "IR_RETURN_VALUE_MISSING", "non-unit function must return a value")),
                (Some(_), _, Some(_)) => diagnostics.push(IrDiagnostic::block(function, block, "IR_RETURN_TYPE_MISMATCH", "returned value does not match function result type")),
            },
        }
    }
}

/// Versioned declaration of an IR transformation pass and its dialect contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IrPassDescriptor {
    pub id: String,
    pub version: u32,
    #[serde(default)]
    pub required_dialects: BTreeMap<String, u32>,
    #[serde(default)]
    pub produced_dialects: BTreeMap<String, u32>,
}

/// A transformation is isolated from orchestration and must return a candidate module.
pub trait IrPass: Send + Sync {
    fn descriptor(&self) -> IrPassDescriptor;
    fn run(&self, module: ProgramModule) -> Result<ProgramModule, Vec<IrDiagnostic>>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassPipelineOutput {
    pub module: ProgramModule,
    pub applied_passes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassPipelineError {
    pub pass_id: Option<String>,
    pub diagnostics: Vec<IrDiagnostic>,
}

impl std::fmt::Display for PassPipelineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.pass_id {
            Some(pass_id) => write!(formatter, "IR pass '{pass_id}' failed with {} diagnostic(s)", self.diagnostics.len()),
            None => write!(formatter, "IR pipeline input failed verification with {} diagnostic(s)", self.diagnostics.len()),
        }
    }
}
impl std::error::Error for PassPipelineError {}

/// Deterministic pass sequence with verification at every transformation boundary.
///
/// Each pass receives an owned candidate. A failed pass or invalid output is
/// discarded; only a verified candidate is committed to the next pipeline stage.
pub struct IrPassManager {
    dialects: DialectRegistry,
    passes: Vec<Box<dyn IrPass>>,
}

impl IrPassManager {
    pub fn new(dialects: DialectRegistry) -> Self {
        Self { dialects, passes: Vec::new() }
    }

    pub fn register(&mut self, pass: Box<dyn IrPass>) -> Result<(), IrDialectError> {
        let descriptor = pass.descriptor();
        if !valid_ir_identifier(&descriptor.id) || descriptor.version == 0 {
            return Err(IrDialectError::new("IR_PASS_ID_INVALID", "pass id must be a valid identifier and version must be greater than zero"));
        }
        if self.passes.iter().any(|registered| registered.descriptor().id == descriptor.id) {
            return Err(IrDialectError::new("IR_PASS_DUPLICATE", format!("pass '{}' is already registered", descriptor.id)));
        }
        for (dialect, version) in descriptor.required_dialects.iter().chain(&descriptor.produced_dialects) {
            if !self.dialects.get(dialect).is_some_and(|registered| registered.contract_version == *version) {
                return Err(IrDialectError::new("IR_PASS_DIALECT_UNAVAILABLE", format!("pass '{}' requires unavailable dialect '{}' version {}", descriptor.id, dialect, version)));
            }
        }
        self.passes.push(pass);
        Ok(())
    }

    pub fn run(&self, module: ProgramModule) -> Result<PassPipelineOutput, PassPipelineError> {
        let diagnostics = module.verify_with_dialects(&self.dialects);
        if !diagnostics.is_empty() {
            return Err(PassPipelineError { pass_id: None, diagnostics });
        }
        let mut current = module;
        let mut applied_passes = Vec::with_capacity(self.passes.len());
        for pass in &self.passes {
            let descriptor = pass.descriptor();
            match pass.run(current.clone()) {
                Ok(candidate) => {
                    let diagnostics = candidate.verify_with_dialects(&self.dialects);
                    if !diagnostics.is_empty() {
                        return Err(PassPipelineError { pass_id: Some(descriptor.id), diagnostics });
                    }
                    current = candidate;
                    applied_passes.push(format!("{}@{}", descriptor.id, descriptor.version));
                }
                Err(diagnostics) => {
                    return Err(PassPipelineError { pass_id: Some(descriptor.id), diagnostics });
                }
            }
        }
        Ok(PassPipelineOutput { module: current, applied_passes })
    }
}

/// Folds same-block constant integer and finite floating-point additions.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConstantFoldPass;

impl IrPass for ConstantFoldPass {
    fn descriptor(&self) -> IrPassDescriptor {
        IrPassDescriptor {
            id: "bro.ir.constant-fold".into(),
            version: 1,
            required_dialects: BTreeMap::new(),
            produced_dialects: BTreeMap::new(),
        }
    }

    fn run(&self, mut module: ProgramModule) -> Result<ProgramModule, Vec<IrDiagnostic>> {
        for function in &mut module.functions {
            for block in &mut function.blocks {
                let mut constants = BTreeMap::<ValueId, Literal>::new();
                for instruction in &mut block.instructions {
                    match instruction.operation.clone() {
                        InstructionKind::Constant { literal } => {
                            if let Some(result) = &instruction.result {
                                constants.insert(result.id.clone(), literal);
                            }
                        }
                        InstructionKind::Add if instruction.operands.len() == 2 => {
                            let left = constants.get(&instruction.operands[0]);
                            let right = constants.get(&instruction.operands[1]);
                            let folded = match (left, right) {
                                (Some(Literal::I64(left)), Some(Literal::I64(right))) =>
                                    Some(Literal::I64(left.wrapping_add(*right))),
                                (Some(Literal::F64(left)), Some(Literal::F64(right))) => {
                                    let value = *left + *right;
                                    value.is_finite().then_some(Literal::F64(value))
                                }
                                _ => None,
                            };
                            if let (Some(literal), Some(result)) = (folded, instruction.result.as_ref()) {
                                instruction.operation = InstructionKind::Constant { literal: literal.clone() };
                                instruction.operands.clear();
                                constants.insert(result.id.clone(), literal);
                            } else if let Some(result) = &instruction.result {
                                constants.remove(&result.id);
                            }
                        }
                        _ => {
                            if let Some(result) = &instruction.result {
                                constants.remove(&result.id);
                            }
                        }
                    }
                }
            }
        }
        Ok(module)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(id: &str, ty: IrType) -> ValueDefinition {
        ValueDefinition { id: ValueId(id.into()), ty }
    }

    fn add_module() -> ProgramModule {
        ProgramModule {
            schema_version: PROGRAM_IR_SCHEMA_VERSION,
            id: "sample".into(),
            source: None,
            functions: vec![Function {
                id: "fn.add".into(),
                name: "add".into(),
                visibility: Visibility::Public,
                parameters: vec![
                    FunctionParameter { name: "left".into(), ty: IrType::I64 },
                    FunctionParameter { name: "right".into(), ty: IrType::I64 },
                ],
                result_type: IrType::I64,
                effects: BTreeSet::new(),
                entry: BlockId("entry".into()),
                blocks: vec![Block {
                    id: BlockId("entry".into()),
                    parameters: vec![value("v.left", IrType::I64), value("v.right", IrType::I64)],
                    instructions: vec![Instruction {
                        result: Some(value("v.sum", IrType::I64)),
                        operation: InstructionKind::Add,
                        operands: vec![ValueId("v.left".into()), ValueId("v.right".into())],
                        source: None,
                    }],
                    terminator: Some(BlockTerminator {
                        operation: TerminatorKind::Return { value: Some(ValueId("v.sum".into())) },
                        source: None,
                    }),
                    source: None,
                }],
                source: None,
            }],
        }
    }

    #[test]
    fn verifies_typed_ssa_function_and_round_trips_canonical_json() {
        let module = add_module();
        assert!(module.verify().is_empty());
        let json = module.to_canonical_json().unwrap();
        let decoded = ProgramModule::from_json(&json).unwrap();
        assert_eq!(decoded, module);
        assert_eq!(decoded.to_canonical_json().unwrap(), json);
    }

    #[test]
    fn rejects_use_before_definition_and_duplicate_values() {
        let mut module = add_module();
        let block = &mut module.functions[0].blocks[0];
        block.instructions[0].operands[0] = ValueId("v.future".into());
        block.instructions.push(Instruction {
            result: Some(value("v.sum", IrType::I64)),
            operation: InstructionKind::Constant { literal: Literal::I64(4) },
            operands: vec![],
            source: None,
        });
        block.instructions.push(Instruction {
            result: Some(value("v.sum", IrType::I64)),
            operation: InstructionKind::Constant { literal: Literal::I64(5) },
            operands: vec![],
            source: None,
        });
        let diagnostics = module.verify();
        assert!(diagnostics.iter().any(|d| d.code == "IR_SSA_USE_BEFORE_DEF"));
        assert!(diagnostics.iter().any(|d| d.code == "IR_VALUE_ID_DUPLICATE"));
    }

    #[test]
    fn verifies_control_flow_edges_and_block_parameters() {
        let mut module = add_module();
        {
        let function = &mut module.functions[0];
        function.blocks.push(Block {
            id: BlockId("exit".into()),
            parameters: vec![value("v.result", IrType::I64)],
            instructions: vec![],
            terminator: Some(BlockTerminator {
                operation: TerminatorKind::Return { value: Some(ValueId("v.result".into())) },
                source: None,
            }),
            source: None,
        });
        function.blocks[0].terminator = Some(BlockTerminator {
            operation: TerminatorKind::Branch {
                target: BlockId("exit".into()),
                arguments: vec![ValueId("v.sum".into())],
            },
            source: None,
        });
        }
        assert!(module.verify().is_empty());
        module.functions[0].blocks[0].terminator.as_mut().unwrap().operation = TerminatorKind::Branch {
            target: BlockId("exit".into()),
            arguments: vec![],
        };
        assert!(module.verify().iter().any(|d| d.code == "IR_BRANCH_ARGUMENT_COUNT"));
    }

    #[test]
    fn checks_direct_call_signatures_and_return_types() {
        let mut module = add_module();
        let caller = Function {
            id: "fn.caller".into(),
            name: "caller".into(),
            visibility: Visibility::Private,
            parameters: vec![],
            result_type: IrType::I64,
            effects: BTreeSet::new(),
            entry: BlockId("entry.caller".into()),
            blocks: vec![Block {
                id: BlockId("entry.caller".into()),
                parameters: vec![],
                instructions: vec![Instruction {
                    result: Some(value("v.call", IrType::I64)),
                    operation: InstructionKind::Call { function: "add".into() },
                    operands: vec![],
                    source: None,
                }],
                terminator: Some(BlockTerminator {
                    operation: TerminatorKind::Return { value: Some(ValueId("v.call".into())) },
                    source: None,
                }),
                source: None,
            }],
            source: None,
        };
        module.functions.push(caller);
        assert!(module.verify().iter().any(|d| d.code == "IR_CALL_ARGUMENTS"));
    }

    #[test]
    fn enforces_function_wide_ssa_identity_and_rejects_non_finite_literals() {
        let mut module = add_module();
        module.functions[0].blocks.push(Block {
            id: BlockId("other".into()),
            parameters: vec![value("v.left", IrType::I64)],
            instructions: vec![Instruction {
                result: Some(value("v.nan", IrType::F64)),
                operation: InstructionKind::Constant { literal: Literal::F64(f64::NAN) },
                operands: vec![],
                source: None,
            }],
            terminator: Some(BlockTerminator {
                operation: TerminatorKind::Return { value: Some(ValueId("v.left".into())) },
                source: None,
            }),
            source: None,
        });
        let diagnostics = module.verify();
        assert!(diagnostics.iter().any(|d| d.code == "IR_VALUE_ID_DUPLICATE"));
        assert!(diagnostics.iter().any(|d| d.code == "IR_LITERAL_INVALID"));
    }

    #[test]
    fn equality_rejects_opaque_named_types_without_a_dialect_contract() {
        let mut module = add_module();
        let (left_type, right_type) = {
            let function = &mut module.functions[0];
            let block = &mut function.blocks[0];
            block.parameters[0].ty = IrType::Named { namespace: "domain".into(), name: "Order".into() };
            block.parameters[1].ty = IrType::Named { namespace: "domain".into(), name: "Order".into() };
            block.instructions[0].operation = InstructionKind::Equal;
            block.instructions[0].result = Some(value("v.equal", IrType::Bool));
            block.terminator.as_mut().unwrap().operation = TerminatorKind::Return { value: Some(ValueId("v.equal".into())) };
            (block.parameters[0].ty.clone(), block.parameters[1].ty.clone())
        };
        module.functions[0].result_type = IrType::Bool;
        module.functions[0].parameters[0].ty = left_type;
        module.functions[0].parameters[1].ty = right_type;
        assert!(module.verify().iter().any(|d| d.code == "IR_EQUAL_UNSUPPORTED_TYPE"));
    }

    fn sample_dialect() -> DialectDescriptor {
        DialectDescriptor {
            id: "bro.math".into(),
            contract_version: 2,
            operations: vec![DialectOperation {
                id: "multiply".into(),
                operands: vec![IrType::I64, IrType::I64],
                result: Some(IrType::I64),
                effects: BTreeSet::from([EffectId("math.rounding".into())]),
                required_attributes: BTreeMap::from([
                    ("rounding".into(), IrAttributeKind::String),
                    ("saturating".into(), IrAttributeKind::Bool),
                ]),
            }],
        }
    }

    #[test]
    fn versioned_dialect_operations_verify_and_round_trip_with_registry() {
        let mut module = add_module();
        let instruction = &mut module.functions[0].blocks[0].instructions[0];
        instruction.operation = InstructionKind::Dialect {
            dialect: "bro.math".into(),
            dialect_version: 2,
            operation: "multiply".into(),
            attributes: BTreeMap::from([
                ("rounding".into(), serde_json::json!("nearest")),
                ("saturating".into(), serde_json::json!(true)),
            ]),
        };
        let mut registry = DialectRegistry::new();
        registry.register(sample_dialect()).unwrap();
        module.functions[0].effects.insert(EffectId("math.rounding".into()));
        assert!(module.verify_with_dialects(&registry).is_empty());
        let json = module.to_canonical_json_with_dialects(&registry).unwrap();
        assert_eq!(ProgramModule::from_json_with_dialects(&json, &registry).unwrap(), module);
    }

    #[test]
    fn dialect_registry_rejects_duplicates_and_verifier_rejects_unknown_version_or_attributes() {
        let mut registry = DialectRegistry::new();
        registry.register(sample_dialect()).unwrap();
        assert_eq!(registry.register(sample_dialect()).unwrap_err().code, "IR_DIALECT_DUPLICATE");
        let mut module = add_module();
        module.functions[0].blocks[0].instructions[0].operation = InstructionKind::Dialect {
            dialect: "bro.math".into(),
            dialect_version: 1,
            operation: "multiply".into(),
            attributes: BTreeMap::from([("extra".into(), serde_json::json!(7))]),
        };
        assert!(module.verify_with_dialects(&registry).iter().any(|diagnostic| diagnostic.code == "IR_DIALECT_VERSION_MISMATCH"));
        if let InstructionKind::Dialect { dialect_version, attributes, .. } = &mut module.functions[0].blocks[0].instructions[0].operation {
            *dialect_version = 2;
            attributes.insert("rounding".into(), serde_json::json!(true));
            attributes.insert("saturating".into(), serde_json::json!(true));
        }
        let diagnostics = module.verify_with_dialects(&registry);
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.code == "IR_DIALECT_ATTRIBUTE_TYPE"));
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.code == "IR_DIALECT_ATTRIBUTE_UNKNOWN"));
    }

    #[test]
    fn enforces_declared_effects_across_dialect_operations_and_calls() {
        let mut module = add_module();
        let effect = EffectId("math.rounding".into());
        module.functions[0].blocks[0].instructions[0].operation = InstructionKind::Dialect {
            dialect: "bro.math".into(),
            dialect_version: 2,
            operation: "multiply".into(),
            attributes: BTreeMap::from([
                ("rounding".into(), serde_json::json!("nearest")),
                ("saturating".into(), serde_json::json!(true)),
            ]),
        };
        let mut registry = DialectRegistry::new();
        registry.register(sample_dialect()).unwrap();
        assert!(module.verify_with_dialects(&registry).iter().any(|diagnostic| diagnostic.code == "IR_EFFECT_NOT_DECLARED"));
        module.functions[0].effects.insert(effect.clone());
        assert!(module.verify_with_dialects(&registry).is_empty());

        let mut caller = Function {
            id: "fn.caller".into(),
            name: "caller".into(),
            visibility: Visibility::Private,
            parameters: vec![],
            result_type: IrType::I64,
            effects: BTreeSet::new(),
            entry: BlockId("entry.caller".into()),
            blocks: vec![Block {
                id: BlockId("entry.caller".into()),
                parameters: vec![],
                instructions: vec![Instruction {
                    result: Some(value("v.call", IrType::I64)),
                    operation: InstructionKind::Call { function: "add".into() },
                    operands: vec![ValueId("v.left".into()), ValueId("v.right".into())],
                    source: None,
                }],
                terminator: Some(BlockTerminator {
                    operation: TerminatorKind::Return { value: Some(ValueId("v.call".into())) },
                    source: None,
                }),
                source: None,
            }],
            source: None,
        };
        caller.parameters = vec![
            FunctionParameter { name: "left".into(), ty: IrType::I64 },
            FunctionParameter { name: "right".into(), ty: IrType::I64 },
        ];
        caller.blocks[0].parameters = vec![value("v.left", IrType::I64), value("v.right", IrType::I64)];
        let mut callee_module = add_module();
        callee_module.functions[0].effects.insert(effect);
        callee_module.functions.push(caller);
        assert!(callee_module.verify().iter().any(|diagnostic| diagnostic.code == "IR_EFFECT_NOT_DECLARED"));
        callee_module.functions[1].effects.insert(EffectId("math.rounding".into()));
        assert!(callee_module.verify().is_empty());
    }

    #[test]
    fn pass_manager_runs_verified_constant_folding_pipeline() {
        let mut module = add_module();
        let function = &mut module.functions[0];
        function.parameters.clear();
        function.result_type = IrType::I64;
        let block = &mut function.blocks[0];
        block.parameters.clear();
        block.instructions = vec![
            Instruction { result: Some(value("v.two", IrType::I64)), operation: InstructionKind::Constant { literal: Literal::I64(2) }, operands: vec![], source: None },
            Instruction { result: Some(value("v.three", IrType::I64)), operation: InstructionKind::Constant { literal: Literal::I64(3) }, operands: vec![], source: None },
            Instruction { result: Some(value("v.five", IrType::I64)), operation: InstructionKind::Add, operands: vec![ValueId("v.two".into()), ValueId("v.three".into())], source: None },
        ];
        block.terminator.as_mut().unwrap().operation = TerminatorKind::Return { value: Some(ValueId("v.five".into())) };
        let mut manager = IrPassManager::new(DialectRegistry::new());
        manager.register(Box::new(ConstantFoldPass)).unwrap();
        let output = manager.run(module).unwrap();
        assert_eq!(output.applied_passes, vec!["bro.ir.constant-fold@1"]);
        assert!(matches!(
            output.module.functions[0].blocks[0].instructions[2].operation,
            InstructionKind::Constant { literal: Literal::I64(5) }
        ));
        assert!(output.module.verify().is_empty());
    }

    struct InvalidPass;
    impl IrPass for InvalidPass {
        fn descriptor(&self) -> IrPassDescriptor {
            IrPassDescriptor { id: "test.invalid".into(), version: 1, required_dialects: BTreeMap::new(), produced_dialects: BTreeMap::new() }
        }
        fn run(&self, mut module: ProgramModule) -> Result<ProgramModule, Vec<IrDiagnostic>> {
            module.functions[0].blocks[0].terminator = None;
            Ok(module)
        }
    }

    #[test]
    fn pass_manager_rejects_invalid_pass_output_and_duplicate_registration() {
        let mut manager = IrPassManager::new(DialectRegistry::new());
        manager.register(Box::new(InvalidPass)).unwrap();
        assert_eq!(manager.register(Box::new(InvalidPass)).unwrap_err().code, "IR_PASS_DUPLICATE");
        let error = manager.run(add_module()).unwrap_err();
        assert_eq!(error.pass_id.as_deref(), Some("test.invalid"));
        assert!(error.diagnostics.iter().any(|diagnostic| diagnostic.code == "IR_TERMINATOR_MISSING"));
    }

    #[test]
    fn rejects_unknown_schema_and_invalid_source_ranges() {
        let mut module = add_module();
        module.schema_version = 99;
        module.source = Some(SourceSpan { source_id: "source".into(), start_byte: 10, end_byte: 2 });
        let diagnostics = module.verify();
        assert!(diagnostics.iter().any(|d| d.code == "IR_UNSUPPORTED_SCHEMA"));
        assert!(diagnostics.iter().any(|d| d.code == "IR_SOURCE_SPAN_INVALID"));
        assert!(matches!(
            ProgramModule::from_json(r#"{"schema_version":99,"id":"x","functions":[]}"#),
            Err(IrDecodeError::UnsupportedSchema { found: 99, .. })
        ));
    }
}
