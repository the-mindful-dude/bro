//! Optional host-embeddable adapter between Xiron Executor invocations and
//! Bro's replaceable resource-operation execution contract.
//!
//! The crate owns no transport, provider registry, scheduler, or persistence.
//! A host supplies an ExecutionEngine and maps Xiron's gRPC Executor context
//! into XironExecutionContext. Transport and engine implementations stay replaceable.

use anyhow::Context;
use execution::{CancellationToken, ExecutionControl, ExecutionEngine, ExecutionFailure};
use provider::{
    ExecutionPlan, ExecutionStepResult,
    OperationKind, PlannedOperation, ProviderOperationStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};

pub const XIRON_ADAPTER_SCHEMA_VERSION: u32 = 1;
/// Xiron's native gRPC Executor protocol. The one-shot JSON protocol is
/// intentionally rejected for durable Bro mutations because it omits stable
/// logical-operation and resume-delivery identities.
pub const XIRON_EXECUTOR_PROTOCOL_VERSION: &str = "xiron/executor-v1";
pub const XIRON_FEATURE_CANCELLATION: &str = "cancellation";
pub const XIRON_FEATURE_SUSPEND: &str = "suspend";

/// Version of the local Go/Rust host IPC envelope.
pub const XIRON_IPC_PROTOCOL_VERSION: u32 = 1;

#[cfg(unix)]
pub mod ipc;
#[cfg(unix)]
pub mod host;

/// Features a transport host has actually implemented and can safely advertise.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XironHostCapabilities {
    pub cancellation: bool,
    pub suspend: bool,
    /// Zero means no adapter-level concurrency limit.
    pub max_concurrent_executions: usize,
}


/// Transport-neutral projection of Xiron InitializeRequest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironInitializeRequest {
    pub protocol_version: String,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

/// Transport-neutral projection of Xiron InitializeResponse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironInitializeResponse {
    pub protocol_version: String,
    pub features: Vec<String>,
    pub metadata: BTreeMap<String, String>,
}
const MUTATING_OPERATIONS: [OperationKind; 5] = [
    OperationKind::Create, OperationKind::Copy, OperationKind::Move,
    OperationKind::Delete, OperationKind::Write,
];

/// Stable identity supplied by Xiron's Executor execution context.
/// logical_operation_id survives retries; attempt_id is diagnostic only.
/// Xiron's one-shot JSON/stdio envelope omits these fields, so durable
/// mutations require a transport/SDK that supplies the full execution context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XironExecutionContext {
    pub execution_id: String,
    pub correlation_id: String,
    pub attempt_id: String,
    pub logical_operation_id: String,
    /// Xiron resume delivery identity. Redelivery of the same delivery reuses it.
    pub delivery_id: Option<String>,
    /// Original resume metadata, retained for host policy and diagnostics.
    pub resume: Option<XironResumeContext>,
    pub timeout_ms: Option<u64>,
}

/// Resume metadata from Xiron's Executor protocol, represented without a
/// dependency on generated protobuf or a particular SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XironResumeContext {
    pub delivery_id: String,
    pub cause: String,
    pub signal_name: String,
    /// Signal payload, preserved as protocol-native JSON values.
    pub payload: BTreeMap<String, Value>,
}

/// Transport-neutral projection of Xiron Executor's native ExecuteRequest.
/// The host maps generated protobuf fields into this type at the integration edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironExecutorRequestContext {
    pub execution_id: String,
    pub correlation_id: String,
    pub attempt_id: String,
    pub logical_operation_id: String,
    /// Xiron protocol uses zero to mean no timeout.
    pub timeout_ms: i64,
    pub resume: Option<XironResumeRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironResumeRequest {
    pub cause: String,
    pub signal_name: String,
    pub delivery_id: String,
    /// Resume payload from Xiron's ResumeInput.payload.
    pub payload: BTreeMap<String, Value>,
}

impl TryFrom<XironExecutorRequestContext> for XironExecutionContext {
    type Error = anyhow::Error;

    fn try_from(request: XironExecutorRequestContext) -> anyhow::Result<Self> {
        anyhow::ensure!(request.timeout_ms >= 0, "Xiron timeout_ms cannot be negative");
        let (delivery_id, resume) = match request.resume {
            Some(resume) => {
                anyhow::ensure!(!resume.delivery_id.trim().is_empty(),
                    "Xiron resume delivery_id is required for resumed executions");
                anyhow::ensure!(matches!(resume.cause.as_str(), "signal" | "timer" | "deadline"),
                    "unsupported Xiron resume cause '{}'", resume.cause);
                let delivery_id = resume.delivery_id;
                (Some(delivery_id.clone()), Some(XironResumeContext {
                    delivery_id,
                    cause: resume.cause, signal_name: resume.signal_name,
                    payload: resume.payload,
                }))
            }
            None => (None, None),
        };
        let context = Self {
            execution_id: request.execution_id,
            correlation_id: request.correlation_id,
            attempt_id: request.attempt_id,
            logical_operation_id: request.logical_operation_id,
            delivery_id,
            resume,
            timeout_ms: (request.timeout_ms > 0).then_some(request.timeout_ms as u64),
        };
        context.validate()?;
        Ok(context)
    }
}

impl XironExecutionContext {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.logical_operation_id.trim().is_empty(),
            "Xiron logical_operation_id is required for Bro resource execution");
        anyhow::ensure!(self.logical_operation_id.len() <= 512,
            "Xiron logical_operation_id exceeds 512 bytes");
        if let Some(delivery_id) = &self.delivery_id {
            anyhow::ensure!(!delivery_id.trim().is_empty(), "Xiron delivery_id must not be empty when supplied");
            anyhow::ensure!(delivery_id.len() <= 128, "Xiron delivery_id exceeds 128 bytes");
        }
        match (&self.delivery_id, &self.resume) {
            (None, None) => {}
            (Some(delivery_id), Some(resume)) => {
                anyhow::ensure!(delivery_id == &resume.delivery_id,
                    "Xiron resume delivery identity is inconsistent");
                anyhow::ensure!(matches!(resume.cause.as_str(), "signal" | "timer" | "deadline"),
                    "unsupported Xiron resume cause '{}'", resume.cause);
                anyhow::ensure!(resume.cause != "signal" || !resume.signal_name.trim().is_empty(),
                    "Xiron signal resume requires signal_name");
                anyhow::ensure!(
                    resume.cause == "signal" || resume.payload.is_empty(),
                    "Xiron timer and deadline resumes must not contain a payload",
                );
            }
            (Some(_), None) => anyhow::bail!("Xiron delivery identity requires resume metadata"),
            (None, Some(_)) => anyhow::bail!("Xiron resume metadata requires a delivery identity"),
        }
        if let Some(timeout) = self.timeout_ms {
            anyhow::ensure!(timeout > 0, "Xiron timeout_ms must be positive when supplied");
        }
        Ok(())
    }
}

/// Host-replaceable policy for mapping Xiron's logical operation and delivery
/// identities to provider idempotency keys. Implementations must be stable
/// across retries of one delivery and distinct across separate resume deliveries.
pub trait OperationIdentityStrategy: Send + Sync {
    fn id(&self) -> &str;
    fn idempotency_key(&self, context: &XironExecutionContext, step_index: usize, operation: &PlannedOperation) -> anyhow::Result<String>;
}

/// Default versioned mapping. A resumed delivery is a distinct mutation scope;
/// attempt IDs are intentionally excluded because retries change them.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogicalOperationIdentityV2;

impl OperationIdentityStrategy for LogicalOperationIdentityV2 {
    fn id(&self) -> &str { "xiron.logical-delivery.v2" }
    fn idempotency_key(&self, context: &XironExecutionContext, step_index: usize, operation: &PlannedOperation) -> anyhow::Result<String> {
        Ok(stable_delivery_idempotency_key(
            &context.logical_operation_id, context.delivery_id.as_deref(),
            step_index, &operation.provider, operation.request.kind,
        ))
    }
}

/// Uses host-injected engine and identity strategy: provider-backed, remote,
/// custom, or a future Xiron-compatible identity implementation.
#[derive(Clone)]
pub struct XironExecutorAdapter {
    engine: Arc<dyn ExecutionEngine>,
    identity: Arc<dyn OperationIdentityStrategy>,
    host_capabilities: XironHostCapabilities,
}

impl XironExecutorAdapter {
    pub fn new(engine: Arc<dyn ExecutionEngine>) -> Self {
        Self::with_identity_strategy(engine, Arc::new(LogicalOperationIdentityV2))
    }

    pub fn with_identity_strategy(engine: Arc<dyn ExecutionEngine>, identity: Arc<dyn OperationIdentityStrategy>) -> Self {
        Self { engine, identity, host_capabilities: XironHostCapabilities::default() }
    }

    /// Declare only features the embedding transport host can really bridge.
    pub fn with_host_capabilities(mut self, capabilities: XironHostCapabilities) -> Self {
        self.host_capabilities = capabilities;
        self
    }

    pub fn host_capabilities(&self) -> &XironHostCapabilities { &self.host_capabilities }

    pub fn engine_id(&self) -> &str { self.engine.id() }

    /// Negotiate the native Xiron gRPC Executor protocol before accepting
    /// executions. Cancellation is exposed through execute_with_cancellation;
    /// suspend is exposed as a validated response projection for the host.
    pub fn initialize(&self, request: &XironInitializeRequest) -> anyhow::Result<XironInitializeResponse> {
        anyhow::ensure!(
            request.protocol_version == XIRON_EXECUTOR_PROTOCOL_VERSION,
            "unsupported Xiron Executor protocol '{}'; expected '{}'",
            request.protocol_version,
            XIRON_EXECUTOR_PROTOCOL_VERSION,
        );
        let mut metadata = request.metadata.clone();
        metadata.insert("bro.adapter.schema_version".into(), XIRON_ADAPTER_SCHEMA_VERSION.to_string());
        metadata.insert("bro.execution_engine".into(), self.engine.id().to_owned());
        metadata.insert("bro.operation_identity".into(), self.identity.id().to_owned());
        let mut features = Vec::new();
        if self.host_capabilities.cancellation {
            features.push(XIRON_FEATURE_CANCELLATION.into());
        }
        if self.host_capabilities.suspend {
            features.push(XIRON_FEATURE_SUSPEND.into());
        }
        metadata.insert(
            "bro.max_concurrent_executions".into(),
            self.host_capabilities.max_concurrent_executions.to_string(),
        );
        Ok(XironInitializeResponse {
            protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(),
            features,
            metadata,
        })
    }
    pub fn identity_strategy_id(&self) -> &str { self.identity.id() }

    /// Handle the Xiron params map. The Bro request lives under params.bro.
    pub fn execute(&self, context: &XironExecutionContext, params: &Value) -> XironExecutorResponse {
        self.execute_with_cancellation(context, params, None)
    }

    /// Convert a native Xiron request context and execute it in one
    /// validated boundary operation. Transport hosts should prefer this over
    /// manually constructing XironExecutionContext.
    pub fn execute_request(
        &self,
        request: XironExecutorRequestContext,
        params: &Value,
        cancellation: Option<CancellationToken>,
    ) -> XironExecutorResponse {
        match XironExecutionContext::try_from(request) {
            Ok(context) => self.execute_with_cancellation(&context, params, cancellation),
            Err(error) => XironExecutorResponse::failure(format!("{error:#}"), None),
        }
    }

    /// Variant for hosts that can propagate Xiron cancellation.
    pub fn execute_with_cancellation(
        &self,
        context: &XironExecutionContext,
        params: &Value,
        cancellation: Option<CancellationToken>,
    ) -> XironExecutorResponse {
        match self.execute_inner(context, params, cancellation) {
            Ok(result) => XironExecutorResponse::success(result),
            Err(error) => {
                let failure = error.downcast_ref::<ExecutionFailure>().cloned();
                XironExecutorResponse::failure(format!("{error:#}"), failure)
            }
        }
    }

    fn execute_inner(
        &self,
        context: &XironExecutionContext,
        params: &Value,
        cancellation: Option<CancellationToken>,
    ) -> anyhow::Result<Map<String, Value>> {
        context.validate()?;
        let envelope: BroRequest = serde_json::from_value(
            params.get("bro").cloned().ok_or_else(|| anyhow::anyhow!(
                "missing params.bro: expected the versioned Bro Executor request"
            ))?
        )?;
        anyhow::ensure!(envelope.schema_version == XIRON_ADAPTER_SCHEMA_VERSION,
            "unsupported Bro Xiron adapter schema version {}; supported version is {}",
            envelope.schema_version, XIRON_ADAPTER_SCHEMA_VERSION);

        match envelope.action.as_str() {
            "preview" => {
                anyhow::ensure!(envelope.operation.is_none(), "preview does not accept operation");
                let mut plan = envelope.plan.context("preview requires plan")?;
                anyhow::ensure!(!plan.steps.is_empty(), "preview requires at least one plan step");
                attach_idempotency_keys(&mut plan, context, self.identity.as_ref())?;
                let preview = self.engine.preview(&plan)?;
                result_envelope(self.engine.id(), "preview", json!({"preview": preview}))
            }
            "execute" => {
                anyhow::ensure!(envelope.operation.is_none(), "execute does not accept operation");
                let mut plan = envelope.plan.context("execute requires plan")?;
                anyhow::ensure!(!plan.steps.is_empty(), "execute requires at least one plan step");
                attach_idempotency_keys(&mut plan, context, self.identity.as_ref())?;
                let mut control = ExecutionControl::new();
                if let Some(timeout_ms) = context.timeout_ms {
                    control = control.with_timeout(std::time::Duration::from_millis(timeout_ms));
                }
                if let Some(token) = cancellation { control = control.with_cancellation(token); }
                let results = self.engine.execute_with_control(&plan, &control)?;
                validate_results(&plan, &results)?;
                result_envelope(self.engine.id(), "execute", json!({"steps": results}))
            }
            "operation_status" => {
                anyhow::ensure!(envelope.plan.is_none(), "operation_status does not accept plan");
                let mut operation = envelope.operation.context("operation_status requires operation")?;
                let step_index = envelope.step_index.unwrap_or(0);
                attach_operation_idempotency_key(&mut operation, context, step_index, self.identity.as_ref())?;
                let status: ProviderOperationStatus = self.engine.operation_status(&operation)?;
                result_envelope(self.engine.id(), "operation_status", json!({
                    "step_index": step_index, "operation": operation, "status": status
                }))
            }
            action => anyhow::bail!("unsupported Bro Xiron action '{action}'"),
        }
    }
}


/// Health projection for a host's Xiron ExecutorService.Health response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironHealthResponse {
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub active_executions: usize,
    pub max_executions: usize,
}

/// Result of beginning graceful shutdown. In-flight work is never interrupted
/// implicitly; the host waits for it to drain or applies its own shutdown deadline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XironShutdownResponse {
    pub draining: bool,
    pub active_executions: usize,
}

#[derive(Debug)]
struct XironSessionState {
    initialize_request: Option<XironInitializeRequest>,
    initialize_response: Option<XironInitializeResponse>,
    shutting_down: bool,
    active_executions: usize,
}

struct XironSessionShared {
    state: Mutex<XironSessionState>,
    drained: Condvar,
}

/// Process-lifetime session state for a native Xiron Executor host.
///
/// This layer does not own a gRPC server or scheduler. It enforces the protocol
/// lifecycle at the adapter boundary: initialize once, bound concurrency,
/// reject work while draining, report health, and wait for in-flight calls.
#[derive(Clone)]
pub struct XironExecutorSession {
    adapter: XironExecutorAdapter,
    shared: Arc<XironSessionShared>,
}

impl XironExecutorSession {
    pub fn new(adapter: XironExecutorAdapter) -> Self {
        Self {
            adapter,
            shared: Arc::new(XironSessionShared {
                state: Mutex::new(XironSessionState {
                    initialize_request: None,
                    initialize_response: None,
                    shutting_down: false,
                    active_executions: 0,
                }),
                drained: Condvar::new(),
            }),
        }
    }

    /// Whether cancellation was negotiated with the embedding host.
    pub fn supports_cancellation(&self) -> bool {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.initialize_response.as_ref().is_some_and(|r| r.features.iter().any(|f| f == XIRON_FEATURE_CANCELLATION))
    }

    pub fn is_initialized(&self) -> bool {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.initialize_response.is_some()
    }

    pub fn initialize(&self, request: &XironInitializeRequest) -> anyhow::Result<XironInitializeResponse> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        anyhow::ensure!(!state.shutting_down, "Xiron Executor session is shutting down");
        if let Some(previous) = &state.initialize_request {
            anyhow::ensure!(previous == request, "Xiron Executor session was initialized with different protocol metadata");
            return Ok(state.initialize_response.as_ref().expect("initialized response").clone());
        }
        let response = self.adapter.initialize(request)?;
        state.initialize_request = Some(request.clone());
        state.initialize_response = Some(response.clone());
        Ok(response)
    }

    pub fn execute_request(
        &self,
        request: XironExecutorRequestContext,
        params: &Value,
        cancellation: Option<CancellationToken>,
    ) -> XironExecutorResponse {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.initialize_response.is_none() {
                return XironExecutorResponse::failure("Xiron Executor session is not initialized".into(), None);
            }
            if state.shutting_down {
                return XironExecutorResponse::failure("Xiron Executor session is shutting down".into(), None);
            }
            if cancellation.is_some() && !self.adapter.host_capabilities.cancellation {
                return XironExecutorResponse::failure(
                    "host supplied cancellation without negotiating the cancellation feature".into(), None
                );
            }
            let limit = self.adapter.host_capabilities.max_concurrent_executions;
            if limit > 0 && state.active_executions >= limit {
                return XironExecutorResponse::failure("Xiron Executor concurrency limit reached".into(), None);
            }
            state.active_executions += 1;
        }

        let _guard = XironExecutionLease { shared: self.shared.clone() };
        self.adapter.execute_request(request, params, cancellation)
    }

    pub fn suspended(&self, outcome: XironSuspendOutcome) -> anyhow::Result<XironExecutorResponse> {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        anyhow::ensure!(state.initialize_response.is_some(), "Xiron Executor session is not initialized");
        anyhow::ensure!(
            state.initialize_response.as_ref().is_some_and(|r| r.features.iter().any(|f| f == XIRON_FEATURE_SUSPEND)),
            "Xiron suspend outcome requires the suspend feature to be negotiated",
        );
        XironExecutorResponse::suspended(outcome)
    }

    pub fn health(&self) -> XironHealthResponse {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let max = self.adapter.host_capabilities.max_concurrent_executions;
        let at_capacity = max > 0 && state.active_executions >= max;
        let ready = state.initialize_response.is_some() && !state.shutting_down && !at_capacity;
        let message = if state.shutting_down {
            Some("shutting down".into())
        } else if state.initialize_response.is_none() {
            Some("initialization required".into())
        } else if at_capacity {
            Some("concurrency limit reached".into())
        } else {
            None
        };
        XironHealthResponse {
            ready,
            message,
            active_executions: state.active_executions,
            max_executions: max,
        }
    }

    /// Stop admitting new work. Existing requests are allowed to finish.
    pub fn shutdown(&self) -> XironShutdownResponse {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.shutting_down = true;
        if state.active_executions == 0 {
            self.shared.drained.notify_all();
        }
        XironShutdownResponse { draining: state.active_executions > 0, active_executions: state.active_executions }
    }

    /// Wait until all accepted executions have completed or the host deadline expires.
    pub fn wait_for_drain(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.active_executions > 0 {
            let now = std::time::Instant::now();
            if now >= deadline { return false; }
            let remaining = deadline.saturating_duration_since(now);
            let (next, result) = self.shared.drained.wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
            if result.timed_out() && state.active_executions > 0 { return false; }
        }
        true
    }
}

struct XironExecutionLease {
    shared: Arc<XironSessionShared>,
}

impl Drop for XironExecutionLease {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active_executions = state.active_executions.saturating_sub(1);
        if state.active_executions == 0 {
            self.shared.drained.notify_all();
        }
    }
}

fn validate_results(plan: &ExecutionPlan, results: &[ExecutionStepResult]) -> anyhow::Result<()> {
    anyhow::ensure!(results.len() == plan.steps.len(),
        "execution engine returned {} results for {} plan steps",
        results.len(), plan.steps.len());
    for (index, result) in results.iter().enumerate() {
        anyhow::ensure!(result.step_index == index,
            "execution engine returned an out-of-order result for step {}", index);
        anyhow::ensure!(result.provider == plan.steps[index].provider,
            "execution engine returned provider '{}' for step {} owned by '{}'",
            result.provider, index, plan.steps[index].provider);
    }
    Ok(())
}

fn result_envelope(engine: &str, action: &str, payload: Value) -> anyhow::Result<Map<String, Value>> {
    let mut result = Map::new();
    result.insert("schema_version".into(), json!(XIRON_ADAPTER_SCHEMA_VERSION));
    result.insert("engine".into(), json!(engine));
    result.insert("action".into(), json!(action));
    if let Value::Object(mut fields) = payload { result.append(&mut fields); }
    Ok(result)
}

fn attach_idempotency_keys(
    plan: &mut ExecutionPlan,
    context: &XironExecutionContext,
    identity: &dyn OperationIdentityStrategy,
) -> anyhow::Result<()> {
    for (index, step) in plan.steps.iter_mut().enumerate() {
        attach_operation_idempotency_key(step, context, index, identity)?;
    }
    Ok(())
}

fn attach_operation_idempotency_key(
    operation: &mut PlannedOperation,
    context: &XironExecutionContext,
    step_index: usize,
    identity: &dyn OperationIdentityStrategy,
) -> anyhow::Result<()> {
    if !MUTATING_OPERATIONS.contains(&operation.request.kind) { return Ok(()); }
    let expected = identity.idempotency_key(context, step_index, operation)
        .with_context(|| format!("identity strategy '{}' could not derive step {} key", identity.id(), step_index))?;
    anyhow::ensure!(!expected.trim().is_empty(), "identity strategy '{}' returned an empty idempotency key", identity.id());
    anyhow::ensure!(expected.len() <= 512, "identity strategy '{}' returned an idempotency key longer than 512 bytes", identity.id());
    if let Some(supplied) = &operation.request.idempotency_key {
        anyhow::ensure!(supplied == &expected,
            "step {} supplies an idempotency key that does not match identity strategy '{}'",
            step_index, identity.id());
    } else {
        operation.request.idempotency_key = Some(expected);
    }
    Ok(())
}

/// Version 2 identity includes Xiron's delivery ID. Length-prefixed fields
/// avoid delimiter ambiguity without expanding every UTF-8 byte to hex.
pub fn stable_delivery_idempotency_key(
    logical_operation_id: &str,
    delivery_id: Option<&str>,
    step_index: usize,
    provider: &str,
    operation: OperationKind,
) -> String {
    let (delivery_marker, delivery) = match delivery_id {
        Some(value) => ("delivery", value),
        None => ("initial", ""),
    };
    format!(
        "xiron:v2:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        logical_operation_id.len(), logical_operation_id,
        delivery_marker, delivery.len(), delivery,
        step_index, provider.len(), provider, operation.as_str(),
    )
}

/// Compatibility helper for callers that need the initial-delivery identity.
pub fn stable_idempotency_key(
    logical_operation_id: &str,
    step_index: usize,
    provider: &str,
    operation: OperationKind,
) -> String {
    stable_delivery_idempotency_key(logical_operation_id, None, step_index, provider, operation)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BroRequest {
    schema_version: u32,
    action: String,
    #[serde(default)]
    plan: Option<ExecutionPlan>,
    #[serde(default)]
    operation: Option<PlannedOperation>,
    #[serde(default)]
    step_index: Option<usize>,
}

/// Transport-neutral representation of Xiron's ExecuteResponse.suspend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XironSuspendOutcome {
    pub correlation_key: String,
    pub wait_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expected_signal: String,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub deadline_unix_ms: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub payload_schema: String,
}

fn is_zero_i64(value: &i64) -> bool { *value == 0 }

impl XironSuspendOutcome {
    pub fn validate(&self) -> anyhow::Result<()> {
        match self.wait_type.as_str() {
            "signal" => anyhow::ensure!(!self.expected_signal.trim().is_empty(),
                "Xiron signal suspend requires expected_signal"),
            "timer" => anyhow::ensure!(self.deadline_unix_ms > 0,
                "Xiron timer suspend requires deadline_unix_ms > 0"),
            other => anyhow::bail!("unsupported Xiron suspend wait_type '{other}'"),
        }
        Ok(())
    }
}

/// Wire-compatible projection of Xiron Executor's ExecuteResponse. Typed Bro
/// failures are retained in memory and encoded into Xiron's string metadata map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XironExecutorResponse {
    pub result: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend: Option<XironSuspendOutcome>,
    #[serde(skip)]
    pub failure: Option<ExecutionFailure>,
}
impl XironExecutorResponse {
    fn success(result: Map<String, Value>) -> Self {
        Self { result, error: None, metadata: BTreeMap::new(), suspend: None, failure: None }
    }
    fn failure(message: String, failure: Option<ExecutionFailure>) -> Self {
        let mut metadata = BTreeMap::new();
        if let Some(details) = &failure {
            if let Ok(encoded) = serde_json::to_string(details) {
                metadata.insert("bro.execution_failure.v1".into(), encoded);
            }
        }
        Self { result: Map::new(), error: Some(message), metadata, suspend: None, failure }
    }
    pub fn is_success(&self) -> bool { self.error.is_none() }

    /// Construct a protocol-valid suspend response. Xiron requires suspend
    /// responses to have empty result and error fields.
    pub fn suspended(outcome: XironSuspendOutcome) -> anyhow::Result<Self> {
        outcome.validate()?;
        Ok(Self {
            result: Map::new(), error: None, metadata: BTreeMap::new(),
            suspend: Some(outcome), failure: None,
        })
    }

    /// Convert the typed failure metadata supplied by Bro back from the
    /// protocol's string-only metadata map.
    pub fn failure_from_metadata(&self) -> anyhow::Result<Option<ExecutionFailure>> {
        self.metadata.get("bro.execution_failure.v1")
            .map(|encoded| serde_json::from_str(encoded).context("invalid Bro execution failure metadata"))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, OperationRequest};
    use resource::ResourceDescriptor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RecordingEngine {
        execute_calls: AtomicUsize,
        status_calls: AtomicUsize,
        last_plan: std::sync::Mutex<Option<ExecutionPlan>>,
    }
    impl RecordingEngine {
        fn new() -> Self {
            Self { execute_calls: AtomicUsize::new(0), status_calls: AtomicUsize::new(0),
                last_plan: std::sync::Mutex::new(None) }
        }
    }
    impl ExecutionEngine for RecordingEngine {
        fn id(&self) -> &str { "test.replaceable-engine" }
        fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
            plan.validate()?;
            Ok(ExecutionPlanPreview {
                version: plan.version,
                steps: plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionPlanStepPreview {
                    step_index, provider: step.provider.clone(), operation: step.request.kind,
                    inputs: step.request.inputs.clone(), parameters: step.request.parameters.clone(),
                    idempotency_key: step.request.idempotency_key.clone(),
                }).collect(),
            })
        }
        fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
            self.execute_calls.fetch_add(1, Ordering::SeqCst);
            *self.last_plan.lock().unwrap() = Some(plan.clone());
            Ok(plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionStepResult {
                step_index, provider: step.provider.clone(), output: step.request.inputs.clone(),
                payloads: Vec::new(), metadata: None,
            }).collect())
        }
        fn operation_status(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderOperationStatus> {
            self.status_calls.fetch_add(1, Ordering::SeqCst);
            assert!(operation.request.idempotency_key.is_some());
            Ok(ProviderOperationStatus::Unknown)
        }
    }
    fn context(logical: &str, attempt: &str) -> XironExecutionContext {
        XironExecutionContext {
            execution_id: "exec-1".into(), correlation_id: "corr-1".into(),
            attempt_id: attempt.into(), logical_operation_id: logical.into(), delivery_id: None, resume: None, timeout_ms: Some(5_000),
        }
    }
    fn params(action: &str, plan: Option<ExecutionPlan>, operation: Option<PlannedOperation>) -> Value {
        let mut bro = json!({"schema_version":1,"action":action});
        if let Some(plan) = plan { bro["plan"] = serde_json::to_value(plan).unwrap(); }
        if let Some(operation) = operation { bro["operation"] = serde_json::to_value(operation).unwrap(); }
        json!({"bro":bro})
    }
    fn create_plan() -> ExecutionPlan {
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "objects".into(),
            request: OperationRequest::new(OperationKind::Write).with_inputs([
                ResourceDescriptor::new("bucket/item", "object", Some("s3://bucket/item"))
                    .unwrap().with_provider("objects")
            ]),
        });
        plan
    }
    #[test]
    fn initialize_negotiates_protocol_and_advertises_supported_features() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()))
            .with_host_capabilities(XironHostCapabilities {
                cancellation: true, suspend: true, max_concurrent_executions: 8,
            });
        let response = adapter.initialize(&XironInitializeRequest {
            protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(),
            metadata: BTreeMap::from([("host".into(), "xiron".into())]),
        }).unwrap();
        assert_eq!(response.protocol_version, XIRON_EXECUTOR_PROTOCOL_VERSION);
        assert!(response.features.contains(&"cancellation".to_string()));
        assert!(response.features.contains(&"suspend".to_string()));
        assert_eq!(response.metadata["bro.max_concurrent_executions"], "8");
        assert_eq!(response.metadata["host"], "xiron");
        assert_eq!(response.metadata["bro.adapter.schema_version"], "1");
        assert_eq!(response.metadata["bro.execution_engine"], "test.replaceable-engine");
        assert_eq!(response.metadata["bro.operation_identity"], "xiron.logical-delivery.v2");
    }

    #[test]
    fn initialize_rejects_json_or_unknown_protocol_versions() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()));
        for version in ["xiron/executor-v1-json", "xiron/executor-v2", ""] {
            assert!(adapter.initialize(&XironInitializeRequest {
                protocol_version: version.into(), metadata: BTreeMap::new(),
            }).is_err());
        }
    }


    #[test]
    fn default_adapter_does_not_claim_unimplemented_host_features() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()));
        let response = adapter.initialize(&XironInitializeRequest {
            protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(), metadata: BTreeMap::new(),
        }).unwrap();
        assert!(response.features.is_empty());
    }

    #[test]
    fn session_enforces_initialize_feature_negotiation_and_graceful_shutdown() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()))
            .with_host_capabilities(XironHostCapabilities {
                cancellation: true, suspend: false, max_concurrent_executions: 1,
            });
        let session = XironExecutorSession::new(adapter);
        assert!(!session.health().ready);
        let before_init = session.execute_request(
            XironExecutorRequestContext {
                execution_id: "exec".into(), correlation_id: "corr".into(),
                attempt_id: "attempt".into(), logical_operation_id: "logical".into(),
                timeout_ms: 0, resume: None,
            },
            &params("execute", Some(create_plan()), None), None,
        );
        assert!(!before_init.is_success());
        assert!(before_init.error.unwrap().contains("not initialized"));

        let request = XironInitializeRequest {
            protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(), metadata: BTreeMap::new(),
        };
        let response = session.initialize(&request).unwrap();
        assert_eq!(response.features, vec!["cancellation"]);
        assert_eq!(session.initialize(&request).unwrap(), response);
        assert!(session.health().ready);

        let cancelled = session.execute_request(
            XironExecutorRequestContext {
                execution_id: "exec".into(), correlation_id: "corr".into(),
                attempt_id: "attempt".into(), logical_operation_id: "logical".into(),
                timeout_ms: 0, resume: None,
            },
            &params("execute", Some(create_plan()), None),
            Some(CancellationToken::new()),
        );
        assert!(cancelled.is_success(), "{:?}", cancelled.error);

        let suspend = session.suspended(XironSuspendOutcome {
            correlation_key: "wait-1".into(), wait_type: "signal".into(),
            expected_signal: "approval".into(), deadline_unix_ms: 0, payload_schema: String::new(),
        });
        assert!(suspend.is_err());
        let shutdown = session.shutdown();
        assert!(!shutdown.draining);
        assert_eq!(shutdown.active_executions, 0);
        assert!(!session.health().ready);
        assert!(session.wait_for_drain(std::time::Duration::from_millis(1)));
        let after_shutdown = session.execute_request(
            XironExecutorRequestContext {
                execution_id: "exec".into(), correlation_id: "corr".into(),
                attempt_id: "attempt".into(), logical_operation_id: "logical".into(),
                timeout_ms: 0, resume: None,
            },
            &params("execute", Some(create_plan()), None), None,
        );
        assert!(!after_shutdown.is_success());
        assert!(after_shutdown.error.unwrap().contains("shutting down"));
    }

    #[test]
    fn session_requires_explicit_suspend_negotiation() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()))
            .with_host_capabilities(XironHostCapabilities { suspend: true, ..Default::default() });
        let session = XironExecutorSession::new(adapter);
        session.initialize(&XironInitializeRequest {
            protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(), metadata: BTreeMap::new(),
        }).unwrap();
        assert!(session.suspended(XironSuspendOutcome {
            correlation_key: "wait-1".into(), wait_type: "timer".into(),
            expected_signal: String::new(), deadline_unix_ms: 1, payload_schema: String::new(),
        }).is_ok());
    }

    #[test]
    fn resume_context_requires_consistent_delivery_and_protocol_valid_payload() {
        let mut context = context("logical", "attempt");
        context.delivery_id = Some("delivery-a".into());
        context.resume = Some(XironResumeContext {
            delivery_id: "delivery-b".into(),
            cause: "signal".into(),
            signal_name: "approved".into(),
            payload: BTreeMap::new(),
        });
        assert!(context.validate().is_err());

        context.resume = Some(XironResumeContext {
            delivery_id: "delivery-a".into(),
            cause: "timer".into(),
            signal_name: String::new(),
            payload: BTreeMap::from([("unexpected".into(), json!(true))]),
        });
        assert!(context.validate().is_err());
    }

    #[test]
    fn maps_native_xiron_execute_and_resume_context_without_sdk_dependency() {
        let initial = XironExecutionContext::try_from(XironExecutorRequestContext {
            execution_id: "exec-native".into(), correlation_id: "corr-native".into(),
            attempt_id: "attempt-1".into(), logical_operation_id: "logical-native".into(),
            timeout_ms: 0, resume: None,
        }).unwrap();
        assert_eq!(initial.timeout_ms, None);
        assert_eq!(initial.delivery_id, None);
        assert!(initial.resume.is_none());

        let resumed = XironExecutionContext::try_from(XironExecutorRequestContext {
            execution_id: "exec-native".into(), correlation_id: "corr-native".into(),
            attempt_id: "attempt-2".into(), logical_operation_id: "logical-native".into(),
            timeout_ms: 2500,
            resume: Some(XironResumeRequest {
                cause: "signal".into(), signal_name: "approval".into(),
                delivery_id: "delivery-17".into(),
                payload: BTreeMap::from([("approved".into(), json!(true)), ("reviewer".into(), json!("ops"))]),
            }),
        }).unwrap();
        assert_eq!(resumed.timeout_ms, Some(2500));
        assert_eq!(resumed.delivery_id.as_deref(), Some("delivery-17"));
        assert_eq!(resumed.resume.as_ref().unwrap().signal_name, "approval");
        assert_eq!(resumed.resume.as_ref().unwrap().payload["approved"], json!(true));
        assert_eq!(resumed.resume.as_ref().unwrap().payload["reviewer"], json!("ops"));
        assert_eq!(resumed.logical_operation_id, initial.logical_operation_id);
    }

    #[test]
    fn execute_request_converts_native_context_and_derives_delivery_scoped_key() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::new(engine.clone());
        let request = XironExecutorRequestContext {
            execution_id: "exec-native".into(),
            correlation_id: "corr-native".into(),
            attempt_id: "attempt-native".into(),
            logical_operation_id: "logical-native".into(),
            timeout_ms: 5000,
            resume: Some(XironResumeRequest {
                cause: "signal".into(),
                signal_name: "approval".into(),
                delivery_id: "delivery-native".into(),
                payload: BTreeMap::from([("approved".into(), json!(true))]),
            }),
        };
        let response = adapter.execute_request(
            request,
            &params("execute", Some(create_plan()), None),
            None,
        );
        assert!(response.is_success(), "{:?}", response.error);
        let plan = engine.last_plan.lock().unwrap().clone().unwrap();
        let key = plan.steps[0].request.idempotency_key.as_deref().unwrap();
        assert!(key.contains("logical-native"));
        assert!(key.contains("delivery-native"));
    }

    #[test]
    fn rejects_invalid_native_xiron_resume_metadata() {
        let mut request = XironExecutorRequestContext {
            execution_id: "exec".into(), correlation_id: "corr".into(),
            attempt_id: "attempt".into(), logical_operation_id: "logical".into(),
            timeout_ms: -1, resume: None,
        };
        assert!(XironExecutionContext::try_from(request.clone()).is_err());
        request.timeout_ms = 100;
        request.resume = Some(XironResumeRequest {
            cause: "unknown".into(), signal_name: String::new(), delivery_id: "delivery".into(),
            payload: BTreeMap::new(),
        });
        assert!(XironExecutionContext::try_from(request.clone()).is_err());
        request.resume = Some(XironResumeRequest {
            cause: "signal".into(), signal_name: "approval".into(), delivery_id: String::new(),
            payload: BTreeMap::new(),
        });
        assert!(XironExecutionContext::try_from(request).is_err());
    }

    #[test]
    fn resume_payload_is_preserved_as_protocol_values() {
        let context = XironExecutionContext::try_from(XironExecutorRequestContext {
            execution_id: "exec".into(), correlation_id: "corr".into(),
            attempt_id: "attempt".into(), logical_operation_id: "logical".into(),
            timeout_ms: 0,
            resume: Some(XironResumeRequest {
                cause: "signal".into(), signal_name: "approval".into(),
                delivery_id: "delivery-1".into(),
                payload: BTreeMap::from([
                    ("approved".into(), json!(true)),
                    ("comment".into(), json!("ready")),
                    ("score".into(), json!(0.95)),
                    ("tags".into(), json!(["security", "release"])),
                ]),
            }),
        }).unwrap();
        let resume = context.resume.unwrap();
        assert_eq!(resume.payload["approved"], json!(true));
        assert_eq!(resume.payload["score"], json!(0.95));
        assert_eq!(resume.payload["tags"], json!(["security", "release"]));
    }

    #[test]
    fn suspend_response_matches_xiron_execute_response_shape() {
        let response = XironExecutorResponse::suspended(XironSuspendOutcome {
            correlation_key: "approval-1".into(), wait_type: "signal".into(),
            expected_signal: "approval".into(), deadline_unix_ms: 0,
            payload_schema: "approval.v1".into(),
        }).unwrap();
        let wire = serde_json::to_value(&response).unwrap();
        assert!(wire["result"].as_object().unwrap().is_empty());
        assert!(wire.get("error").is_none());
        assert_eq!(wire["suspend"]["waitType"], "signal");
        assert_eq!(wire["suspend"]["expectedSignal"], "approval");
        assert_eq!(wire["suspend"]["payloadSchema"], "approval.v1");
    }

    #[test]
    fn invalid_suspend_outcomes_are_rejected() {
        for outcome in [
            XironSuspendOutcome {
                correlation_key: String::new(), wait_type: "signal".into(),
                expected_signal: String::new(), deadline_unix_ms: 0, payload_schema: String::new(),
            },
            XironSuspendOutcome {
                correlation_key: String::new(), wait_type: "timer".into(),
                expected_signal: String::new(), deadline_unix_ms: 0, payload_schema: String::new(),
            },
            XironSuspendOutcome {
                correlation_key: String::new(), wait_type: "other".into(),
                expected_signal: String::new(), deadline_unix_ms: 10, payload_schema: String::new(),
            },
        ] {
            assert!(XironExecutorResponse::suspended(outcome).is_err());
        }
    }

    #[test]
    fn typed_failures_serialize_using_xiron_execute_response_metadata() {
        let failure = ExecutionFailure::new(
            execution::ExecutionFailureKind::ProviderExecution,
            execution::RetryDisposition::ReconcileBeforeRetry,
            Some(0), Some("objects".into()), 0,
            "provider outcome uncertain", Some("connection closed".into()),
        );
        let response = XironExecutorResponse::failure("provider outcome uncertain".into(), Some(failure.clone()));
        let wire = serde_json::to_value(&response).unwrap();
        assert!(wire.get("failure").is_none());
        assert_eq!(wire["error"], "provider outcome uncertain");
        assert!(wire["metadata"]["bro.execution_failure.v1"].is_string());
        assert_eq!(response.failure_from_metadata().unwrap(), Some(failure));
    }

    #[test]
    fn retries_reuse_logical_operation_key() {
        let key = stable_idempotency_key("logical-42", 0, "objects", OperationKind::Write);
        assert_eq!(key, stable_idempotency_key("logical-42", 0, "objects", OperationKind::Write));
        assert_ne!(key, stable_idempotency_key("logical-43", 0, "objects", OperationKind::Write));
        let delivery_a = stable_delivery_idempotency_key("logical-42", Some("delivery-a"), 0, "objects", OperationKind::Write);
        let delivery_b = stable_delivery_idempotency_key("logical-42", Some("delivery-b"), 0, "objects", OperationKind::Write);
        assert_eq!(delivery_a, stable_delivery_idempotency_key("logical-42", Some("delivery-a"), 0, "objects", OperationKind::Write));
        assert_ne!(delivery_a, delivery_b);
        assert_ne!(delivery_a, key);
    }
    #[test]
    fn execute_attaches_stable_keys_and_uses_injected_engine() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::new(engine.clone());
        let response = adapter.execute(&context("logical-42", "attempt-1"),
            &params("execute", Some(create_plan()), None));
        assert!(response.is_success(), "{:?}", response.error);
        assert_eq!(engine.execute_calls.load(Ordering::SeqCst), 1);
        let plan = engine.last_plan.lock().unwrap().clone().unwrap();
        let expected = stable_idempotency_key("logical-42", 0, "objects", OperationKind::Write);
        assert_eq!(plan.steps[0].request.idempotency_key.as_deref(), Some(expected.as_str()));
        assert_eq!(response.result["engine"], "test.replaceable-engine");
    }
    #[test]
    fn status_uses_same_key_without_replaying() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::new(engine.clone());
        let operation = create_plan().steps.remove(0);
        let response = adapter.execute(&context("logical-42", "attempt-2"),
            &params("operation_status", None, Some(operation)));
        assert!(response.is_success(), "{:?}", response.error);
        assert_eq!(engine.status_calls.load(Ordering::SeqCst), 1);
        assert_eq!(engine.execute_calls.load(Ordering::SeqCst), 0);
        assert_eq!(response.result["status"]["status"], "unknown");
    }
    #[test]
    fn resumed_delivery_gets_distinct_key_while_retry_of_delivery_reuses_it() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::new(engine.clone());
        let plan = create_plan();
        let initial = adapter.execute(&context("logical-resume", "attempt-1"), &params("execute", Some(plan.clone()), None));
        assert!(initial.is_success(), "{:?}", initial.error);
        let initial_key = engine.last_plan.lock().unwrap().as_ref().unwrap().steps[0].request.idempotency_key.clone().unwrap();

        let mut resumed = context("logical-resume", "attempt-2");
        resumed.delivery_id = Some("delivery-approval-17".into());
        resumed.resume = Some(XironResumeContext {
            delivery_id: "delivery-approval-17".into(),
            cause: "signal".into(),
            signal_name: "approval".into(),
            payload: BTreeMap::new(),
        });
        let response = adapter.execute(&resumed, &params("execute", Some(plan.clone()), None));
        assert!(response.is_success(), "{:?}", response.error);
        let resumed_key = engine.last_plan.lock().unwrap().as_ref().unwrap().steps[0].request.idempotency_key.clone().unwrap();
        assert_ne!(initial_key, resumed_key);

        let mut retry = resumed.clone();
        retry.attempt_id = "attempt-3".into();
        let response = adapter.execute(&retry, &params("execute", Some(plan), None));
        assert!(response.is_success(), "{:?}", response.error);
        let retry_key = engine.last_plan.lock().unwrap().as_ref().unwrap().steps[0].request.idempotency_key.clone().unwrap();
        assert_eq!(resumed_key, retry_key);
    }

    #[test]
    fn rejects_attempt_scoped_or_conflicting_idempotency_keys() {
        let mut plan = create_plan();
        plan.steps[0].request.idempotency_key = Some("attempt-scoped-key".into());
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()));
        let response = adapter.execute(&context("logical-42", "attempt-1"),
            &params("execute", Some(plan), None));
        assert!(!response.is_success());
        assert!(response.error.unwrap().contains("does not match"));
    }
    #[test]
    fn rejects_missing_logical_operation_identity_before_engine_calls() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::new(engine.clone());
        let response = adapter.execute(&context("", "attempt-1"), &params("execute", Some(create_plan()), None));
        assert!(!response.is_success());
        assert_eq!(engine.execute_calls.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn read_only_operations_do_not_receive_mutation_keys() {
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "objects".into(), request: OperationRequest::new(OperationKind::Read) });
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()));
        let response = adapter.execute(&context("logical-42", "attempt-1"), &params("preview", Some(plan), None));
        assert!(response.is_success(), "{:?}", response.error);
        assert!(response.result["preview"]["steps"][0]["idempotency_key"].is_null());
    }
    #[test]
    fn built_in_provider_engine_commits_and_reconciles_with_the_same_xiron_key() {
        use execution::ProviderExecutionEngine;
        use provider::memory::MemoryProvider;

        let memory = Arc::new(MemoryProvider::new());
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(memory.clone()).unwrap();
        let adapter = XironExecutorAdapter::new(Arc::new(engine));
        let resource = ResourceDescriptor::new("xiron/managed-item", "record", Some("memory://xiron/managed-item"))
            .unwrap();
        let operation = PlannedOperation {
            provider: "memory".into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(resource).unwrap()),
        };
        let mut plan = ExecutionPlan::new();
        plan.push(operation.clone());

        let executed = adapter.execute(&context("xiron-logical-op-9", "attempt-1"),
            &params("execute", Some(plan), None));
        assert!(executed.is_success(), "{:?}", executed.error);
        assert_eq!(memory.len().unwrap(), 1);

        let reconciled = adapter.execute(&context("xiron-logical-op-9", "attempt-2"),
            &params("operation_status", None, Some(operation)));
        assert!(reconciled.is_success(), "{:?}", reconciled.error);
        assert_eq!(reconciled.result["status"]["status"], "committed");
        assert_eq!(memory.len().unwrap(), 1);
    }

    struct PrefixIdentity(&'static str);
    impl OperationIdentityStrategy for PrefixIdentity {
        fn id(&self) -> &str { self.0 }
        fn idempotency_key(&self, context: &XironExecutionContext, step_index: usize, operation: &PlannedOperation) -> anyhow::Result<String> {
            Ok(format!("{}:{}:{}:{}:{}", self.0, context.logical_operation_id, context.delivery_id.as_deref().unwrap_or("initial"), step_index, operation.provider))
        }
    }

    #[test]
    fn custom_identity_strategy_is_used_for_execution_and_reconciliation() {
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::with_identity_strategy(engine.clone(), Arc::new(PrefixIdentity("host.identity.v2")));
        assert_eq!(adapter.identity_strategy_id(), "host.identity.v2");
        let executed = adapter.execute(&context("logical-42", "attempt-1"), &params("execute", Some(create_plan()), None));
        assert!(executed.is_success(), "{:?}", executed.error);
        let plan = engine.last_plan.lock().unwrap().clone().unwrap();
        assert_eq!(plan.steps[0].request.idempotency_key.as_deref(), Some("host.identity.v2:logical-42:initial:0:objects"));
        let operation = create_plan().steps.remove(0);
        let status = adapter.execute(&context("logical-42", "attempt-2"), &params("operation_status", None, Some(operation)));
        assert!(status.is_success(), "{:?}", status.error);
        assert_eq!(engine.status_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn invalid_identity_strategy_is_rejected_before_engine_execution() {
        struct InvalidIdentity;
        impl OperationIdentityStrategy for InvalidIdentity {
            fn id(&self) -> &str { "invalid" }
            fn idempotency_key(&self, _: &XironExecutionContext, _: usize, _: &PlannedOperation) -> anyhow::Result<String> { Ok(" ".into()) }
        }
        let engine = Arc::new(RecordingEngine::new());
        let adapter = XironExecutorAdapter::with_identity_strategy(engine.clone(), Arc::new(InvalidIdentity));
        let response = adapter.execute(&context("logical-42", "attempt-1"), &params("execute", Some(create_plan()), None));
        assert!(!response.is_success());
        assert!(response.error.unwrap().contains("empty idempotency key"));
        assert_eq!(engine.execute_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn rejects_unknown_actions_and_schema_versions() {
        let adapter = XironExecutorAdapter::new(Arc::new(RecordingEngine::new()));
        let unknown = adapter.execute(&context("logical-42", "attempt-1"),
            &json!({"bro":{"schema_version":1,"action":"delete_everything"}}));
        assert!(!unknown.is_success());
        let future = adapter.execute(&context("logical-42", "attempt-1"),
            &json!({"bro":{"schema_version":99,"action":"preview","plan":create_plan()}}));
        assert!(!future.is_success());
    }
}
