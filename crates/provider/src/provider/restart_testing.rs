//! Restart-boundary conformance checks for persistent resource providers.
//!
//! Unlike the process-local idempotency/fencing suite, this harness constructs
//! a fresh provider instance between the initial mutation and reconciliation.
//! The factory must reopen the same durable backend each time.

use crate::{
    ExecutionPlan, ExecutionStepResult, OperationKind, OperationRequest, PlannedOperation,
    ProviderCapabilities, ProviderGuaranteeDurability, ProviderOperationStatus, ProviderRegistry, ResourceProvider,
};
use anyhow::{Context, bail};
use std::sync::Arc;

fn execute_with_provider(
    provider: &Arc<dyn ResourceProvider>,
    plan: &ExecutionPlan,
) -> anyhow::Result<Vec<ExecutionStepResult>> {
    let mut registry = ProviderRegistry::new();
    registry.register(provider.clone())?;
    registry.execute(plan)
}

/// Evidence that idempotency and fencing survived provider reconstruction.
#[derive(Debug)]
pub struct ProviderRestartConformanceReport {
    pub provider: String,
    pub operation: OperationKind,
    pub scope: String,
    pub initial_token: u64,
    pub successor_token: u64,
    pub recovered_original_result: bool,
    pub stale_token_rejected: bool,
}

/// Reopen a provider between attempts and verify durable idempotency/status/fencing.
///
/// `provider_factory` must return a new provider instance connected to the same
/// persistent backend on every call. The request is executed with generation N,
/// the provider is reconstructed, its status must still report the original
/// committed result, generation N+1 must replay that result, and delayed
/// generation N must be rejected. This function performs real mutations and
/// therefore requires a disposable test namespace or backend.
///
/// This is intentionally stricter than `run_provider_fencing_conformance`:
/// process-local caches cannot pass a restart-boundary check.
pub fn run_provider_restart_conformance<F>(
    mut provider_factory: F,
    request: OperationRequest,
    scope: impl Into<String>,
    initial_token: u64,
) -> anyhow::Result<ProviderRestartConformanceReport>
where
    F: FnMut() -> anyhow::Result<Arc<dyn ResourceProvider>>,
{
    let scope = scope.into();
    anyhow::ensure!(!scope.trim().is_empty(), "restart conformance fencing scope cannot be empty");
    anyhow::ensure!(
        initial_token > 0 && initial_token < u64::MAX,
        "restart conformance initial token must be positive and leave room for a successor"
    );
    anyhow::ensure!(
        request.idempotency_key.as_deref().is_some_and(|key| !key.trim().is_empty()),
        "restart conformance requires a non-empty idempotency key"
    );
    anyhow::ensure!(
        request.fencing.is_none(),
        "restart conformance request must not already contain a fencing token"
    );

    let first_provider = provider_factory().context("opening initial provider instance")?;
    let provider_id = first_provider.id().trim().to_owned();
    anyhow::ensure!(!provider_id.is_empty(), "provider identifier cannot be empty");
    let operation = request.kind;
    anyhow::ensure!(
        matches!(operation, OperationKind::Create | OperationKind::Copy | OperationKind::Move | OperationKind::Delete | OperationKind::Write),
        "restart conformance requires a mutating operation"
    );
    let capabilities: ProviderCapabilities = first_provider.capabilities();
    anyhow::ensure!(capabilities.supports(operation), "provider '{}' does not advertise '{}'", provider_id, operation.as_str());
    anyhow::ensure!(capabilities.supports_idempotency(operation), "provider '{}' does not advertise idempotency for '{}'", provider_id, operation.as_str());
    anyhow::ensure!(capabilities.supports_fencing(operation), "provider '{}' does not advertise fencing for '{}'", provider_id, operation.as_str());
    anyhow::ensure!(
        capabilities.idempotency_durability(operation) == Some(ProviderGuaranteeDurability::RestartSafe),
        "provider '{}' does not declare restart-safe idempotency for '{}'",
        provider_id, operation.as_str()
    );
    anyhow::ensure!(
        capabilities.fencing_durability(operation) == Some(ProviderGuaranteeDurability::RestartSafe),
        "provider '{}' does not declare restart-safe fencing for '{}'",
        provider_id, operation.as_str()
    );

    let successor_token = initial_token + 1;
    let execute = |provider: &Arc<dyn ResourceProvider>, token| -> anyhow::Result<Vec<ExecutionStepResult>> {
        anyhow::ensure!(provider.id().trim() == provider_id, "provider factory changed identity across reconstruction");
        let mut fenced = request.clone();
        fenced.fencing = Some(crate::FencingToken { scope: scope.clone(), token });
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: provider_id.clone(), request: fenced });
        execute_with_provider(provider, &plan)
    };

    let initial = execute(&first_provider, initial_token)
        .context("initial durable provider mutation failed")?;
    anyhow::ensure!(initial.len() == 1, "provider '{}' returned {} step results for one conformance operation", provider_id, initial.len());
    drop(first_provider);

    let reopened = provider_factory().context("reopening provider after simulated restart")?;
    anyhow::ensure!(reopened.id().trim() == provider_id, "provider factory changed identity after restart");
    let reopened_capabilities = reopened.capabilities();
    anyhow::ensure!(reopened_capabilities.supports(operation), "reopened provider no longer advertises '{}'", operation.as_str());
    anyhow::ensure!(reopened_capabilities.supports_idempotency(operation), "reopened provider no longer advertises idempotency for '{}'", operation.as_str());
    anyhow::ensure!(reopened_capabilities.supports_fencing(operation), "reopened provider no longer advertises fencing for '{}'", operation.as_str());
    anyhow::ensure!(reopened_capabilities.idempotency_durability(operation) == Some(ProviderGuaranteeDurability::RestartSafe), "reopened provider lost restart-safe idempotency declaration");
    anyhow::ensure!(reopened_capabilities.fencing_durability(operation) == Some(ProviderGuaranteeDurability::RestartSafe), "reopened provider lost restart-safe fencing declaration");
    let mut status_request = request.clone();
    status_request.fencing = Some(crate::FencingToken { scope: scope.clone(), token: initial_token });
    let status_operation = PlannedOperation { provider: provider_id.clone(), request: status_request };
    reopened.validate(&status_operation).context("reopened provider rejected status request")?;
    match reopened.operation_status(&status_operation)? {
        ProviderOperationStatus::Committed(output) => {
            anyhow::ensure!(
                output.resources == initial[0].output && output.payloads == initial[0].payloads && output.metadata == initial[0].metadata,
                "provider '{}' returned a different committed result after restart",
                provider_id
            );
        }
        ProviderOperationStatus::Unknown => bail!("provider '{}' lost its idempotency record across restart", provider_id),
        ProviderOperationStatus::Unsupported => bail!("provider '{}' does not support operation reconciliation", provider_id),
        ProviderOperationStatus::InProgress => bail!("provider '{}' reports the completed initial operation as in progress after restart", provider_id),
        ProviderOperationStatus::Failed { message, .. } => bail!("provider '{}' reports the committed initial operation as failed after restart: {}", provider_id, message),
    }

    let successor = execute(&reopened, successor_token)
        .context("provider failed successor-generation replay after restart")?;
    anyhow::ensure!(successor == initial, "provider '{}' changed the original result during successor-generation replay", provider_id);
    let stale = execute(&reopened, initial_token);
    anyhow::ensure!(stale.is_err(), "provider '{}' accepted stale generation {} after restart and successor generation {}", provider_id, initial_token, successor_token);

    Ok(ProviderRestartConformanceReport {
        provider: provider_id,
        operation,
        scope,
        initial_token,
        successor_token,
        recovered_original_result: true,
        stale_token_rejected: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_operation;
    use resource::ResourceDescriptor;
    use crate::memory::MemoryProvider;

    fn memory_provider_with_seed() -> anyhow::Result<Arc<dyn ResourceProvider>> {
        let provider: Arc<dyn ResourceProvider> = Arc::new(MemoryProvider::new());
        let seed = ResourceDescriptor::new("records/1", "record", Some("memory://records/1".to_owned()))?;
        let create = OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(seed)?);
        let planned = plan_operation(provider.as_ref(), create)?;
        let mut plan = ExecutionPlan::new();
        plan.push(planned);
        execute_with_provider(&provider, &plan)?;
        Ok(provider)
    }

    #[test]
    fn restart_suite_rejects_process_local_idempotency_and_fencing_state() {
        let request = OperationRequest::new(OperationKind::Delete)
            .with_inputs([ResourceDescriptor::new(
                "records/1", "record", Some("memory://records/1".to_owned()),
            ).unwrap().with_provider("memory")])
            .with_idempotency_key("restart-check:delete");
        let result = run_provider_restart_conformance(memory_provider_with_seed, request, "restart-check", 10);
        assert!(result.unwrap_err().to_string().contains("does not declare restart-safe idempotency"));
    }

    #[test]
    fn restart_suite_rejects_read_operations_before_opening_provider() {
        let opened = std::sync::atomic::AtomicUsize::new(0);
        let request = OperationRequest::new(OperationKind::Read)
            .with_idempotency_key("restart-check:read");
        let result = run_provider_restart_conformance(
            || {
                opened.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                memory_provider_with_seed()
            },
            request,
            "restart-check",
            10,
        );
        assert!(result.unwrap_err().to_string().contains("requires a mutating operation"));
        assert_eq!(opened.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn restart_suite_rejects_invalid_identity_before_opening_provider() {
        let opened = std::sync::atomic::AtomicUsize::new(0);
        let request = OperationRequest::new(OperationKind::Delete);
        let result = run_provider_restart_conformance(
            || {
                opened.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                memory_provider_with_seed()
            },
            request,
            "restart-check",
            10,
        );
        assert!(result.is_err());
        assert_eq!(opened.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}
