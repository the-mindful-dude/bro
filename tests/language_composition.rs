use bro::language::ir::{
    compile, validate, Binding, BoundaryContract, CompilationArtifact, CompilationOutput,
    CompilationUnit, CompileOptions, CompilerBackend, Component, ComponentInterface,
    Port, PortReference, SourceOrigin, SourceUnit, ValueType,
};
use bro::language::TextRange;
use std::collections::BTreeMap;

fn component(id: &str, language: &str, input: Option<ValueType>, output: Option<ValueType>) -> Component {
    Component {
        id: id.into(),
        language: language.into(),
        source: SourceUnit { id: format!("virtual://{id}"), text: format!("// {language} source") },
        interface: ComponentInterface {
            inputs: input.map(|ty| vec![Port { name: "input".into(), ty, required: true, origin: None }]).unwrap_or_default(),
            outputs: output.map(|ty| vec![Port { name: "output".into(), ty, required: true, origin: None }]).unwrap_or_default(),
        },
        depends_on: Vec::new(),
        options: BTreeMap::new(),
    }
}

fn program() -> CompilationUnit {
    CompilationUnit {
        id: "composed-app".into(),
        components: vec![
            component("rust-worker", "rust", None, Some(ValueType::Integer)),
            component("go-api", "go", Some(ValueType::Number), None),
            component("c-accelerator", "c", None, Some(ValueType::Bytes)),
        ],
        bindings: vec![Binding {
            from: PortReference { component: "rust-worker".into(), port: "output".into() },
            to: PortReference { component: "go-api".into(), port: "input".into() },
            boundary: BoundaryContract::Serialized { format: "json".into() },
            origin: Some(SourceOrigin { source_id: "main.bro".into(), range: TextRange::new(4, 22) }),
        }],
    }
}

struct TestBackend;
impl CompilerBackend for TestBackend {
    fn id(&self) -> &str { "integration-test" }
    fn supports(&self, language: &str, _: Option<&str>) -> bool {
        matches!(language, "rust" | "go" | "c")
    }
    fn supports_boundary(&self, from: &str, to: &str, boundary: &BoundaryContract) -> bool {
        from == "rust" && to == "go"
            && matches!(boundary, BoundaryContract::Serialized { format } if format == "json")
    }
    fn compile(&self, unit: &CompilationUnit, _: &CompileOptions) -> Result<CompilationOutput, Vec<bro::language::ir::IrDiagnostic>> {
        Ok(CompilationOutput {
            artifacts: unit.components.iter().map(|component| CompilationArtifact {
                id: format!("artifact:{}", component.id),
                media_type: "application/octet-stream".into(),
                bytes: component.source.text.as_bytes().to_vec(),
                metadata: BTreeMap::new(),
            }).collect(),
            diagnostics: Vec::new(),
        })
    }
}

#[test]
fn public_api_validates_and_compiles_a_three_language_program() {
    let unit = program();
    validate(&unit).unwrap();
    let result = compile(&TestBackend, &unit, &CompileOptions::default()).unwrap();
    assert_eq!(result.artifacts.len(), 3);
    assert_eq!(result.artifacts[0].id, "artifact:rust-worker");
    assert_eq!(result.artifacts[1].id, "artifact:go-api");
    assert_eq!(result.artifacts[2].id, "artifact:c-accelerator");
}

#[test]
fn public_api_rejects_incompatible_language_boundaries_with_source_location() {
    let mut unit = program();
    unit.components[1].interface.inputs[0].ty = ValueType::Boolean;
    let errors = validate(&unit).unwrap_err();
    let mismatch = errors.iter().find(|item| item.code == "IR_BINDING_TYPE_MISMATCH").unwrap();
    assert_eq!(mismatch.origin.as_ref().unwrap().source_id, "main.bro");
    assert_eq!(mismatch.origin.as_ref().unwrap().range, TextRange::new(4, 22));
}

#[test]
fn public_api_detects_dependency_cycles_before_compilation() {
    let mut unit = program();
    unit.components[0].depends_on.push("go-api".into());
    unit.components[1].depends_on.push("rust-worker".into());
    let errors = validate(&unit).unwrap_err();
    assert!(errors.iter().any(|item| item.code == "IR_DEPENDENCY_CYCLE"));
}
