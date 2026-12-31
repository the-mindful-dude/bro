//! Explicit content-transfer composition across resource providers.
//!
//! A transfer copies opaque bytes between existing resources owned by
//! different providers. It never deletes or mutates the source. Cross-provider
//! atomicity is not implied: destination providers are responsible for making
//! each individual Write operation transactional.

use crate::ExecutionEngine;
use provider::{
    ExecutionPlan, OperationKind, OperationRequest, PlannedOperation, ResourcePayload,
};
use resource::ResourceDescriptor;
use anyhow::Context;

/// Source and destination resources for a provider-neutral content copy.
#[derive(Debug, Clone)]
pub struct ResourceContentTransfer {
    pub source: ResourceDescriptor,
    pub destination: ResourceDescriptor,
}

impl ResourceContentTransfer {
    pub fn new(source: ResourceDescriptor, destination: ResourceDescriptor) -> Self {
        Self { source, destination }
    }
}

/// Receipt for a completed content copy. The source remains unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceTransferReceipt {
    pub source: ResourceDescriptor,
    pub destination: ResourceDescriptor,
    pub bytes_copied: usize,
    pub media_type: Option<String>,
}

/// Copy the opaque content of one existing resource to another provider-owned resource.
///
/// Both provider operations are preflighted before the source is read. The
/// source read is side-effect free by contract; the destination Write is the
/// only mutating step. A failed destination write leaves the source intact,
/// though the destination provider's own transaction guarantees determine
/// whether a partial destination mutation is possible.
pub fn transfer_resource_content(
    engine: &dyn ExecutionEngine,
    transfer: ResourceContentTransfer,
) -> anyhow::Result<ResourceTransferReceipt> {
    transfer.source.validate().context("invalid transfer source resource")?;
    transfer.destination.validate().context("invalid transfer destination resource")?;
    let source_provider = transfer.source.provider.as_deref()
        .context("transfer source has no provider owner")?;
    let destination_provider = transfer.destination.provider.as_deref()
        .context("transfer destination has no provider owner")?;
    anyhow::ensure!(!source_provider.trim().is_empty(), "transfer source provider cannot be empty");
    anyhow::ensure!(!destination_provider.trim().is_empty(), "transfer destination provider cannot be empty");
    anyhow::ensure!(source_provider != destination_provider,
        "content transfer requires distinct source and destination providers");

    let source_request = OperationRequest::new(OperationKind::Read)
        .with_inputs([transfer.source.clone()]);
    // An empty payload is a valid zero-byte content write and lets the target
    // validate payload-write support before the source is read.
    let probe_payload = ResourcePayload::new(&transfer.destination.id, Vec::new())?;
    let destination_request = OperationRequest::new(OperationKind::Write)
        .with_inputs([transfer.destination.clone()])
        .with_payloads([probe_payload]);
    let mut preflight = ExecutionPlan::new();
    preflight.push(PlannedOperation { provider: source_provider.to_owned(), request: source_request.clone() });
    preflight.push(PlannedOperation { provider: destination_provider.to_owned(), request: destination_request });
    engine.preview(&preflight).context("cross-provider content transfer preflight failed")?;

    let mut read_plan = ExecutionPlan::new();
    read_plan.push(PlannedOperation { provider: source_provider.to_owned(), request: source_request });
    let mut read_results = engine.execute(&read_plan).context("transfer source read failed")?;
    anyhow::ensure!(read_results.len() == 1, "source provider returned an unexpected number of read results");
    let read = read_results.pop().expect("one read result was validated");
    anyhow::ensure!(read.provider == source_provider, "source provider returned a result owned by another provider");
    anyhow::ensure!(read.output.iter().any(|resource| resource.id == transfer.source.id
        && resource.provider.as_deref() == Some(source_provider)),
        "source provider did not return the requested source resource");
    let mut matching_payloads = read.payloads.into_iter()
        .filter(|payload| payload.resource_id == transfer.source.id);
    let source_payload = matching_payloads.next()
        .with_context(|| format!("source provider '{}' did not return content for resource '{}'", source_provider, transfer.source.id))?;
    anyhow::ensure!(matching_payloads.next().is_none(),
        "source provider returned duplicate content for resource '{}'", transfer.source.id);
    let bytes_copied = source_payload.bytes.len();
    let media_type = source_payload.media_type.clone();
    let destination_payload = ResourcePayload {
        resource_id: transfer.destination.id.clone(),
        media_type: source_payload.media_type,
        bytes: source_payload.bytes,
    };

    let destination_request = OperationRequest::new(OperationKind::Write)
        .with_inputs([transfer.destination.clone()])
        .with_payloads([destination_payload]);
    let mut destination_plan = ExecutionPlan::new();
    destination_plan.push(PlannedOperation { provider: destination_provider.to_owned(), request: destination_request });
    engine.preview(&destination_plan).context("destination provider rejected transferred content")?;
    let mut destination_results = engine.execute(&destination_plan)
        .context("destination content write failed; source resource was retained")?;
    anyhow::ensure!(destination_results.len() == 1, "destination provider returned an unexpected number of write results");
    let written = destination_results.pop().expect("one destination result was validated");
    anyhow::ensure!(written.provider == destination_provider, "destination provider returned a result owned by another provider");
    let destination = written.output.into_iter()
        .find(|resource| resource.id == transfer.destination.id
            && resource.provider.as_deref() == Some(destination_provider))
        .with_context(|| format!("destination provider '{}' did not confirm resource '{}' after content write", destination_provider, transfer.destination.id))?;

    Ok(ResourceTransferReceipt {
        source: transfer.source,
        destination,
        bytes_copied,
        media_type,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use provider::{
        ExecutionPlanPreview, ExecutionStepResult,
        ProviderCapabilities, ProviderExecutionOutput, ResourceProvider,
    };
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    struct BlobProvider {
        id: &'static str,
        resources: Mutex<BTreeMap<String, ResourceDescriptor>>,
        content: Mutex<BTreeMap<String, ResourcePayload>>,
        operations: Vec<OperationKind>,
        payload_write: bool,
        read_calls: std::sync::atomic::AtomicUsize,
    }

    impl BlobProvider {
        fn new(id: &'static str, operations: Vec<OperationKind>, payload_write: bool) -> Self {
            Self { id, resources: Mutex::new(BTreeMap::new()), content: Mutex::new(BTreeMap::new()), operations, payload_write, read_calls: std::sync::atomic::AtomicUsize::new(0) }
        }
        fn seed(&self, resource: ResourceDescriptor, bytes: Vec<u8>, media_type: &str) -> anyhow::Result<()> {
            self.resources.lock().unwrap().insert(resource.id.clone(), resource.clone());
            self.content.lock().unwrap().insert(resource.id.clone(), ResourcePayload::new(&resource.id, bytes)?.with_media_type(media_type)?);
            Ok(())
        }
        fn content(&self, id: &str) -> Option<Vec<u8>> {
            self.content.lock().unwrap().get(id).map(|payload| payload.bytes.clone())
        }
    }

    impl ResourceProvider for BlobProvider {
        fn id(&self) -> &str { self.id }
        fn capabilities(&self) -> ProviderCapabilities {
            let capabilities = ProviderCapabilities::new(self.operations.iter().copied());
            if self.payload_write { capabilities.with_payload_write() } else { capabilities }
        }
        fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            match operation.request.kind {
                OperationKind::Read => {
                    self.read_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    operation.request.inputs.iter().map(|resource| {
                    self.resources.lock().unwrap().get(&resource.id).cloned()
                        .with_context(|| format!("missing source resource '{}'", resource.id))
                    }).collect()
                },
                OperationKind::Write => {
                    anyhow::ensure!(self.payload_write, "provider does not accept content writes");
                    let resources = self.resources.lock().unwrap();
                    let mut content = self.content.lock().unwrap();
                    for payload in &operation.request.payloads {
                        anyhow::ensure!(resources.contains_key(&payload.resource_id), "destination resource does not exist");
                        content.insert(payload.resource_id.clone(), payload.clone());
                    }
                    operation.request.inputs.iter().map(|resource| resources.get(&resource.id).cloned()
                        .with_context(|| format!("missing destination resource '{}'", resource.id))).collect()
                }
                _ => bail!("unsupported test operation"),
            }
        }
        fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
            let resources = self.execute(operation)?;
            let payloads = if operation.request.kind == OperationKind::Read {
                let content = self.content.lock().unwrap();
                resources.iter().filter_map(|resource| content.get(&resource.id).cloned()).collect()
            } else { Vec::new() };
            Ok(ProviderExecutionOutput { resources, payloads, metadata: None })
        }
    }

    struct Engine { registry: provider::ProviderRegistry }
    impl ExecutionEngine for Engine {
        fn id(&self) -> &str { "test.transfer-engine" }
        fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> { self.registry.preview(plan) }
        fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> { self.registry.execute(plan) }
    }

    #[test]
    fn content_transfer_preflights_both_providers_and_copies_opaque_bytes() -> anyhow::Result<()> {
        let source = Arc::new(BlobProvider::new("source-store", vec![OperationKind::Read], false));
        let destination = Arc::new(BlobProvider::new("archive-store", vec![OperationKind::Write], true));
        let source_resource = ResourceDescriptor::new("docs/report.bin", "file", Some("source://docs/report.bin"))?
            .with_provider("source-store");
        let destination_resource = ResourceDescriptor::new("archive/report.bin", "file", Some("archive://report.bin"))?
            .with_provider("archive-store");
        source.seed(source_resource.clone(), vec![0, 255, 17, 0], "application/octet-stream")?;
        destination.resources.lock().unwrap().insert(destination_resource.id.clone(), destination_resource.clone());
        let mut registry = provider::ProviderRegistry::new();
        registry.register(source.clone())?;
        registry.register(destination.clone())?;
        let engine = Engine { registry };

        let receipt = transfer_resource_content(&engine, ResourceContentTransfer::new(
            source_resource.clone(), destination_resource.clone(),
        ))?;
        assert_eq!(receipt.source, source_resource);
        assert_eq!(receipt.destination, destination_resource);
        assert_eq!(receipt.bytes_copied, 4);
        assert_eq!(receipt.media_type.as_deref(), Some("application/octet-stream"));
        assert_eq!(destination.content("archive/report.bin"), Some(vec![0, 255, 17, 0]));
        assert_eq!(source.content("docs/report.bin"), Some(vec![0, 255, 17, 0]));
        Ok(())
    }

    #[test]
    fn destination_write_failure_retains_source_content() -> anyhow::Result<()> {
        let source = Arc::new(BlobProvider::new("source-store", vec![OperationKind::Read], false));
        let destination = Arc::new(BlobProvider::new("archive-store", vec![OperationKind::Write], true));
        let source_resource = ResourceDescriptor::new("source", "file", Some("source://source"))?
            .with_provider("source-store");
        let destination_resource = ResourceDescriptor::new("destination", "file", Some("archive://destination"))?
            .with_provider("archive-store");
        source.seed(source_resource.clone(), vec![9, 0, 8], "application/octet-stream")?;
        // Destination metadata is deliberately absent. Preflight can validate
        // capability, but the provider rejects the actual write at execution.
        let mut registry = provider::ProviderRegistry::new();
        registry.register(source.clone())?;
        registry.register(destination.clone())?;
        let engine = Engine { registry };

        let error = transfer_resource_content(
            &engine,
            ResourceContentTransfer::new(source_resource, destination_resource),
        ).unwrap_err();
        assert!(format!("{error:#}").contains("destination content write failed; source resource was retained"));
        assert_eq!(source.content("source"), Some(vec![9, 0, 8]));
        assert_eq!(destination.content("destination"), None);
        Ok(())
    }

    #[test]
    fn transfer_rejects_destination_without_payload_write_support_before_reading_source() -> anyhow::Result<()> {
        let source = Arc::new(BlobProvider::new("source-store", vec![OperationKind::Read], false));
        let destination = Arc::new(BlobProvider::new("archive-store", vec![OperationKind::Write], false));
        let source_resource = ResourceDescriptor::new("source", "file", Some("source://source"))?.with_provider("source-store");
        let destination_resource = ResourceDescriptor::new("destination", "file", Some("archive://destination"))?.with_provider("archive-store");
        source.seed(source_resource.clone(), vec![1, 2, 3], "application/octet-stream")?;
        destination.resources.lock().unwrap().insert(destination_resource.id.clone(), destination_resource.clone());
        let mut registry = provider::ProviderRegistry::new();
        registry.register(source.clone())?;
        registry.register(destination)?;
        let engine = Engine { registry };
        let error = transfer_resource_content(&engine, ResourceContentTransfer::new(source_resource, destination_resource)).unwrap_err();
        assert!(format!("{error:#}").contains("does not support opaque content writes"));
        assert_eq!(source.read_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(source.content("source"), Some(vec![1, 2, 3]));
        Ok(())
    }
}
