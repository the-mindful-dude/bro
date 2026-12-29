//! Reusable conformance checks for resource-provider implementations.
//!
//! A suite runs against an isolated provider instance. Cases are ordered so
//! later operations can consume resources created by earlier cases. Every
//! advertised capability must be represented by at least one case.

use super::{
    execute_plan, ExecutionPlan, ExecutionStepResult, OperationKind, OperationRequest,
    PlannedOperation, ProviderCapabilities, ResourceProvider,
};
use anyhow::{Context, bail};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The minimum stable identity expected from one returned resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedResource {
    pub id: String,
    pub kind: String,
}

impl ExpectedResource {
    pub fn new(id: impl Into<String>, kind: impl Into<String>) -> Self {
        Self { id: id.into(), kind: kind.into() }
    }
}

/// One ordered operation used to exercise a provider's public contract.
#[derive(Debug, Clone)]
pub struct ProviderConformanceCase {
    pub name: String,
    pub request: OperationRequest,
    /// When present, output identities and kinds must match exactly in order.
    pub expected_resources: Option<Vec<ExpectedResource>>,
}

impl ProviderConformanceCase {
    pub fn new(name: impl Into<String>, request: OperationRequest) -> Self {
        Self { name: name.into(), request, expected_resources: None }
    }

    pub fn expect_resources(mut self, expected: Vec<ExpectedResource>) -> Self {
        self.expected_resources = Some(expected);
        self
    }
}

/// Results from a successful conformance run.
#[derive(Debug)]
pub struct ProviderConformanceReport {
    pub provider: String,
    pub covered_operations: BTreeSet<OperationKind>,
    pub results: Vec<ExecutionStepResult>,
}

/// Execute ordered contract cases against an isolated provider instance.
///
/// This deliberately performs real provider operations. Callers should pass a
/// fresh or disposable provider instance; the harness does not reset provider
/// state between cases. Each operation is preflighted and its result is checked
/// by the same registry validation path used in production execution.
pub fn run_provider_conformance(
    provider: Arc<dyn ResourceProvider>,
    cases: &[ProviderConformanceCase],
) -> anyhow::Result<ProviderConformanceReport> {
    let provider_id = provider.id().trim().to_owned();
    anyhow::ensure!(!provider_id.is_empty(), "provider identifier cannot be empty");
    anyhow::ensure!(!cases.is_empty(), "provider conformance suite must contain at least one case");

    let capabilities: ProviderCapabilities = provider.capabilities();
    let advertised = capabilities.operations().collect::<BTreeSet<_>>();
    let providers = HashMap::from([(provider_id.clone(), provider.clone())]);
    let mut names = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut results = Vec::with_capacity(cases.len());
    let mut payload_write_covered = false;

    for case in cases {
        anyhow::ensure!(!case.name.trim().is_empty(), "provider conformance case name cannot be empty");
        anyhow::ensure!(names.insert(case.name.as_str()), "duplicate provider conformance case '{}'", case.name);
        let operation = case.request.kind;
        if !case.request.payloads.is_empty() {
            anyhow::ensure!(operation == OperationKind::Write,
                "provider conformance case '{}' supplies content to a non-write operation", case.name);
            anyhow::ensure!(capabilities.supports_payload_write(),
                "provider '{}' does not advertise payload-write support required by conformance case '{}'",
                provider_id, case.name);
            payload_write_covered = true;
        }
        anyhow::ensure!(advertised.contains(&operation),
            "provider '{}' does not advertise '{}' required by conformance case '{}'",
            provider_id, operation.as_str(), case.name);
        let planned = PlannedOperation { provider: provider_id.clone(), request: case.request.clone() };
        // Exercise the same provider-specific validation contract before
        // registry execution, then execute_plan repeats it as full preflight.
        provider.validate(&planned).with_context(|| format!("provider '{}' rejected conformance case '{}'", provider_id, case.name))?;
        let mut plan = ExecutionPlan::new();
        plan.push(planned);
        let mut case_results = execute_plan(&plan, &providers)
            .with_context(|| format!("provider '{}' failed conformance case '{}'", provider_id, case.name))?;
        anyhow::ensure!(case_results.len() == 1,
            "provider '{}' returned {} results for conformance case '{}'", provider_id, case_results.len(), case.name);
        let result = case_results.pop().expect("one result was validated");
        if let Some(expected) = &case.expected_resources {
            let actual = result.output.iter().map(|resource| ExpectedResource::new(&resource.id, resource.kind.as_str())).collect::<Vec<_>>();
            anyhow::ensure!(actual == *expected,
                "provider '{}' returned unexpected resources for conformance case '{}': expected {:?}, received {:?}",
                provider_id, case.name, expected, actual);
        }
        covered.insert(operation);
        results.push(result);
    }

    let missing = advertised.difference(&covered).map(|operation| operation.as_str()).collect::<Vec<_>>();
    if !missing.is_empty() {
        bail!("provider '{}' advertises operations without conformance cases: {}", provider_id, missing.join(", "));
    }
    anyhow::ensure!(!capabilities.supports_payload_write() || payload_write_covered,
        "provider '{}' advertises payload-write support without a content-write conformance case", provider_id);
    Ok(ProviderConformanceReport { provider: provider_id, covered_operations: covered, results })
}


/// Outcome of an executable idempotency conformance check.
#[derive(Debug)]
pub struct ProviderIdempotencyReport {
    pub provider: String,
    pub operation: OperationKind,
    pub sequential_replays: usize,
    pub concurrent_replays: usize,
    pub conflicting_key_rejected: bool,
}

/// Exercise a provider's advertised idempotency guarantee with real mutations.
///
/// The primary request must contain a stable idempotency key. The harness
/// executes it twice, fans out concurrent retries, and optionally attempts to
/// reuse the same key with a different logical request. Providers must return
/// the original result for every replay and reject conflicting reuse. Pass a
/// disposable provider instance because the primary request is executed once.
pub fn run_provider_idempotency_conformance(
    provider: Arc<dyn ResourceProvider>,
    request: OperationRequest,
    conflicting_request: Option<OperationRequest>,
    concurrent_replays: usize,
) -> anyhow::Result<ProviderIdempotencyReport> {
    let provider_id = provider.id().trim().to_owned();
    anyhow::ensure!(!provider_id.is_empty(), "provider identifier cannot be empty");
    let key = request.idempotency_key.as_deref()
        .context("idempotency conformance request must include an idempotency key")?;
    anyhow::ensure!(!key.trim().is_empty(), "idempotency conformance key cannot be empty");
    anyhow::ensure!(provider.capabilities().supports_idempotency(request.kind),
        "provider '{}' does not advertise idempotency for '{}'",
        provider_id, request.kind.as_str());
    anyhow::ensure!(concurrent_replays > 0, "idempotency conformance requires at least one concurrent replay");

    if let Some(conflict) = &conflicting_request {
        anyhow::ensure!(conflict.idempotency_key.as_deref() == Some(key),
            "conflicting conformance request must reuse the primary idempotency key");
        let mut expected = request.clone();
        expected.idempotency_key = None;
        let mut actual = conflict.clone();
        actual.idempotency_key = None;
        anyhow::ensure!(expected != actual,
            "conflicting conformance request must differ from the primary logical request");
    }

    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation { provider: provider_id.clone(), request: request.clone() });
    let providers = HashMap::from([(provider_id.clone(), provider.clone())]);
    let first = execute_plan(&plan, &providers)
        .context("provider failed initial idempotency conformance execution")?;
    let replay = execute_plan(&plan, &providers)
        .context("provider failed sequential idempotency replay")?;
    anyhow::ensure!(first == replay,
        "provider '{}' returned a different result for a repeated idempotency key", provider_id);

    let workers = (0..concurrent_replays).map(|_| {
        let provider = provider.clone();
        let plan = plan.clone();
        let provider_id = provider_id.clone();
        std::thread::spawn(move || {
            let providers = HashMap::from([(provider_id, provider)]);
            execute_plan(&plan, &providers)
        })
    }).collect::<Vec<_>>();
    for worker in workers {
        let result = worker.join()
            .map_err(|_| anyhow::anyhow!("provider idempotency conformance worker panicked"))??;
        anyhow::ensure!(result == first,
            "provider '{}' returned a different result during concurrent idempotency replay", provider_id);
    }

    let conflicting_key_rejected = if let Some(conflict) = conflicting_request {
        let mut conflict_plan = ExecutionPlan::new();
        conflict_plan.push(PlannedOperation { provider: provider_id.clone(), request: conflict });
        anyhow::ensure!(execute_plan(&conflict_plan, &providers).is_err(),
            "provider '{}' accepted an idempotency key reused for a different logical request", provider_id);
        true
    } else {
        false
    };

    Ok(ProviderIdempotencyReport {
        provider: provider_id,
        operation: request.kind,
        sequential_replays: 1,
        concurrent_replays,
        conflicting_key_rejected,
    })
}


/// Outcome of an executable provider fencing conformance check.
#[derive(Debug)]
pub struct ProviderFencingReport {
    pub provider: String,
    pub operation: OperationKind,
    pub scope: String,
    pub initial_token: u64,
    pub successor_token: u64,
    pub stale_token_rejected: bool,
}

/// Verify that a provider enforces monotonic fencing at its mutation boundary.
///
/// The request must be a real idempotent mutation with a stable key. The
/// harness executes generation N, reconciles the same logical operation under
/// generation N+1, then submits the old generation again. The final request
/// must be rejected even though its idempotency key already has a committed
/// result. Use a disposable provider instance.
pub fn run_provider_fencing_conformance(
    provider: Arc<dyn ResourceProvider>,
    request: OperationRequest,
    scope: impl Into<String>,
    initial_token: u64,
) -> anyhow::Result<ProviderFencingReport> {
    let provider_id = provider.id().trim().to_owned();
    let scope = scope.into();
    anyhow::ensure!(!provider_id.is_empty(), "provider identifier cannot be empty");
    anyhow::ensure!(!scope.trim().is_empty(), "fencing conformance scope cannot be empty");
    anyhow::ensure!(initial_token > 0 && initial_token < u64::MAX,
        "fencing conformance initial token must be positive and leave room for a successor");
    let capabilities = provider.capabilities();
    anyhow::ensure!(capabilities.supports_fencing(request.kind),
        "provider '{}' does not advertise fencing for '{}'",
        provider_id, request.kind.as_str());
    anyhow::ensure!(capabilities.supports_idempotency(request.kind),
        "provider '{}' must advertise idempotency for fencing conformance",
        provider_id);
    anyhow::ensure!(request.idempotency_key.as_deref().is_some_and(|key| !key.trim().is_empty()),
        "fencing conformance request must include a non-empty idempotency key");
    anyhow::ensure!(request.fencing.is_none(),
        "fencing conformance request must not already contain a fencing token");

    let successor_token = initial_token + 1;
    let execute = |token| -> anyhow::Result<Vec<ExecutionStepResult>> {
        let mut plan = ExecutionPlan::new();
        let mut fenced = request.clone();
        fenced.fencing = Some(super::FencingToken { scope: scope.clone(), token });
        plan.push(PlannedOperation { provider: provider_id.clone(), request: fenced });
        execute_plan(&plan, &HashMap::from([(provider_id.clone(), provider.clone())]))
    };
    let initial = execute(initial_token)
        .context("provider rejected initial fencing generation")?;
    let successor = execute(successor_token)
        .context("provider rejected successor fencing generation or logical replay")?;
    anyhow::ensure!(successor == initial,
        "provider '{}' changed the result while reconciling a fenced logical operation", provider_id);
    let stale = execute(initial_token);
    anyhow::ensure!(stale.is_err(),
        "provider '{}' accepted stale fencing generation {} after accepting {}",
        provider_id, initial_token, successor_token);

    Ok(ProviderFencingReport {
        provider: provider_id,
        operation: request.kind,
        scope,
        initial_token,
        successor_token,
        stale_token_rejected: true,
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    struct MinimalProvider;
    impl ResourceProvider for MinimalProvider {
        fn id(&self) -> &str { "minimal" }
        fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover]) }
        fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<crate::resource::ResourceDescriptor>> { Ok(vec![]) }
    }

    #[test]
    fn suite_requires_coverage_for_every_advertised_operation() {
        let provider: Arc<dyn ResourceProvider> = Arc::new(MinimalProvider);
        let cases = [ProviderConformanceCase::new("discover", OperationRequest::new(OperationKind::Discover))];
        let report = run_provider_conformance(provider, &cases).unwrap();
        assert_eq!(report.covered_operations, BTreeSet::from([OperationKind::Discover]));
    }

    #[test]
    fn suite_rejects_missing_capability_coverage() {
        struct TwoOperations;
        impl ResourceProvider for TwoOperations {
            fn id(&self) -> &str { "two" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover, OperationKind::Read]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<crate::resource::ResourceDescriptor>> { Ok(vec![]) }
        }
        let provider: Arc<dyn ResourceProvider> = Arc::new(TwoOperations);
        let cases = [ProviderConformanceCase::new("discover", OperationRequest::new(OperationKind::Discover))];
        let error = run_provider_conformance(provider, &cases).unwrap_err();
        assert!(format!("{error:#}").contains("without conformance cases: read"));
    }
}
