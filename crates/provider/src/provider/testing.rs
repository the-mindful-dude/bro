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
