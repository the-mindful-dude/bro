use bro::resource::{
    COMMAND_OUTPUT_SCHEMA_VERSION, CommandOutput, ResourceDescriptor, ResourceKind,
};

#[test]
fn external_consumers_can_construct_provider_neutral_resources() -> anyhow::Result<()> {
    let resource = ResourceDescriptor::new(
        "jobs/critical/42",
        "background_job",
        Some("queue://critical/jobs/42"),
    )?
    .with_provider("queue")
    .with_attribute("status", "running")
    .with_attribute("attempt", 3);

    let output = CommandOutput::new([resource.clone()]);
    output.validate()?;

    assert_eq!(output.schema_version, COMMAND_OUTPUT_SCHEMA_VERSION);
    assert_eq!(output.items, vec![resource]);
    assert_eq!(output.items[0].provider.as_deref(), Some("queue"));
    assert_eq!(output.items[0].location.as_deref(), Some("queue://critical/jobs/42"));
    assert_eq!(output.items[0].attributes["attempt"], 3);
    Ok(())
}

#[test]
fn resource_kinds_are_extensible_and_validated() -> anyhow::Result<()> {
    let kind = ResourceKind::new("cloud_instance")?;
    assert_eq!(kind.as_str(), "cloud_instance");
    assert!(ResourceKind::new("  ").is_err());
    Ok(())
}

#[test]
fn serialized_output_round_trips_through_the_public_contract() -> anyhow::Result<()> {
    let output = CommandOutput::new([
        ResourceDescriptor::new("object-1", "object", Some("store://bucket/object-1"))?
            .with_provider("object-store"),
    ]);
    let encoded = serde_json::to_string(&output)?;
    let decoded: CommandOutput = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, output);
    Ok(())
}

#[test]
fn public_diagnostics_can_be_used_without_cli_or_terminal_state() {
    let message = bro::diagnostics::format_message("destination already exists");
    assert!(message.contains("Choose another destination"));
}
