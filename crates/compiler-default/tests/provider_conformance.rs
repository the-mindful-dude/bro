use compiler_default::{registry_with_default, DefaultCompiler, DEFAULT_PROVIDER_ID};
use compiler_engine::{CompilerEngine, ProtocolVersion};

#[test]
fn shipped_provider_exposes_valid_bcep_descriptor() {
    let descriptor = DefaultCompiler::new().descriptor();
    descriptor.validate().unwrap();
    assert_eq!(descriptor.provider_id, DEFAULT_PROVIDER_ID);
    assert_eq!(descriptor.protocol, ProtocolVersion::default());
    assert!(descriptor.supported_ir_schemas.contains(&1));
    assert!(!descriptor.targets.is_empty());
}

#[test]
fn shipped_provider_is_available_from_default_registry_factory() {
    let registry = registry_with_default().unwrap();
    assert!(registry.descriptors().iter().any(|descriptor| descriptor.provider_id == DEFAULT_PROVIDER_ID));
}
