//! A transactional, process-local provider used by tests, examples, and
//! embedders that need a concrete provider without an external service.
//!
//! The provider is intentionally ephemeral. It demonstrates the provider
//! contract; it is not a persistent storage backend.

use super::{
    OperationKind, OperationRequest, PlannedOperation, ProviderCapabilities,
    ProviderExecutionOutput, ProviderOperationStatus, ResourceProvider,
};
use crate::resource::ResourceDescriptor;
use anyhow::{Context, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Debug, Clone)]
struct CompletedIdempotentOperation {
    request: OperationRequest,
    output: ProviderExecutionOutput,
}

/// Provider identifier used by the built-in in-memory backend.
pub const MEMORY_PROVIDER_ID: &str = "memory";

/// Thread-safe in-memory resource provider.
///
/// Each operation is applied under one lock. Batch writes, moves, copies, and
/// deletes validate every input before committing any change, so a failed
/// operation does not leave a partially-mutated store.
#[derive(Debug, Default)]
pub struct MemoryProvider {
    resources: Mutex<BTreeMap<String, ResourceDescriptor>>,
    // The resource mutation and result cache are serialized together. This
    // provider is ephemeral, so its idempotency guarantee is process-local.
    idempotency_gate: Mutex<()>,
    idempotency_results: Mutex<BTreeMap<String, CompletedIdempotentOperation>>,
    // Highest accepted fencing token per scope. The operation gate serializes
    // token advancement with every fencing-aware mutation in this provider.
    fencing_tokens: Mutex<BTreeMap<String, u64>>,
}

impl MemoryProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> anyhow::Result<usize> {
        Ok(self.lock()?.len())
    }

    pub fn is_empty(&self) -> anyhow::Result<bool> {
        Ok(self.lock()?.is_empty())
    }

    pub fn snapshot(&self) -> anyhow::Result<Vec<ResourceDescriptor>> {
        Ok(self.lock()?.values().cloned().collect())
    }

    fn lock(&self) -> anyhow::Result<std::sync::MutexGuard<'_, BTreeMap<String, ResourceDescriptor>>> {
        self.resources.lock().map_err(|_| anyhow::anyhow!("memory provider state lock was poisoned"))
    }

    fn parameter<'a>(operation: &'a PlannedOperation, name: &str) -> anyhow::Result<&'a Value> {
        operation.request.parameters.get(name)
            .with_context(|| format!("memory provider requires parameter '{name}'"))
    }

    fn string_parameter(operation: &PlannedOperation, name: &str) -> anyhow::Result<String> {
        Self::parameter(operation, name)?
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("memory provider parameter '{name}' must be a string"))
    }

    fn validate_inputs(operation: &PlannedOperation) -> anyhow::Result<()> {
        let mut identities = std::collections::BTreeSet::new();
        for resource in &operation.request.inputs {
            resource.validate()?;
            anyhow::ensure!(
                resource.provider.as_deref() == Some(MEMORY_PROVIDER_ID),
                "memory provider cannot operate on resource '{}' owned by provider {:?}",
                resource.id,
                resource.provider
            );
            anyhow::ensure!(
                identities.insert(resource.id.as_str()),
                "memory provider received duplicate input resource '{}'",
                resource.id
            );
        }
        Ok(())
    }

    fn require_inputs(operation: &PlannedOperation) -> anyhow::Result<()> {
        anyhow::ensure!(
            !operation.request.inputs.is_empty(),
            "memory provider '{}' operation requires at least one input resource",
            operation.request.kind.as_str()
        );
        Self::validate_inputs(operation)
    }

    fn create(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(operation.request.inputs.is_empty(), "memory create does not accept input resources");
        let value = Self::parameter(operation, "resource")?;
        let mut resource: ResourceDescriptor = serde_json::from_value(value.clone())
            .context("memory create parameter 'resource' must be a resource descriptor")?;
        anyhow::ensure!(
            resource.provider.as_deref().is_none_or(|provider| provider == MEMORY_PROVIDER_ID),
            "memory provider cannot create a resource owned by another provider"
        );
        resource.provider = Some(MEMORY_PROVIDER_ID.to_owned());
        resource.validate()?;

        let mut store = self.lock()?;
        anyhow::ensure!(
            !store.contains_key(&resource.id),
            "memory resource '{}' already exists",
            resource.id
        );
        store.insert(resource.id.clone(), resource.clone());
        Ok(vec![resource])
    }

    fn read(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        Self::require_inputs(operation)?;
        let store = self.lock()?;
        operation.request.inputs.iter().map(|input| {
            store.get(&input.id).cloned()
                .with_context(|| format!("memory resource '{}' does not exist", input.id))
        }).collect()
    }

    fn write(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        Self::require_inputs(operation)?;
        let attributes = match operation.request.parameters.get("attributes") {
            Some(value) => Some(value.as_object()
                .context("memory write parameter 'attributes' must be an object")?),
            None => None,
        };
        let location = operation.request.parameters.get("location")
            .map(|value| value.as_str().map(str::to_owned)
                .context("memory write parameter 'location' must be a string"))
            .transpose()?;

        let mut store = self.lock()?;
        let mut updated = Vec::with_capacity(operation.request.inputs.len());
        for input in &operation.request.inputs {
            let mut resource = store.get(&input.id).cloned()
                .with_context(|| format!("memory resource '{}' does not exist", input.id))?;
            if let Some(attributes) = attributes {
                for (key, value) in attributes {
                    resource.attributes.insert(key.clone(), value.clone());
                }
            }
            if let Some(location) = &location {
                resource.location = Some(location.clone());
            }
            resource.validate()?;
            updated.push(resource);
        }
        for resource in &updated {
            store.insert(resource.id.clone(), resource.clone());
        }
        Ok(updated)
    }

    fn copy(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(operation.request.inputs.len() == 1, "memory copy requires exactly one input resource");
        let input = &operation.request.inputs[0];
        let new_id = Self::string_parameter(operation, "new_id")?;
        let new_location = operation.request.parameters.get("new_location")
            .map(|value| value.as_str().map(str::to_owned)
                .context("memory copy parameter 'new_location' must be a string"))
            .transpose()?;

        let mut store = self.lock()?;
        let mut resource = store.get(&input.id).cloned()
            .with_context(|| format!("memory resource '{}' does not exist", input.id))?;
        anyhow::ensure!(!store.contains_key(&new_id), "memory resource '{new_id}' already exists");
        resource.id = new_id.clone();
        if let Some(location) = new_location {
            resource.location = Some(location);
        }
        resource.validate()?;
        store.insert(new_id, resource.clone());
        Ok(vec![resource])
    }

    fn move_resource(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(operation.request.inputs.len() == 1, "memory move requires exactly one input resource");
        let input = &operation.request.inputs[0];
        let new_id = Self::string_parameter(operation, "new_id")?;
        let new_location = operation.request.parameters.get("new_location")
            .map(|value| value.as_str().map(str::to_owned)
                .context("memory move parameter 'new_location' must be a string"))
            .transpose()?;

        let mut store = self.lock()?;
        let mut resource = store.get(&input.id).cloned()
            .with_context(|| format!("memory resource '{}' does not exist", input.id))?;
        anyhow::ensure!(input.id == new_id || !store.contains_key(&new_id), "memory resource '{new_id}' already exists");
        resource.id = new_id.clone();
        if let Some(location) = new_location {
            resource.location = Some(location);
        }
        resource.validate()?;

        store.remove(&input.id);
        store.insert(new_id, resource.clone());
        Ok(vec![resource])
    }

    fn execute_uncached(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(operation.provider == MEMORY_PROVIDER_ID,
            "memory provider received operation assigned to '{}'", operation.provider);
        Self::validate_inputs(operation)?;
        match operation.request.kind {
            OperationKind::Discover => {
                anyhow::ensure!(operation.request.inputs.is_empty(), "memory discover does not accept input resources");
                Ok(self.snapshot()?)
            }
            OperationKind::Read => self.read(operation),
            OperationKind::Search => bail!("memory provider does not support search operations"),
            OperationKind::Create => self.create(operation),
            OperationKind::Copy => self.copy(operation),
            OperationKind::Move => self.move_resource(operation),
            OperationKind::Delete => self.delete(operation),
            OperationKind::Write => self.write(operation),
        }
    }

    fn execute_idempotent(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        let key = operation.request.idempotency_key.as_deref();
        if key.is_none() && operation.request.fencing.is_none() {
            return self.execute_uncached(operation).map(ProviderExecutionOutput::resources);
        }
        if let Some(key) = key { anyhow::ensure!(!key.trim().is_empty(), "memory provider received an empty idempotency key"); }
        let _gate = self.idempotency_gate.lock()
            .map_err(|_| anyhow::anyhow!("memory provider operation gate was poisoned"))?;
        if let Some(fencing) = &operation.request.fencing {
            let mut tokens = self.fencing_tokens.lock()
                .map_err(|_| anyhow::anyhow!("memory provider fencing state was poisoned"))?;
            let highest = tokens.get(&fencing.scope).copied().unwrap_or(0);
            anyhow::ensure!(fencing.token >= highest,
                "stale fencing token {} for scope '{}' (highest accepted token is {})",
                fencing.token, fencing.scope, highest);
            if fencing.token > highest { tokens.insert(fencing.scope.clone(), fencing.token); }
        }
        let mut logical_request = operation.request.clone();
        logical_request.idempotency_key = None;
        // Fencing generation changes ownership, not the logical mutation.
        logical_request.fencing = None;
        {
            let cache = self.idempotency_results.lock()
                .map_err(|_| anyhow::anyhow!("memory provider idempotency cache was poisoned"))?;
            if let Some(key) = key && let Some(completed) = cache.get(key) {
                anyhow::ensure!(completed.request == logical_request,
                    "idempotency key '{}' was already used for a different logical request", key);
                return Ok(completed.output.clone());
            }
        }
        // A failed mutation is not cached and can be retried with the same key.
        let output = ProviderExecutionOutput::resources(self.execute_uncached(operation)?);
        if let Some(key) = key {
            self.idempotency_results.lock()
                .map_err(|_| anyhow::anyhow!("memory provider idempotency cache was poisoned"))?
                .insert(key.to_owned(), CompletedIdempotentOperation {
                    request: logical_request,
                    output: output.clone(),
                });
        }
        Ok(output)
    }

    fn delete(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        Self::require_inputs(operation)?;
        let mut store = self.lock()?;
        let mut removed = Vec::with_capacity(operation.request.inputs.len());
        for input in &operation.request.inputs {
            let resource = store.get(&input.id).cloned()
                .with_context(|| format!("memory resource '{}' does not exist", input.id))?;
            removed.push(resource);
        }
        for resource in &removed {
            store.remove(&resource.id);
        }
        Ok(removed)
    }
}

impl ResourceProvider for MemoryProvider {
    fn id(&self) -> &str {
        MEMORY_PROVIDER_ID
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::new([
            OperationKind::Discover, OperationKind::Read, OperationKind::Create,
            OperationKind::Copy, OperationKind::Move, OperationKind::Delete, OperationKind::Write,
        ])
        .with_idempotency(OperationKind::Create)
        .with_idempotency(OperationKind::Copy)
        .with_idempotency(OperationKind::Move)
        .with_idempotency(OperationKind::Delete)
        .with_idempotency(OperationKind::Write)
        .with_fencing(OperationKind::Delete)
        .with_fencing(OperationKind::Write)
        .with_fencing(OperationKind::Move)
    }

    fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        self.execute_with_data(operation).map(|output| output.resources)
    }

    fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        self.execute_idempotent(operation)
    }

    fn operation_status(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderOperationStatus> {
        let Some(key) = operation.request.idempotency_key.as_deref() else {
            anyhow::bail!("memory operation status requires an idempotency key");
        };
        let mut logical_request = operation.request.clone();
        logical_request.idempotency_key = None;
        logical_request.fencing = None;
        let cache = self.idempotency_results.lock()
            .map_err(|_| anyhow::anyhow!("memory provider idempotency cache was poisoned"))?;
        match cache.get(key) {
            Some(completed) => {
                anyhow::ensure!(completed.request == logical_request,
                    "idempotency key '{}' was already used for a different logical request", key);
                Ok(ProviderOperationStatus::Committed(completed.output.clone()))
            }
            None => Ok(ProviderOperationStatus::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{plan_operation, ProviderRegistry};
    use std::sync::Arc;

    fn execute(
        registry: &ProviderRegistry,
        provider: &MemoryProvider,
        request: super::super::OperationRequest,
    ) -> anyhow::Result<Vec<ResourceDescriptor>> {
        let step = plan_operation(provider, request)?;
        let mut plan = super::super::ExecutionPlan::new();
        plan.push(step);
        registry.execute(&plan).map(|results| results.into_iter().next().unwrap().output)
    }

    fn resource(id: &str) -> anyhow::Result<ResourceDescriptor> {
        ResourceDescriptor::new(id, "record", Some(format!("memory://{id}")))
            .map(|resource| resource.with_attribute("status", "new"))
    }

    #[test]
    fn provider_supports_complete_resource_lifecycle() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;

        let initial = resource("records/1")?;
        let created = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(&initial)?))?;
        assert_eq!(created[0].provider.as_deref(), Some(MEMORY_PROVIDER_ID));

        let read = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Read)
            .with_inputs([created[0].clone()]))?;
        assert_eq!(read, created);

        let copied = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Copy)
            .with_inputs([created[0].clone()])
            .with_parameter("new_id", "records/2"))?;
        assert_eq!(copied[0].id, "records/2");
        assert_eq!(provider.len()?, 2);

        let moved = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Move)
            .with_inputs([copied[0].clone()])
            .with_parameter("new_id", "records/3"))?;
        assert_eq!(moved[0].id, "records/3");
        assert_eq!(provider.len()?, 2);

        let written = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Write)
            .with_inputs([moved[0].clone()])
            .with_parameter("attributes", serde_json::json!({"status":"updated","revision":2})))?;
        assert_eq!(written[0].attributes["status"], "updated");
        assert_eq!(written[0].attributes["revision"], 2);

        let deleted = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Delete)
            .with_inputs([written[0].clone()]))?;
        assert_eq!(deleted[0].id, "records/3");
        assert_eq!(provider.len()?, 1);

        let discovered = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Discover))?;
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].id, "records/1");
        Ok(())
    }

    #[test]
    fn batch_delete_is_atomic_when_one_resource_is_missing() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let created = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        let missing = resource("records/missing")?;
        let request = super::super::OperationRequest::new(OperationKind::Delete)
            .with_inputs([created[0].clone(), missing]);
        assert!(execute(&registry, provider.as_ref(), request).is_err());
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn failed_move_does_not_remove_the_source() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let created = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/2")?)?))?;
        let request = super::super::OperationRequest::new(OperationKind::Move)
            .with_inputs([created[0].clone()])
            .with_parameter("new_id", "records/2");
        assert!(execute(&registry, provider.as_ref(), request).is_err());
        assert_eq!(provider.len()?, 2);
        Ok(())
    }

    #[test]
    fn duplicate_input_identities_are_rejected_before_mutation() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let created = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        let request = super::super::OperationRequest::new(OperationKind::Delete)
            .with_inputs([created[0].clone(), created[0].clone()]);
        assert!(execute(&registry, provider.as_ref(), request).is_err());
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn batch_write_validates_all_inputs_before_committing() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let first = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        let second = resource("records/missing")?;
        let request = super::super::OperationRequest::new(OperationKind::Write)
            .with_inputs([first[0].clone(), second])
            .with_parameter("attributes", serde_json::json!({"status":"changed"}));
        assert!(execute(&registry, provider.as_ref(), request).is_err());
        let actual = execute(&registry, provider.as_ref(), super::super::OperationRequest::new(OperationKind::Read)
            .with_inputs([first[0].clone()]))?;
        assert_eq!(actual[0].attributes["status"], "new");
        Ok(())
    }
    #[test]
    fn built_in_memory_provider_passes_the_reusable_provider_conformance_suite() -> anyhow::Result<()> {
        use crate::provider::testing::{run_provider_conformance, ExpectedResource, ProviderConformanceCase};

        let provider = Arc::new(MemoryProvider::new());
        let first = ResourceDescriptor::new("records/1", "record", Some("memory://records/1"))?;
        let owned_first = first.clone().with_provider(MEMORY_PROVIDER_ID);
        let copied = ResourceDescriptor::new("records/2", "record", Some("memory://records/2"))?
            .with_provider(MEMORY_PROVIDER_ID);
        let moved = ResourceDescriptor::new("records/3", "record", Some("memory://records/3"))?
            .with_provider(MEMORY_PROVIDER_ID);
        let updated = moved.clone();
        let expected = |id: &str| Some(vec![ExpectedResource::new(id, "record")]);
        let cases = vec![
            ProviderConformanceCase::new("discover-empty", super::super::OperationRequest::new(OperationKind::Discover))
                .expect_resources(vec![]),
            ProviderConformanceCase::new("create", super::super::OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&first)?))
                .expect_resources(expected("records/1").unwrap()),
            ProviderConformanceCase::new("read", super::super::OperationRequest::new(OperationKind::Read)
                .with_inputs([owned_first.clone()]))
                .expect_resources(expected("records/1").unwrap()),
            ProviderConformanceCase::new("copy", super::super::OperationRequest::new(OperationKind::Copy)
                .with_inputs([owned_first.clone()]).with_parameter("new_id", "records/2"))
                .expect_resources(expected("records/2").unwrap()),
            ProviderConformanceCase::new("move", super::super::OperationRequest::new(OperationKind::Move)
                .with_inputs([copied]).with_parameter("new_id", "records/3"))
                .expect_resources(expected("records/3").unwrap()),
            ProviderConformanceCase::new("write", super::super::OperationRequest::new(OperationKind::Write)
                .with_inputs([updated.clone()]).with_parameter("attributes", serde_json::json!({"status":"conformant"})))
                .expect_resources(expected("records/3").unwrap()),
            ProviderConformanceCase::new("delete", super::super::OperationRequest::new(OperationKind::Delete)
                .with_inputs([updated]))
                .expect_resources(expected("records/3").unwrap()),
        ];
        let report = run_provider_conformance(provider, &cases)?;
        assert_eq!(report.covered_operations.len(), 7);
        assert_eq!(report.results.len(), 7);

        let idempotent_provider: Arc<dyn ResourceProvider> = Arc::new(MemoryProvider::new());
        let primary = OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/idempotent")?)?)
            .with_idempotency_key("conformance-create-001");
        let conflict = OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/conflict")?)?)
            .with_idempotency_key("conformance-create-001");
        let idempotency = crate::provider::testing::run_provider_idempotency_conformance(
            idempotent_provider, primary, Some(conflict), 6,
        )?;
        assert_eq!(idempotency.sequential_replays, 1);
        assert_eq!(idempotency.concurrent_replays, 6);
        assert!(idempotency.conflicting_key_rejected);
        Ok(())
    }


    #[test]
    fn keyed_create_replays_the_original_result_without_repeating_mutation() -> anyhow::Result<()> {
        let provider = MemoryProvider::new();
        let resource = resource("records/idempotent")?;
        let planned = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&resource)?)
                .with_idempotency_key("create-001"),
        };
        let first = provider.execute_with_data(&planned)?;
        let replay = provider.execute_with_data(&planned)?;
        assert_eq!(first, replay);
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn keyed_create_rejects_reuse_with_different_request_without_mutation() -> anyhow::Result<()> {
        let provider = MemoryProvider::new();
        let create = |id: &str| -> anyhow::Result<PlannedOperation> {
            Ok(PlannedOperation {
                provider: MEMORY_PROVIDER_ID.into(),
                request: OperationRequest::new(OperationKind::Create)
                    .with_parameter("resource", serde_json::to_value(resource(id)?)?)
                    .with_idempotency_key("collision-001"),
            })
        };
        provider.execute_with_data(&create("records/first")?)?;
        let error = provider.execute_with_data(&create("records/second")?).unwrap_err();
        assert!(error.to_string().contains("different logical request"));
        assert_eq!(provider.len()?, 1);
        assert!(provider.snapshot()?.iter().any(|item| item.id == "records/first"));
        Ok(())
    }

    #[test]
    fn concurrent_duplicate_keys_commit_one_mutation_and_replay_one_result() -> anyhow::Result<()> {
        use std::sync::{Arc, Barrier};
        let provider = Arc::new(MemoryProvider::new());
        let resource = resource("records/concurrent")?;
        let planned = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&resource)?)
                .with_idempotency_key("concurrent-create-001"),
        };
        let barrier = Arc::new(Barrier::new(8));
        let workers = (0..8).map(|_| {
            let provider = provider.clone();
            let planned = planned.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                provider.execute_with_data(&planned)
            })
        }).collect::<Vec<_>>();
        let mut results = Vec::new();
        for worker in workers {
            results.push(worker.join().expect("worker thread must not panic")?);
        }
        assert!(results.iter().all(|result| result == &results[0]));
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn failed_keyed_operation_is_not_cached_and_can_be_retried() -> anyhow::Result<()> {
        let provider = MemoryProvider::new();
        let invalid = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::json!({"id":"broken"}))
                .with_idempotency_key("retry-after-failure"),
        };
        assert!(provider.execute_with_data(&invalid).is_err());
        let valid = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(resource("records/recovered")?)?)
                .with_idempotency_key("retry-after-failure"),
        };
        assert_eq!(provider.execute_with_data(&valid)?.resources[0].id, "records/recovered");
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn operation_status_returns_original_committed_result_without_reexecution() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let initial = resource("records/status")?;
        let request = OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(&initial)?)
            .with_idempotency_key("status-create-1");
        let planned = plan_operation(provider.as_ref(), request.clone())?;
        let mut plan = super::super::ExecutionPlan::new();
        plan.push(planned.clone());
        let first = registry.execute(&plan)?.remove(0);
        let status = registry.operation_status(&planned)?;
        assert_eq!(status, ProviderOperationStatus::Committed(
            ProviderExecutionOutput::resources(first.output.clone())
        ));
        assert_eq!(provider.len()?, 1);
        let replay = registry.execute(&plan)?.remove(0);
        assert_eq!(replay.output, first.output);
        assert_eq!(provider.len()?, 1);
        Ok(())
    }

    #[test]
    fn operation_status_unknown_is_not_reported_as_failed() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let initial = resource("records/not-yet-run")?;
        let planned = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(&initial)?)
            .with_idempotency_key("status-unknown"))?;
        assert_eq!(registry.operation_status(&planned)?, ProviderOperationStatus::Unknown);
        assert_eq!(provider.len()?, 0);
        Ok(())
    }

    #[test]
    fn operation_status_rejects_reuse_of_key_for_different_request() -> anyhow::Result<()> {
        let provider = Arc::new(MemoryProvider::new());
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone())?;
        let first = resource("records/first")?;
        let first_step = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(&first)?)
            .with_idempotency_key("status-collision"))?;
        let mut plan = super::super::ExecutionPlan::new();
        plan.push(first_step);
        registry.execute(&plan)?;
        let second = resource("records/second")?;
        let second_step = plan_operation(provider.as_ref(), OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(&second)?)
            .with_idempotency_key("status-collision"))?;
        assert!(registry.operation_status(&second_step).is_err());
        assert_eq!(provider.len()?, 1);
        Ok(())
    }


    #[test]
    fn fencing_rejects_stale_workers_and_allows_newer_generation_replay() -> anyhow::Result<()> {
        let provider = MemoryProvider::new();
        let initial = resource("records/fenced")?;
        let create = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&initial)?)
                .with_idempotency_key("fenced-create"),
        };
        let created = provider.execute_with_data(&create)?.resources.remove(0);
        let delete = |token| PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Delete)
                .with_inputs([created.clone()])
                .with_idempotency_key("move-42:source-delete")
                .with_fencing("move-42", token),
        };
        let first = provider.execute_with_data(&delete(1))?;
        assert_eq!(first.resources[0].id, "records/fenced");
        // A later lease generation can safely reconcile the same logical delete.
        assert_eq!(provider.execute_with_data(&delete(2))?, first);
        // A paused worker from the old lease is rejected even though its key committed.
        let stale = provider.execute_with_data(&delete(1)).unwrap_err();
        assert!(stale.to_string().contains("stale fencing token"));
        assert_eq!(provider.len()?, 0);
        Ok(())
    }


    #[test]
    fn memory_provider_passes_reusable_fencing_conformance_suite() -> anyhow::Result<()> {
        use crate::provider::testing::run_provider_fencing_conformance;
        let provider: Arc<dyn ResourceProvider> = Arc::new(MemoryProvider::new());
        let initial = resource("records/fencing-conformance")?;
        let create = PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&initial)?)
                .with_idempotency_key("fencing-conformance-create"),
        };
        let created = provider.execute_with_data(&create)?.resources.remove(0);
        let request = OperationRequest::new(OperationKind::Delete)
            .with_inputs([created])
            .with_idempotency_key("fencing-conformance-delete");
        let report = run_provider_fencing_conformance(
            provider,
            request,
            "move-fencing-conformance",
            10,
        )?;
        assert_eq!(report.initial_token, 10);
        assert_eq!(report.successor_token, 11);
        assert!(report.stale_token_rejected);
        Ok(())
    }


    #[test]
    fn fencing_token_advances_even_when_operation_fails() -> anyhow::Result<()> {
        let provider = MemoryProvider::new();
        let missing = resource("records/missing")?;
        let request = |token| PlannedOperation {
            provider: MEMORY_PROVIDER_ID.into(),
            request: OperationRequest::new(OperationKind::Delete)
                .with_inputs([missing.clone()])
                .with_idempotency_key("failed-delete")
                .with_fencing("move-43", token),
        };
        assert!(provider.execute_with_data(&request(5)).is_err());
        let stale = provider.execute_with_data(&request(4)).unwrap_err();
        assert!(stale.to_string().contains("stale fencing token"));
        Ok(())
    }


}
