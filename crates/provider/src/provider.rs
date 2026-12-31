//! Provider-neutral operation planning and execution contracts.
//!
//! Providers own resource locators and operation semantics. The core validates
//! capability and provider compatibility before invoking any side effects.

use crate::resource::ResourceDescriptor;
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

mod control;
pub use control::{CancellationToken, ProviderOperationControl, ProviderStopReason};
pub mod memory;
pub mod testing;

/// Version of the serialized execution-plan contract.
pub const EXECUTION_PLAN_VERSION: u32 = 1;

/// An operation a resource provider may implement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Discover,
    Read,
    Search,
    Create,
    Copy,
    Move,
    Delete,
    Write,
}

impl OperationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Discover => "discover",
            Self::Read => "read",
            Self::Search => "search",
            Self::Create => "create",
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Delete => "delete",
            Self::Write => "write",
        }
    }
}

/// Immutable set of operations advertised by a provider.
/// Durability boundary guaranteed by a provider capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderGuaranteeDurability {
    /// State is protected only while this provider instance/process remains alive.
    ProcessLocal,
    /// State survives provider reconstruction and process restart.
    RestartSafe,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    operations: BTreeSet<OperationKind>,
    #[serde(default)]
    payload_write: bool,
    #[serde(default)]
    idempotent_operations: BTreeSet<OperationKind>,
    #[serde(default)]
    fenced_operations: BTreeSet<OperationKind>,
    #[serde(default)]
    restart_safe_idempotency: BTreeSet<OperationKind>,
    #[serde(default)]
    restart_safe_fencing: BTreeSet<OperationKind>,
}

impl ProviderCapabilities {
    pub fn new(operations: impl IntoIterator<Item = OperationKind>) -> Self {
        Self {
            operations: operations.into_iter().collect(),
            payload_write: false,
            idempotent_operations: BTreeSet::new(),
            fenced_operations: BTreeSet::new(),
            restart_safe_idempotency: BTreeSet::new(),
            restart_safe_fencing: BTreeSet::new(),
        }
    }

    pub fn supports(&self, operation: OperationKind) -> bool {
        self.operations.contains(&operation)
    }

    /// Mark this provider as accepting opaque content payloads on Write requests.
    pub fn with_payload_write(mut self) -> Self {
        self.payload_write = true;
        self
    }

    pub fn supports_payload_write(&self) -> bool { self.payload_write }

    /// Advertise provider-enforced deduplication for an operation kind.
    pub fn with_idempotency(mut self, operation: OperationKind) -> Self {
        self.idempotent_operations.insert(operation); self
    }
    pub fn supports_idempotency(&self, operation: OperationKind) -> bool {
        self.idempotent_operations.contains(&operation)
    }

    /// Upgrade an idempotency guarantee to survive provider reconstruction and restart.
    /// This must only be used when the mutation and idempotency result share one
    /// atomic durable commit boundary.
    pub fn with_durable_idempotency(mut self, operation: OperationKind) -> Self {
        self.idempotent_operations.insert(operation);
        self.restart_safe_idempotency.insert(operation);
        self
    }

    pub fn idempotency_durability(&self, operation: OperationKind) -> Option<ProviderGuaranteeDurability> {
        if self.restart_safe_idempotency.contains(&operation) {
            Some(ProviderGuaranteeDurability::RestartSafe)
        } else if self.idempotent_operations.contains(&operation) {
            Some(ProviderGuaranteeDurability::ProcessLocal)
        } else {
            None
        }
    }

    /// Advertise atomic enforcement of monotonic fencing tokens for an operation kind.
    pub fn with_fencing(mut self, operation: OperationKind) -> Self {
        self.fenced_operations.insert(operation); self
    }
    pub fn supports_fencing(&self, operation: OperationKind) -> bool {
        self.fenced_operations.contains(&operation)
    }

    /// Upgrade fencing enforcement to survive provider reconstruction and restart.
    /// The generation record must be committed atomically with the protected mutation.
    pub fn with_durable_fencing(mut self, operation: OperationKind) -> Self {
        self.fenced_operations.insert(operation);
        self.restart_safe_fencing.insert(operation);
        self
    }

    pub fn fencing_durability(&self, operation: OperationKind) -> Option<ProviderGuaranteeDurability> {
        if self.restart_safe_fencing.contains(&operation) {
            Some(ProviderGuaranteeDurability::RestartSafe)
        } else if self.fenced_operations.contains(&operation) {
            Some(ProviderGuaranteeDurability::ProcessLocal)
        } else {
            None
        }
    }

    pub fn operations(&self) -> impl Iterator<Item = OperationKind> + '_ {
        self.operations.iter().copied()
    }
}

/// Monotonic ownership token for a provider-enforced mutation scope. Providers must
/// compare and record this token atomically with the mutation; a higher token fences
/// every lower token for the same scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FencingToken {
    pub scope: String,
    pub token: u64,
}

/// Provider-neutral operation request. Parameters are interpreted only by the
/// selected provider; the core never treats them as paths or shell arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationRequest {
    pub kind: OperationKind,
    #[serde(default)]
    pub inputs: Vec<ResourceDescriptor>,
    #[serde(default)]
    pub parameters: Map<String, Value>,
    /// Opaque content supplied to a provider operation, distinct from JSON metadata.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payloads: Vec<ResourcePayload>,
    /// Stable caller-generated key for safe retries of a mutating operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Optional provider-enforced fencing identity for stale-worker exclusion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fencing: Option<FencingToken>,
}

impl OperationRequest {
    pub fn new(kind: OperationKind) -> Self {
        Self { kind, inputs: Vec::new(), parameters: Map::new(), payloads: Vec::new(), idempotency_key: None, fencing: None }
    }

    pub fn with_inputs(mut self, inputs: impl IntoIterator<Item = ResourceDescriptor>) -> Self {
        self.inputs = inputs.into_iter().collect();
        self
    }

    pub fn with_parameter(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.parameters.insert(key.into(), value.into());
        self
    }

    pub fn with_payloads(mut self, payloads: impl IntoIterator<Item = ResourcePayload>) -> Self {
        self.payloads = payloads.into_iter().collect(); self
    }
    pub fn with_idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into()); self
    }
    pub fn with_fencing(mut self, scope: impl Into<String>, token: u64) -> Self {
        self.fencing = Some(FencingToken { scope: scope.into(), token }); self
    }
}

/// A validated operation assigned to one provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedOperation {
    pub provider: String,
    pub request: OperationRequest,
}

/// Ordered, serializable execution plan. Creating a plan never performs I/O.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub version: u32,
    pub steps: Vec<PlannedOperation>,
}

impl Default for ExecutionPlan {
    fn default() -> Self { Self::new() }
}

impl ExecutionPlan {
    pub fn new() -> Self {
        Self { version: EXECUTION_PLAN_VERSION, steps: Vec::new() }
    }

    pub fn push(&mut self, step: PlannedOperation) {
        self.steps.push(step);
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == EXECUTION_PLAN_VERSION,
            "unsupported execution plan version {}",
            self.version
        );
        for (index, step) in self.steps.iter().enumerate() {
            anyhow::ensure!(
                !step.provider.trim().is_empty(),
                "execution plan step {} has an empty provider identifier",
                index + 1
            );
            let mut input_ids = BTreeSet::new();
            for resource in &step.request.inputs {
                anyhow::ensure!(
                    resource.provider.as_deref() == Some(step.provider.as_str()),
                    "execution plan step {} targets provider '{}' but input resource '{}' belongs to {:?}",
                    index + 1,
                    step.provider,
                    resource.id,
                    resource.provider
                );
                input_ids.insert(resource.id.as_str());
            }
            if let Some(fencing) = &step.request.fencing {
                anyhow::ensure!(!fencing.scope.trim().is_empty(), "execution plan step {} has an empty fencing scope", index + 1);
                anyhow::ensure!(fencing.token > 0, "execution plan step {} has a zero fencing token", index + 1);
            }
            if let Some(key) = &step.request.idempotency_key {
                anyhow::ensure!(!key.trim().is_empty(), "execution plan step {} has an empty idempotency key", index + 1);
            }
            if !step.request.payloads.is_empty() {
                anyhow::ensure!(step.request.kind == OperationKind::Write,
                    "execution plan step {} supplies content payloads to a non-write operation",
                    index + 1);
            }
            let mut payload_ids = BTreeSet::new();
            for payload in &step.request.payloads {
                payload.validate().with_context(|| format!(
                    "execution plan step {} contains an invalid input payload", index + 1
                ))?;
                anyhow::ensure!(input_ids.contains(payload.resource_id.as_str()),
                    "execution plan step {} supplies content for resource '{}' that is not an input",
                    index + 1, payload.resource_id);
                anyhow::ensure!(payload_ids.insert(payload.resource_id.as_str()),
                    "execution plan step {} supplies duplicate content for resource '{}'",
                    index + 1, payload.resource_id);
            }
        }
        Ok(())
    }
}

/// Side-effect-free, engine-resolved representation of an execution plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlanPreview {
    pub version: u32,
    pub steps: Vec<ExecutionPlanStepPreview>,
}

/// One validated step in a dry-run preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlanStepPreview {
    pub step_index: usize,
    pub provider: String,
    pub operation: OperationKind,
    pub inputs: Vec<ResourceDescriptor>,
    pub parameters: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Opaque content returned for a resource by a provider read operation.
///
/// Bytes are deliberately separate from resource attributes: arbitrary file,
/// database, and object-store content must not be coerced into JSON metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePayload {
    pub resource_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    pub bytes: Vec<u8>,
}

impl ResourcePayload {
    pub fn new(resource_id: impl Into<String>, bytes: impl Into<Vec<u8>>) -> anyhow::Result<Self> {
        let resource_id = resource_id.into();
        anyhow::ensure!(!resource_id.trim().is_empty(), "resource payload identity cannot be empty");
        Ok(Self { resource_id, media_type: None, bytes: bytes.into() })
    }

    pub fn with_media_type(mut self, media_type: impl Into<String>) -> anyhow::Result<Self> {
        let media_type = media_type.into();
        anyhow::ensure!(!media_type.trim().is_empty(), "resource payload media type cannot be empty");
        self.media_type = Some(media_type);
        Ok(self)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.resource_id.trim().is_empty(), "resource payload identity cannot be empty");
        if let Some(media_type) = &self.media_type {
            anyhow::ensure!(!media_type.trim().is_empty(), "resource payload media type cannot be empty");
        }
        Ok(())
    }
}

/// Provider execution output separates resource metadata from opaque content.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderExecutionOutput {
    #[serde(default)]
    pub resources: Vec<ResourceDescriptor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payloads: Vec<ResourcePayload>,
    /// Provider-owned structured execution metadata. This is deliberately
    /// separate from resource attributes and opaque byte payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

impl ProviderExecutionOutput {
    pub fn resources(resources: impl IntoIterator<Item = ResourceDescriptor>) -> Self {
        Self { resources: resources.into_iter().collect(), payloads: Vec::new(), metadata: None }
    }
}

/// Provider's authoritative view of an idempotent operation attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProviderOperationStatus {
    /// This provider/engine does not implement status reconciliation.
    Unsupported,
    /// The provider has no record for this key; this does not prove that an
    /// uncooperative/legacy provider never committed the operation.
    Unknown,
    /// The provider accepted the operation but has not reached a terminal state.
    InProgress,
    /// The provider confirms the operation committed and returns its original result.
    Committed(ProviderExecutionOutput),
    /// The provider confirms the operation did not commit.
    Failed {
        retryable: bool,
        message: String,
    },
}

/// Result of one provider operation in an executed plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionStepResult {
    pub step_index: usize,
    pub provider: String,
    pub output: Vec<ResourceDescriptor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payloads: Vec<ResourcePayload>,
    /// Structured provider metadata associated with this execution step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

/// Contract implemented by each resource backend.
///
/// Implementations must validate provider-specific parameters and enforce
/// their own transactional/safety guarantees. The core performs a complete
/// provider/capability preflight before calling the first `execute`.
pub trait ResourceProvider: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> ProviderCapabilities;

    /// Validate provider-specific parameters and resource constraints without
    /// performing I/O or mutating resources. The registry invokes this during
    /// complete-plan preflight, before the first provider executes.
    fn validate(&self, _operation: &PlannedOperation) -> anyhow::Result<()> {
        Ok(())
    }

    fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>>;

    /// Execute with host cancellation and deadline controls. Implementations
    /// with long-running work should override this method and periodically call
    /// control.check(); the default preserves compatibility and checks before
    /// entering the legacy operation. It deliberately does not convert a
    /// completed legacy mutation into a cancellation error after the fact.
    fn execute_with_control(
        &self,
        operation: &PlannedOperation,
        control: &ProviderOperationControl,
    ) -> anyhow::Result<ProviderExecutionOutput> {
        control.check()?;
        self.execute_with_data(operation)
    }

    /// Query the provider's durable status for an idempotent operation.
    ///
    /// Providers should return Committed with the original output when the
    /// mutation and idempotency record committed atomically. Unknown is the
    /// compatibility default and must never be interpreted as proof of failure.
    fn operation_status(
        &self,
        _operation: &PlannedOperation,
    ) -> anyhow::Result<ProviderOperationStatus> {
        Ok(ProviderOperationStatus::Unsupported)
    }

    /// Execute an operation that may return opaque resource content.
    ///
    /// Existing providers remain source-compatible: their descriptor-only
    /// implementation is wrapped automatically. Providers that support Read
    /// should override this method and return bytes in the payload collection.
    fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        self.execute(operation).map(ProviderExecutionOutput::resources)
    }
}

/// Build a plan step only when the provider advertises the requested operation
/// and every input resource is owned by that provider.
pub fn plan_operation(
    provider: &dyn ResourceProvider,
    request: OperationRequest,
) -> anyhow::Result<PlannedOperation> {
    let provider_id = provider.id();
    anyhow::ensure!(!provider_id.trim().is_empty(), "provider identifier cannot be empty");
    anyhow::ensure!(
        provider.capabilities().supports(request.kind),
        "provider '{}' does not support '{}' operations",
        provider_id,
        request.kind.as_str()
    );
    for resource in &request.inputs {
        anyhow::ensure!(
            resource.provider.as_deref() == Some(provider_id),
            "resource '{}' belongs to provider {:?}, not '{}'",
            resource.id,
            resource.provider,
            provider_id
        );
    }
    if let Some(fencing) = &request.fencing {
        anyhow::ensure!(!fencing.scope.trim().is_empty(), "fencing scope cannot be empty");
        anyhow::ensure!(fencing.token > 0, "fencing token must be greater than zero");
        anyhow::ensure!(provider.capabilities().supports_fencing(request.kind), "provider '{}' does not enforce fencing for '{}' operations", provider_id, request.kind.as_str());
    }
    if let Some(key) = &request.idempotency_key {
        anyhow::ensure!(!key.trim().is_empty(), "idempotency key cannot be empty");
        anyhow::ensure!(provider.capabilities().supports_idempotency(request.kind), "provider '{}' does not guarantee idempotency for '{}' operations", provider_id, request.kind.as_str());
    }
    if !request.payloads.is_empty() {
        anyhow::ensure!(request.kind == OperationKind::Write,
            "opaque content payloads are only valid on Write operations");
        anyhow::ensure!(provider.capabilities().supports_payload_write(),
            "provider '{}' does not support opaque content writes", provider_id);
    }
    let planned = PlannedOperation { provider: provider_id.to_owned(), request };
    provider.validate(&planned)?;
    Ok(planned)
}

/// Validated provider collection. Registration rejects ambiguous identities,
/// so plan resolution cannot silently depend on insertion order.
#[derive(Default, Clone)]
pub struct ProviderRegistry {
    providers: HashMap<String, Arc<dyn ResourceProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, provider: Arc<dyn ResourceProvider>) -> anyhow::Result<()> {
        let id = provider.id().trim();
        anyhow::ensure!(!id.is_empty(), "provider identifier cannot be empty");
        anyhow::ensure!(
            !self.providers.contains_key(id),
            "provider '{}' is already registered",
            id
        );
        self.providers.insert(id.to_owned(), provider);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn ResourceProvider>> {
        self.providers.get(id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.providers.keys().map(String::as_str)
    }

    /// Validate provider availability and capabilities without invoking a
    /// provider. The returned preview is suitable for CLI dry-run output.
    pub fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
        preflight_plan(plan, &self.providers)?;
        Ok(ExecutionPlanPreview {
            version: plan.version,
            steps: plan.steps.iter().enumerate().map(|(step_index, step)| {
                ExecutionPlanStepPreview {
                    step_index,
                    provider: step.provider.clone(),
                    operation: step.request.kind,
                    inputs: step.request.inputs.clone(),
                    parameters: step.request.parameters.clone(),
                    idempotency_key: step.request.idempotency_key.clone(),
                }
            }).collect(),
        })
    }

    pub fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
        execute_plan(plan, &self.providers)
    }

    /// Ask the owning provider to reconcile an idempotent operation key.
    /// No operation is re-executed by this method.
    pub fn operation_status(
        &self,
        operation: &PlannedOperation,
    ) -> anyhow::Result<ProviderOperationStatus> {
        let key = operation.request.idempotency_key.as_deref()
            .context("operation status lookup requires an idempotency key")?;
        anyhow::ensure!(!key.trim().is_empty(), "operation status lookup key cannot be empty");
        let provider = self.providers.get(&operation.provider)
            .with_context(|| format!("provider '{}' is not registered", operation.provider))?;
        anyhow::ensure!(provider.capabilities().supports_idempotency(operation.request.kind),
            "provider '{}' does not advertise idempotency for '{}' operations",
            operation.provider, operation.request.kind.as_str());
        provider.validate(operation)?;
        provider.operation_status(operation)
    }

    /// Execute exactly one preflighted step while exposing cooperative controls
    /// to the provider implementation.
    pub fn execute_step_with_control(
        &self,
        step: &PlannedOperation,
        step_index: usize,
        control: &ProviderOperationControl,
    ) -> anyhow::Result<ExecutionStepResult> {
        let mut plan = ExecutionPlan::new();
        plan.push(step.clone());
        preflight_plan(&plan, &self.providers)?;
        control.check()?;
        let provider = self.providers.get(&step.provider).expect("step preflight completed");
        let output = provider.execute_with_control(step, control)
            .with_context(|| format!("provider '{}' failed execution plan step {}", step.provider, step_index + 1))?;
        validate_execution_output(step, step_index, output)
    }
}

fn preflight_plan(
    plan: &ExecutionPlan,
    providers: &HashMap<String, Arc<dyn ResourceProvider>>,
) -> anyhow::Result<()> {
    plan.validate()?;

    // Complete preflight before the first side effect.
    for (index, step) in plan.steps.iter().enumerate() {
        let provider = providers.get(&step.provider).with_context(|| {
            format!("execution plan step {} requires unavailable provider '{}'", index + 1, step.provider)
        })?;
        anyhow::ensure!(
            provider.id() == step.provider.as_str(),
            "provider registry key '{}' does not match provider identity '{}'",
            step.provider,
            provider.id()
        );
        let capabilities = provider.capabilities();
        if !capabilities.supports(step.request.kind) {
            bail!(
                "provider '{}' does not support '{}' required by execution plan step {}",
                step.provider,
                step.request.kind.as_str(),
                index + 1
            );
        }
        if step.request.fencing.is_some() && !capabilities.supports_fencing(step.request.kind) {
            bail!("provider '{}' does not enforce fencing for '{}' required by execution plan step {}", step.provider, step.request.kind.as_str(), index + 1);
        }
        if step.request.idempotency_key.is_some() && !capabilities.supports_idempotency(step.request.kind) {
            bail!("provider '{}' does not guarantee idempotency for '{}' required by execution plan step {}", step.provider, step.request.kind.as_str(), index + 1);
        }
        if !step.request.payloads.is_empty() && !capabilities.supports_payload_write() {
            bail!("provider '{}' does not support opaque content writes required by execution plan step {}", step.provider, index + 1);
        }
        provider.validate(step).with_context(|| format!(
            "provider '{}' rejected execution plan step {} during preflight",
            step.provider,
            index + 1
        ))?;
    }
    Ok(())
}

/// Execute a plan after validating every step. No provider is called if any
/// provider is missing or any requested capability is unsupported.
pub fn validate_execution_output(
    step: &PlannedOperation,
    index: usize,
    execution: ProviderExecutionOutput,
) -> anyhow::Result<ExecutionStepResult> {
    let output = execution.resources;
    let mut identities = BTreeSet::new();
    for resource in &output {
        resource.validate().with_context(|| format!(
            "provider '{}' returned an invalid resource from execution plan step {}",
            step.provider, index + 1
        ))?;
        anyhow::ensure!(
            resource.provider.as_deref() == Some(step.provider.as_str()),
            "provider '{}' returned resource '{}' owned by provider {:?} in execution plan step {}",
            step.provider, resource.id, resource.provider, index + 1
        );
        anyhow::ensure!(
            identities.insert(resource.id.as_str()),
            "provider '{}' returned duplicate resource identity '{}' in execution plan step {}",
            step.provider, resource.id, index + 1
        );
    }
    let mut payload_identities = BTreeSet::new();
    for payload in &execution.payloads {
        payload.validate().with_context(|| format!(
            "provider '{}' returned an invalid payload from execution plan step {}",
            step.provider, index + 1
        ))?;
        anyhow::ensure!(
            identities.contains(payload.resource_id.as_str()),
            "provider '{}' returned content for unknown resource '{}' in execution plan step {}",
            step.provider, payload.resource_id, index + 1
        );
        anyhow::ensure!(
            payload_identities.insert(payload.resource_id.as_str()),
            "provider '{}' returned duplicate content for resource '{}' in execution plan step {}",
            step.provider, payload.resource_id, index + 1
        );
    }
    Ok(ExecutionStepResult {
        step_index: index,
        provider: step.provider.clone(),
        output,
        payloads: execution.payloads,
        metadata: execution.metadata,
    })
}

fn execute_plan(
    plan: &ExecutionPlan,
    providers: &HashMap<String, Arc<dyn ResourceProvider>>,
) -> anyhow::Result<Vec<ExecutionStepResult>> {
    preflight_plan(plan, providers)?;
    let mut results = Vec::with_capacity(plan.steps.len());
    for (index, step) in plan.steps.iter().enumerate() {
        let provider = providers.get(&step.provider).expect("provider preflight completed");
        let execution = provider.execute_with_data(step)
            .with_context(|| format!("provider '{}' failed execution plan step {}", step.provider, index + 1))?;
        results.push(validate_execution_output(step, index, execution)?);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeProvider {
        id: &'static str,
        capabilities: ProviderCapabilities,
        calls: Arc<AtomicUsize>,
    }

    impl ResourceProvider for FakeProvider {
        fn id(&self) -> &str { self.id }
        fn capabilities(&self) -> ProviderCapabilities { self.capabilities.clone() }
        fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(operation.request.inputs.clone())
        }
    }

    fn provider(id: &'static str, operations: &[OperationKind], calls: Arc<AtomicUsize>) -> FakeProvider {
        FakeProvider { id, capabilities: ProviderCapabilities::new(operations.iter().copied()), calls }
    }

    #[test]
    fn execution_plan_rejects_payloads_on_non_write_or_unrelated_resources() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("record/1", "record", Some("memory://record/1"))?
            .with_provider("memory");
        let payload = ResourcePayload::new("record/1", vec![1, 2, 3])?;

        let mut read_plan = ExecutionPlan::new();
        read_plan.push(PlannedOperation {
            provider: "memory".into(),
            request: OperationRequest::new(OperationKind::Read)
                .with_inputs([resource.clone()])
                .with_payloads([payload.clone()]),
        });
        assert!(read_plan.validate().unwrap_err().to_string().contains("non-write operation"));

        let mut unrelated_plan = ExecutionPlan::new();
        unrelated_plan.push(PlannedOperation {
            provider: "memory".into(),
            request: OperationRequest::new(OperationKind::Write)
                .with_inputs([resource])
                .with_payloads([ResourcePayload::new("record/2", vec![4])?]),
        });
        assert!(unrelated_plan.validate().unwrap_err().to_string().contains("not an input"));
        Ok(())
    }

    #[test]
    fn registry_rejects_duplicate_provider_ids() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(provider("queue", &[OperationKind::Read], calls.clone()))).unwrap();
        let error = registry.register(Arc::new(provider("queue", &[OperationKind::Write], calls))).unwrap_err();
        assert!(error.to_string().contains("already registered"));
        assert_eq!(registry.ids().collect::<Vec<_>>(), vec!["queue"]);
    }

    #[test]
    fn execution_rejects_provider_output_owned_by_another_provider() -> anyhow::Result<()> {
        struct MisbehavingProvider;
        impl ResourceProvider for MisbehavingProvider {
            fn id(&self) -> &str { "queue" }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities::new([OperationKind::Read])
            }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                Ok(vec![ResourceDescriptor::new("user/1", "row", Some("db://user/1"))?
                    .with_provider("postgres")])
            }
        }
        let provider: Arc<dyn ResourceProvider> = Arc::new(MisbehavingProvider);
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "queue".into(), request: OperationRequest::new(OperationKind::Read) });
        let registry = HashMap::from([("queue".into(), provider)]);
        let error = execute_plan(&plan, &registry).unwrap_err();
        assert!(error.to_string().contains("owned by provider"));
        Ok(())
    }

    #[test]
    fn execution_rejects_duplicate_resource_identities_from_provider() -> anyhow::Result<()> {
        struct DuplicateProvider;
        impl ResourceProvider for DuplicateProvider {
            fn id(&self) -> &str { "queue" }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities::new([OperationKind::Read])
            }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                let resource = ResourceDescriptor::new("job/1", "job", Some("queue://1"))?
                    .with_provider("queue");
                Ok(vec![resource.clone(), resource])
            }
        }
        let provider: Arc<dyn ResourceProvider> = Arc::new(DuplicateProvider);
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "queue".into(), request: OperationRequest::new(OperationKind::Read) });
        let registry = HashMap::from([("queue".into(), provider)]);
        let error = execute_plan(&plan, &registry).unwrap_err();
        assert!(error.to_string().contains("duplicate resource identity"));
        Ok(())
    }

    #[test]
    fn planning_rejects_unsupported_operations_and_foreign_resources() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let backend = provider("queue", &[OperationKind::Read], calls);
        assert!(plan_operation(&backend, OperationRequest::new(OperationKind::Delete)).is_err());

        let foreign = ResourceDescriptor::new("users/1", "row", Some("db://users/1"))?
            .with_provider("postgres");
        let request = OperationRequest::new(OperationKind::Read).with_inputs([foreign]);
        assert!(plan_operation(&backend, request).is_err());
        Ok(())
    }

    #[test]
    fn plan_serializes_and_preserves_provider_neutral_inputs() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let backend = provider("queue", &[OperationKind::Read], calls);
        let resource = ResourceDescriptor::new("job/42", "job", Some("queue://42"))?
            .with_provider("queue")
            .with_attribute("status", "ready");
        let step = plan_operation(
            &backend,
            OperationRequest::new(OperationKind::Read).with_inputs([resource.clone()]),
        )?;
        let mut plan = ExecutionPlan::new();
        plan.push(step);
        plan.validate()?;

        let encoded = serde_json::to_string(&plan)?;
        let decoded: ExecutionPlan = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, plan);
        assert_eq!(decoded.steps[0].request.inputs[0], resource);
        Ok(())
    }

    #[test]
    fn registry_preview_resolves_every_step_without_executing() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let queue: Arc<dyn ResourceProvider> = Arc::new(provider(
            "queue",
            &[OperationKind::Read, OperationKind::Write],
            calls.clone(),
        ));
        let resource = ResourceDescriptor::new("job/42", "job", Some("queue://42"))?
            .with_provider("queue");
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Read)
                .with_inputs([resource.clone()])
                .with_parameter("consistency", "strong"),
        });
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Write)
                .with_inputs([resource.clone()]),
        });
        let mut registry = ProviderRegistry::new();
        registry.register(queue)?;
        let preview = registry.preview(&plan)?;
        assert_eq!(preview.version, EXECUTION_PLAN_VERSION);
        assert_eq!(preview.steps.len(), 2);
        assert_eq!(preview.steps[0].step_index, 0);
        assert_eq!(preview.steps[0].operation, OperationKind::Read);
        assert_eq!(preview.steps[0].inputs, vec![resource]);
        assert_eq!(preview.steps[0].parameters["consistency"], "strong");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn registry_preview_preflights_all_steps_before_returning() {
        let calls = Arc::new(AtomicUsize::new(0));
        let queue: Arc<dyn ResourceProvider> = Arc::new(provider(
            "queue", &[OperationKind::Read], calls.clone(),
        ));
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Read),
        });
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Delete),
        });
        let mut registry = ProviderRegistry::new();
        registry.register(queue).unwrap();
        assert!(registry.preview(&plan).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn execution_preflights_all_steps_before_any_side_effect() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let queue: Arc<dyn ResourceProvider> = Arc::new(provider("queue", &[OperationKind::Read], calls.clone()));
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Read),
        });
        plan.push(PlannedOperation {
            provider: "queue".to_owned(),
            request: OperationRequest::new(OperationKind::Delete),
        });
        let registry = HashMap::from([("queue".to_owned(), queue)]);
        assert!(execute_plan(&plan, &registry).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn execution_preserves_order_and_returns_typed_outputs() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let queue: Arc<dyn ResourceProvider> = Arc::new(provider(
            "queue",
            &[OperationKind::Read, OperationKind::Write],
            calls.clone(),
        ));
        let resource = ResourceDescriptor::new("job/42", "job", Some("queue://42"))?
            .with_provider("queue");
        let mut plan = ExecutionPlan::new();
        for kind in [OperationKind::Read, OperationKind::Write] {
            plan.push(plan_operation(
                queue.as_ref(),
                OperationRequest::new(kind).with_inputs([resource.clone()]),
            )?);
        }
        let registry = HashMap::from([("queue".to_owned(), queue)]);
        let results = execute_plan(&plan, &registry)?;
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].step_index, 0);
        assert_eq!(results[1].step_index, 1);
        assert_eq!(results[1].output, vec![resource]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        Ok(())
    }
    #[test]
    fn execution_preserves_opaque_payload_bytes_and_rejects_orphan_payloads() -> anyhow::Result<()> {
        struct PayloadProvider {
            orphan: bool,
        }
        impl ResourceProvider for PayloadProvider {
            fn id(&self) -> &str { "blob" }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities::new([OperationKind::Read])
            }
            fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                Ok(operation.request.inputs.clone())
            }
            fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
                let resource = operation.request.inputs[0].clone();
                let resource_id = if self.orphan { "missing" } else { resource.id.as_str() };
                let payload = ResourcePayload::new(resource_id, vec![0, 255, 1])?
                    .with_media_type("application/octet-stream")?;
                Ok(ProviderExecutionOutput {
                    resources: vec![resource],
                    payloads: vec![payload],
                    metadata: None,
                })
            }
        }

        let resource = ResourceDescriptor::new("object/1", "object", Some("blob://1"))?
            .with_provider("blob");
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "blob".to_owned(),
            request: OperationRequest::new(OperationKind::Read).with_inputs([resource.clone()]),
        });
        let provider: Arc<dyn ResourceProvider> = Arc::new(PayloadProvider { orphan: false });
        let registry = HashMap::from([("blob".to_owned(), provider)]);
        let results = execute_plan(&plan, &registry)?;
        assert_eq!(results[0].output, vec![resource]);
        assert_eq!(results[0].payloads[0].bytes, vec![0, 255, 1]);
        assert_eq!(results[0].payloads[0].media_type.as_deref(), Some("application/octet-stream"));

        let provider: Arc<dyn ResourceProvider> = Arc::new(PayloadProvider { orphan: true });
        let registry = HashMap::from([("blob".to_owned(), provider)]);
        let error = execute_plan(&plan, &registry).unwrap_err();
        assert!(error.to_string().contains("unknown resource"));
        Ok(())
    }

    #[test]
    fn resource_payload_rejects_empty_identity_and_media_type() {
        assert!(ResourcePayload::new(" ", vec![1]).is_err());
        let payload = ResourcePayload::new("object/1", vec![1]).unwrap();
        assert!(payload.with_media_type(" ").is_err());
    }


    #[test]
    fn idempotency_keys_are_validated_and_provider_capabilities_are_enforced() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let backend = provider("queue", &[OperationKind::Delete], calls.clone());
        let request = OperationRequest::new(OperationKind::Delete).with_idempotency_key("move-42:delete-source");
        assert!(plan_operation(&backend, request.clone()).unwrap_err().to_string().contains("does not guarantee idempotency"));
        let capable = FakeProvider {
            id: "queue",
            capabilities: ProviderCapabilities::new([OperationKind::Delete]).with_idempotency(OperationKind::Delete),
            calls: calls.clone(),
        };
        let planned = plan_operation(&capable, request)?;
        assert_eq!(planned.request.idempotency_key.as_deref(), Some("move-42:delete-source"));
        let mut plan = ExecutionPlan::new(); plan.push(planned);
        let decoded: ExecutionPlan = serde_json::from_str(&serde_json::to_string(&plan)?)?;
        assert_eq!(decoded, plan);
        let mut invalid = ExecutionPlan::new();
        invalid.push(PlannedOperation { provider: "queue".into(), request: OperationRequest::new(OperationKind::Delete).with_idempotency_key(" ") });
        assert!(invalid.validate().unwrap_err().to_string().contains("empty idempotency key"));
        Ok(())
    }

    #[test]
    fn registry_preflight_rejects_idempotency_without_provider_guarantee_before_execution() {
        let calls = Arc::new(AtomicUsize::new(0));
        let queue: Arc<dyn ResourceProvider> = Arc::new(provider("queue", &[OperationKind::Write], calls.clone()));
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "queue".into(), request: OperationRequest::new(OperationKind::Write).with_idempotency_key("request-001") });
        let registry = HashMap::from([("queue".to_owned(), queue)]);
        let error = execute_plan(&plan, &registry).unwrap_err();
        assert!(error.to_string().contains("does not guarantee idempotency"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }


    #[test]
    fn fenced_operations_require_provider_enforcement_before_execution() -> anyhow::Result<()> {
        let calls = Arc::new(AtomicUsize::new(0));
        let unsupported: Arc<dyn ResourceProvider> = Arc::new(provider(
            "queue", &[OperationKind::Delete], calls.clone(),
        ));
        let resource = ResourceDescriptor::new("record/1", "record", Some("queue://1"))?
            .with_provider("queue");
        let request = OperationRequest::new(OperationKind::Delete)
            .with_inputs([resource])
            .with_idempotency_key("move-1:delete")
            .with_fencing("move-1", 1);
        assert!(plan_operation(unsupported.as_ref(), request.clone())
            .unwrap_err().to_string().contains("does not enforce fencing"));

        let capable = FakeProvider {
            id: "queue",
            capabilities: ProviderCapabilities::new([OperationKind::Delete])
                .with_idempotency(OperationKind::Delete)
                .with_fencing(OperationKind::Delete),
            calls: calls.clone(),
        };
        let planned = plan_operation(&capable, request)?;
        let mut plan = ExecutionPlan::new();
        plan.push(planned);
        let decoded: ExecutionPlan = serde_json::from_str(&serde_json::to_string(&plan)?)?;
        assert_eq!(decoded, plan);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn execution_plan_rejects_invalid_fencing_identity() {
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "queue".into(),
            request: OperationRequest::new(OperationKind::Delete)
                .with_fencing(" ", 0),
        });
        assert!(plan.validate().unwrap_err().to_string().contains("empty fencing scope"));
    }


    #[test]
    fn provider_guarantee_durability_is_explicit_and_backward_compatible() -> anyhow::Result<()> {
        let process_local = ProviderCapabilities::new([OperationKind::Delete])
            .with_idempotency(OperationKind::Delete)
            .with_fencing(OperationKind::Delete);
        assert_eq!(
            process_local.idempotency_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::ProcessLocal)
        );
        assert_eq!(
            process_local.fencing_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::ProcessLocal)
        );

        let restart_safe = ProviderCapabilities::new([OperationKind::Delete])
            .with_durable_idempotency(OperationKind::Delete)
            .with_durable_fencing(OperationKind::Delete);
        assert_eq!(
            restart_safe.idempotency_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::RestartSafe)
        );
        assert_eq!(
            restart_safe.fencing_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::RestartSafe)
        );
        let decoded: ProviderCapabilities = serde_json::from_str(&serde_json::to_string(&restart_safe)?)?;
        assert_eq!(decoded, restart_safe);

        // Serialized capabilities from the previous contract omit the new
        // durability fields and remain process-local rather than being upgraded.
        let legacy = serde_json::json!({
            "operations": ["delete"],
            "payload_write": false,
            "idempotent_operations": ["delete"],
            "fenced_operations": ["delete"]
        });
        let decoded: ProviderCapabilities = serde_json::from_value(legacy)?;
        assert_eq!(
            decoded.idempotency_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::ProcessLocal)
        );
        assert_eq!(
            decoded.fencing_durability(OperationKind::Delete),
            Some(ProviderGuaranteeDurability::ProcessLocal)
        );
        Ok(())
    }

}
