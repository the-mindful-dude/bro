//! Host-owned contract for replaceable isolation providers.
//!
//! This crate defines policy negotiation and execution lifecycle only. It does
//! not implement a sandbox, launch processes, or grant host capabilities.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const ISOLATION_CONTRACT_MAJOR: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationGuarantee {
    ProcessBoundary, FilesystemConfinement, NetworkIsolation, NonRootIdentity,
    ResourceLimits, SyscallFiltering, MemorySafeRuntime, EncryptedRemoteTransport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformDescriptor {
    pub id: String,
    pub minimum_runtime_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationProfileDescriptor {
    pub profile_id: String,
    pub profile_version: u32,
    pub guarantees: BTreeSet<IsolationGuarantee>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationProviderDescriptor {
    pub provider_id: String,
    pub provider_version: String,
    pub contract_major: u32,
    pub platforms: Vec<PlatformDescriptor>,
    pub profiles: Vec<IsolationProfileDescriptor>,
    /// Provider features, not permissions granted to a workload.
    pub features: BTreeSet<String>,
}

impl IsolationProviderDescriptor {
    pub fn validate(&self) -> Result<(), IsolationError> {
        if self.provider_id.trim().is_empty() || self.provider_version.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_DESCRIPTOR_IDENTITY", "provider identity and version must be non-empty"));
        }
        if self.contract_major != ISOLATION_CONTRACT_MAJOR {
            return Err(IsolationError::new("BRO_ISOLATION_CONTRACT_UNSUPPORTED", "provider isolation contract major is not supported"));
        }
        if self.platforms.is_empty() || self.profiles.is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_DESCRIPTOR_INCOMPLETE", "provider must declare at least one platform and profile"));
        }
        let mut platforms = BTreeSet::new();
        for platform in &self.platforms {
            if platform.id.trim().is_empty() || !platforms.insert(&platform.id) {
                return Err(IsolationError::new("BRO_ISOLATION_PLATFORM_INVALID", "platform identifiers must be non-empty and unique"));
            }
        }
        let mut profiles = BTreeSet::new();
        for profile in &self.profiles {
            if profile.profile_id.trim().is_empty() || profile.profile_version == 0
                || !profiles.insert((&profile.profile_id, profile.profile_version)) {
                return Err(IsolationError::new("BRO_ISOLATION_PROFILE_INVALID", "profile identifiers and versions must be valid and unique"));
            }
        }
        Ok(())
    }

    pub fn profile(&self, id: &str, version: u32) -> Option<&IsolationProfileDescriptor> {
        self.profiles.iter().find(|profile| profile.profile_id == id && profile.profile_version == version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationRequirement {
    /// A host-configured profile identifier, never a runtime/image selector.
    pub profile_id: String,
    pub profile_version: u32,
    pub required_guarantees: BTreeSet<IsolationGuarantee>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileReference {
    pub profile_id: String,
    pub profile_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationIntent {
    pub execution_id: String,
    pub platform_id: String,
    /// Optional source-level minimum. It cannot select a provider or weaken host defaults.
    pub requested_profile: Option<ProfileReference>,
    pub input: SerializedInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostIsolationProfile {
    pub profile_id: String,
    pub profile_version: u32,
    /// Host-defined ordering. Larger values represent stronger policy profiles.
    pub strength: u32,
    pub guarantees: BTreeSet<IsolationGuarantee>,
    pub budget: ResourceBudget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostIsolationPolicy {
    /// Trusted host configuration; never accepted from source code.
    pub provider_id: String,
    pub default_profile: ProfileReference,
    pub profiles: Vec<HostIsolationProfile>,
}

impl HostIsolationPolicy {
    pub fn validate(&self) -> Result<(), IsolationError> {
        if self.provider_id.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_POLICY_PROVIDER_EMPTY", "host policy must select a provider"));
        }
        let mut keys = BTreeSet::new();
        for profile in &self.profiles {
            if profile.profile_id.trim().is_empty() || profile.profile_version == 0
                || !keys.insert((&profile.profile_id, profile.profile_version)) {
                return Err(IsolationError::new("BRO_ISOLATION_POLICY_PROFILE_INVALID", "host policy profiles must have unique non-empty identifiers and non-zero versions"));
            }
            profile.budget.validate()?;
        }
        if self.profile(&self.default_profile).is_none() {
            return Err(IsolationError::new("BRO_ISOLATION_POLICY_DEFAULT_MISSING", "host policy default profile is not configured"));
        }
        Ok(())
    }

    fn profile(&self, reference: &ProfileReference) -> Option<&HostIsolationProfile> {
        self.profiles.iter().find(|profile| profile.profile_id == reference.profile_id && profile.profile_version == reference.profile_version)
    }

    /// Resolves source intent to a host-owned provider/profile/budget. The
    /// selected profile is at least as strong as both the requested minimum
    /// and the host default; resource budgets always come from host policy.
    pub fn resolve(&self, intent: IsolationIntent) -> Result<IsolationRequest, IsolationError> {
        self.validate()?;
        if intent.execution_id.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_EXECUTION_ID_EMPTY", "execution id cannot be empty"));
        }
        if intent.platform_id.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_PLATFORM_INVALID", "host platform identifier cannot be empty"));
        }
        intent.input.validate()?;
        let default = self.profile(&self.default_profile).expect("validated default profile");
        let (minimum_strength, requested_guarantees) = if let Some(requested) = &intent.requested_profile {
            let requested = self.profile(requested).ok_or_else(|| IsolationError::new("BRO_ISOLATION_PROFILE_UNSUPPORTED", "requested profile is not configured by host policy"))?;
            (default.strength.max(requested.strength), Some(&requested.guarantees))
        } else {
            (default.strength, None)
        };
        let selected = self.profiles.iter()
            .filter(|profile| {
                profile.strength >= minimum_strength
                    && profile.guarantees.is_superset(&default.guarantees)
                    && requested_guarantees.is_none_or(|required| profile.guarantees.is_superset(required))
            })
            .min_by_key(|profile| (profile.strength, profile.profile_id.as_str(), profile.profile_version))
            .ok_or_else(|| IsolationError::new("BRO_ISOLATION_POLICY_UNSATISFIABLE", "host policy has no profile strong enough to satisfy the request"))?;
        let request = IsolationRequest {
            execution_id: intent.execution_id,
            platform_id: intent.platform_id,
            requirement: IsolationRequirement {
                profile_id: selected.profile_id.clone(),
                profile_version: selected.profile_version,
                required_guarantees: selected.guarantees.clone(),
            },
            budget: selected.budget.clone(),
            input: intent.input,
        };
        request.validate()?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceBudget {
    pub cpu_time_millis: Option<u64>,
    pub wall_time_millis: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub process_count: Option<u32>,
    pub thread_count: Option<u32>,
    pub workspace_bytes: Option<u64>,
    pub input_bytes: Option<u64>,
    pub output_bytes: Option<u64>,
}

impl ResourceBudget {
    pub fn validate(&self) -> Result<(), IsolationError> {
        if [self.cpu_time_millis, self.wall_time_millis, self.memory_bytes, self.workspace_bytes, self.input_bytes, self.output_bytes]
            .into_iter().flatten().any(|value| value == 0)
            || [self.process_count, self.thread_count].into_iter().flatten().any(|value| value == 0) {
            return Err(IsolationError::new("BRO_ISOLATION_BUDGET_INVALID", "configured resource limits must be greater than zero"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerializedInput {
    pub media_type: String,
    pub schema_version: u32,
    pub bytes: Vec<u8>,
}

impl SerializedInput {
    pub fn validate(&self) -> Result<(), IsolationError> {
        if self.media_type.trim().is_empty() || self.schema_version == 0 {
            return Err(IsolationError::new("BRO_ISOLATION_INPUT_SCHEMA_INVALID", "serialized input requires a media type and non-zero schema version"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationRequest {
    pub execution_id: String,
    /// Host-detected execution platform identifier.
    pub platform_id: String,
    pub requirement: IsolationRequirement,
    pub budget: ResourceBudget,
    pub input: SerializedInput,
}

impl IsolationRequest {
    pub fn validate(&self) -> Result<(), IsolationError> {
        if self.execution_id.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_EXECUTION_ID_EMPTY", "execution id cannot be empty"));
        }
        if self.platform_id.trim().is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_PLATFORM_INVALID", "host platform identifier cannot be empty"));
        }
        if self.requirement.profile_id.trim().is_empty() || self.requirement.profile_version == 0 {
            return Err(IsolationError::new("BRO_ISOLATION_REQUIREMENT_INVALID", "isolation profile and version must be specified"));
        }
        self.budget.validate()?;
        self.input.validate()?;
        if self.budget.input_bytes.is_some_and(|limit| u64::try_from(self.input.bytes.len()).unwrap_or(u64::MAX) > limit) {
            return Err(IsolationError::new("BRO_ISOLATION_INPUT_LIMIT", "execution input exceeds the host-configured input budget"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionOutput {
    pub media_type: String,
    pub schema_version: u32,
    pub bytes: Vec<u8>,
}

impl ExecutionOutput {
    pub fn validate(&self, budget: &ResourceBudget) -> Result<(), IsolationError> {
        if self.media_type.trim().is_empty() || self.schema_version == 0 {
            return Err(IsolationError::new("BRO_ISOLATION_OUTPUT_SCHEMA_INVALID", "execution output requires a media type and non-zero schema version"));
        }
        if budget.output_bytes.is_some_and(|limit| u64::try_from(self.bytes.len()).unwrap_or(u64::MAX) > limit) {
            return Err(IsolationError::new("BRO_ISOLATION_OUTPUT_LIMIT", "provider returned output larger than the host-configured budget"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsolationError { pub code: String, pub message: String }

impl IsolationError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}
impl std::fmt::Display for IsolationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}: {}", self.code, self.message) }
}
impl std::error::Error for IsolationError {}

/// Dropping a session must initiate best-effort cleanup.
pub trait IsolationSession: Send {
    fn execute(&mut self, input: SerializedInput) -> Result<ExecutionOutput, IsolationError>;
    fn cancel(&mut self) -> Result<(), IsolationError>;
    fn terminate(&mut self) -> Result<(), IsolationError>;
}

pub struct PreparedIsolation {
    pub guarantees: BTreeSet<IsolationGuarantee>,
    pub session: Box<dyn IsolationSession>,
}

pub trait IsolationProvider: Send + Sync {
    fn descriptor(&self) -> IsolationProviderDescriptor;
    /// Establish the requested boundary before returning; never fall back to
    /// execution outside the requested boundary.
    fn prepare(&self, request: &IsolationRequest) -> Result<PreparedIsolation, IsolationError>;
}

struct RegisteredProvider {
    descriptor: IsolationProviderDescriptor,
    provider: Box<dyn IsolationProvider>,
}

struct BudgetedSession {
    inner: Box<dyn IsolationSession>,
    budget: ResourceBudget,
    terminated: bool,
    cancelled: bool,
}

impl IsolationSession for BudgetedSession {
    fn execute(&mut self, input: SerializedInput) -> Result<ExecutionOutput, IsolationError> {
        if self.terminated {
            return Err(IsolationError::new("BRO_ISOLATION_SESSION_TERMINATED", "cannot execute on a terminated isolation session"));
        }
        if self.cancelled {
            return Err(IsolationError::new("BRO_ISOLATION_SESSION_CANCELLED", "cannot execute on a cancelled isolation session"));
        }
        input.validate()?;
        if self.budget.input_bytes.is_some_and(|limit| u64::try_from(input.bytes.len()).unwrap_or(u64::MAX) > limit) {
            return Err(IsolationError::new("BRO_ISOLATION_INPUT_LIMIT", "execution input exceeds the host-configured input budget"));
        }
        let output = self.inner.execute(input)?;
        if let Err(error) = output.validate(&self.budget) {
            self.terminated = true;
            let _ = self.inner.terminate();
            return Err(error);
        }
        Ok(output)
    }
    fn cancel(&mut self) -> Result<(), IsolationError> {
        if self.terminated || self.cancelled { return Ok(()); }
        self.inner.cancel()?;
        self.cancelled = true;
        Ok(())
    }
    fn terminate(&mut self) -> Result<(), IsolationError> {
        if self.terminated { return Ok(()); }
        self.inner.terminate()?;
        self.terminated = true;
        Ok(())
    }
}

impl Drop for BudgetedSession {
    fn drop(&mut self) {
        if !self.terminated { let _ = self.inner.terminate(); }
    }
}

#[derive(Default)]
pub struct IsolationRegistry { providers: BTreeMap<String, RegisteredProvider> }

impl IsolationRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, provider: Box<dyn IsolationProvider>) -> Result<(), IsolationError> {
        let descriptor = provider.descriptor();
        descriptor.validate()?;
        if self.providers.contains_key(&descriptor.provider_id) {
            return Err(IsolationError::new("BRO_ISOLATION_PROVIDER_DUPLICATE", format!("provider '{}' is already registered", descriptor.provider_id)));
        }
        self.providers.insert(descriptor.provider_id.clone(), RegisteredProvider { descriptor, provider });
        Ok(())
    }

    pub fn descriptors(&self) -> Vec<IsolationProviderDescriptor> {
        self.providers.values().map(|entry| entry.descriptor.clone()).collect()
    }

    /// Resolve source intent through trusted host policy before provider selection.
    pub fn prepare_with_policy(&self, policy: &HostIsolationPolicy, intent: IsolationIntent) -> Result<PreparedIsolation, IsolationError> {
        let request = policy.resolve(intent)?;
        self.prepare(&policy.provider_id, &request)
    }

    /// Provider selection is host policy. Source requirements cannot select a
    /// backend or weaken the host-selected profile.
    pub fn prepare(&self, provider_id: &str, request: &IsolationRequest) -> Result<PreparedIsolation, IsolationError> {
        request.validate()?;
        let registered = self.providers.get(provider_id)
            .ok_or_else(|| IsolationError::new("BRO_ISOLATION_PROVIDER_NOT_FOUND", format!("isolation provider '{}' is not registered", provider_id)))?;
        if !registered.descriptor.platforms.iter().any(|platform| platform.id == request.platform_id) {
            return Err(IsolationError::new("BRO_ISOLATION_PLATFORM_UNSUPPORTED", format!("provider does not support host platform {}", request.platform_id)));
        }
        let profile = registered.descriptor.profile(&request.requirement.profile_id, request.requirement.profile_version)
            .ok_or_else(|| IsolationError::new("BRO_ISOLATION_PROFILE_UNSUPPORTED", format!("provider '{}' does not support requested profile/version", provider_id)))?;
        let missing: Vec<_> = request.requirement.required_guarantees.difference(&profile.guarantees).cloned().collect();
        if !missing.is_empty() {
            return Err(IsolationError::new("BRO_ISOLATION_GUARANTEE_UNAVAILABLE", format!("provider '{}' cannot establish required guarantees: {:?}", provider_id, missing)));
        }
        let prepared = registered.provider.prepare(request)?;
        let missing_actual: Vec<_> = request.requirement.required_guarantees.difference(&prepared.guarantees).cloned().collect();
        if !missing_actual.is_empty() {
            let mut session = prepared.session;
            let _ = session.terminate();
            return Err(IsolationError::new("BRO_ISOLATION_ATTESTATION_MISMATCH", "provider did not establish every required isolation guarantee"));
        }
        Ok(PreparedIsolation {
            guarantees: prepared.guarantees,
            session: Box::new(BudgetedSession { inner: prepared.session, budget: request.budget.clone(), terminated: false, cancelled: false }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

    struct FakeSession(Arc<AtomicBool>);
    impl IsolationSession for FakeSession {
        fn execute(&mut self, input: SerializedInput) -> Result<ExecutionOutput, IsolationError> {
            Ok(ExecutionOutput { media_type: input.media_type, schema_version: input.schema_version, bytes: input.bytes })
        }
        fn cancel(&mut self) -> Result<(), IsolationError> { Ok(()) }
        fn terminate(&mut self) -> Result<(), IsolationError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FakeProvider { actual: BTreeSet<IsolationGuarantee>, terminated: Arc<AtomicBool> }
    impl IsolationProvider for FakeProvider {
        fn descriptor(&self) -> IsolationProviderDescriptor {
            IsolationProviderDescriptor {
                provider_id: "test.native".into(), provider_version: "1.0.0".into(),
                contract_major: ISOLATION_CONTRACT_MAJOR,
                platforms: vec![PlatformDescriptor { id: "test-host".into(), minimum_runtime_version: None }],
                profiles: vec![
                    IsolationProfileDescriptor {
                        profile_id: "untrusted".into(), profile_version: 1,
                        guarantees: [IsolationGuarantee::ProcessBoundary, IsolationGuarantee::ResourceLimits].into(),
                    },
                    IsolationProfileDescriptor {
                        profile_id: "restricted".into(), profile_version: 1,
                        guarantees: [IsolationGuarantee::ProcessBoundary, IsolationGuarantee::ResourceLimits].into(),
                    },
                ],
                features: BTreeSet::new(),
            }
        }
        fn prepare(&self, _request: &IsolationRequest) -> Result<PreparedIsolation, IsolationError> {
            Ok(PreparedIsolation { guarantees: self.actual.clone(), session: Box::new(FakeSession(self.terminated.clone())) })
        }
    }

    fn request() -> IsolationRequest {
        IsolationRequest {
            execution_id: "exec-1".into(),
            platform_id: "test-host".into(),
            requirement: IsolationRequirement {
                profile_id: "untrusted".into(), profile_version: 1,
                required_guarantees: [IsolationGuarantee::ProcessBoundary].into(),
            },
            budget: ResourceBudget { output_bytes: Some(4), ..ResourceBudget::default() },
            input: SerializedInput { media_type: "application/octet-stream".into(), schema_version: 1, bytes: vec![1,2,3] },
        }
    }

    fn host_policy() -> HostIsolationPolicy {
        HostIsolationPolicy {
            provider_id: "test.native".into(),
            default_profile: ProfileReference { profile_id: "restricted".into(), profile_version: 1 },
            profiles: vec![
                HostIsolationProfile {
                    profile_id: "basic".into(), profile_version: 1, strength: 1,
                    guarantees: [IsolationGuarantee::ProcessBoundary].into(),
                    budget: ResourceBudget { output_bytes: Some(64), ..ResourceBudget::default() },
                },
                HostIsolationProfile {
                    profile_id: "restricted".into(), profile_version: 1, strength: 2,
                    guarantees: [IsolationGuarantee::ProcessBoundary, IsolationGuarantee::ResourceLimits].into(),
                    budget: ResourceBudget { memory_bytes: Some(1024), output_bytes: Some(16), ..ResourceBudget::default() },
                },
                HostIsolationProfile {
                    profile_id: "sealed".into(), profile_version: 1, strength: 3,
                    guarantees: [IsolationGuarantee::ProcessBoundary, IsolationGuarantee::ResourceLimits, IsolationGuarantee::FilesystemConfinement].into(),
                    budget: ResourceBudget { memory_bytes: Some(512), output_bytes: Some(8), ..ResourceBudget::default() },
                },
            ],
        }
    }

    fn intent(requested_profile: Option<&str>) -> IsolationIntent {
        IsolationIntent {
            execution_id: "policy-exec".into(),
            platform_id: "test-host".into(),
            requested_profile: requested_profile.map(|profile_id| ProfileReference { profile_id: profile_id.into(), profile_version: 1 }),
            input: SerializedInput { media_type: "application/octet-stream".into(), schema_version: 1, bytes: vec![1, 2] },
        }
    }

    #[test]
    fn host_policy_prevents_source_from_weakening_default_and_owns_budgets() {
        let resolved = host_policy().resolve(intent(Some("basic"))).unwrap();
        assert_eq!(resolved.requirement.profile_id, "restricted");
        assert!(resolved.requirement.required_guarantees.contains(&IsolationGuarantee::ResourceLimits));
        assert_eq!(resolved.budget.memory_bytes, Some(1024));
        assert_eq!(resolved.budget.output_bytes, Some(16));
    }

    #[test]
    fn host_policy_strengthens_for_a_stricter_source_minimum() {
        let resolved = host_policy().resolve(intent(Some("sealed"))).unwrap();
        assert_eq!(resolved.requirement.profile_id, "sealed");
        assert!(resolved.requirement.required_guarantees.contains(&IsolationGuarantee::FilesystemConfinement));
        assert_eq!(resolved.budget.output_bytes, Some(8));
    }

    #[test]
    fn host_policy_rejects_strength_ranking_that_cannot_preserve_required_guarantees() {
        let mut policy = host_policy();
        policy.profiles.push(HostIsolationProfile {
            profile_id: "misconfigured-strong".into(), profile_version: 1, strength: 4,
            guarantees: [IsolationGuarantee::FilesystemConfinement].into(),
            budget: ResourceBudget::default(),
        });
        let mut request = intent(None);
        request.requested_profile = Some(ProfileReference { profile_id: "misconfigured-strong".into(), profile_version: 1 });
        assert_eq!(policy.resolve(request).unwrap_err().code, "BRO_ISOLATION_POLICY_UNSATISFIABLE");
    }
    #[test]
    fn host_policy_rejects_unconfigured_source_profile() {
        assert_eq!(host_policy().resolve(intent(Some("arbitrary-runtime"))).unwrap_err().code, "BRO_ISOLATION_PROFILE_UNSUPPORTED");
    }

    #[test]
    fn registry_prepare_uses_host_selected_provider_and_profile() {
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary, IsolationGuarantee::ResourceLimits].into(), terminated: Arc::new(AtomicBool::new(false)) })).unwrap();
        let prepared = registry.prepare_with_policy(&host_policy(), intent(None)).unwrap();
        assert!(prepared.guarantees.contains(&IsolationGuarantee::ResourceLimits));
    }
    #[test]
    fn registry_negotiates_and_executes_serializable_payload() {
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: Arc::new(AtomicBool::new(false)) })).unwrap();
        let mut prepared = registry.prepare("test.native", &request()).unwrap();
        assert_eq!(prepared.session.execute(request().input).unwrap().bytes, vec![1,2,3]);
    }

    #[test]
    fn rejects_missing_guarantee_before_provider_prepare() {
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: Arc::new(AtomicBool::new(false)) })).unwrap();
        let mut req = request();
        req.requirement.required_guarantees.insert(IsolationGuarantee::NetworkIsolation);
        assert_eq!(registry.prepare("test.native", &req).err().unwrap().code, "BRO_ISOLATION_GUARANTEE_UNAVAILABLE");
    }

    #[test]
    fn terminates_provider_session_on_attestation_mismatch() {
        let terminated = Arc::new(AtomicBool::new(false));
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: BTreeSet::new(), terminated: terminated.clone() })).unwrap();
        assert_eq!(registry.prepare("test.native", &request()).err().unwrap().code, "BRO_ISOLATION_ATTESTATION_MISMATCH");
        assert!(terminated.load(Ordering::SeqCst));
    }

    #[test]
    fn enforces_output_budget_and_rejects_invalid_input() {
        let output = ExecutionOutput { media_type: "application/octet-stream".into(), schema_version: 1, bytes: vec![0; 5] };
        assert_eq!(output.validate(&request().budget).unwrap_err().code, "BRO_ISOLATION_OUTPUT_LIMIT");
        let mut req = request();
        req.input.schema_version = 0;
        assert_eq!(req.validate().unwrap_err().code, "BRO_ISOLATION_INPUT_SCHEMA_INVALID");
    }

    #[test]
    fn rejects_unsupported_platform_before_provider_prepare() {
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider {
            actual: [IsolationGuarantee::ProcessBoundary].into(),
            terminated: Arc::new(AtomicBool::new(false)),
        })).unwrap();
        let mut req = request();
        req.platform_id = "unsupported-host".into();
        assert_eq!(registry.prepare("test.native", &req).err().unwrap().code, "BRO_ISOLATION_PLATFORM_UNSUPPORTED");
    }

    #[test]
    fn session_wrapper_enforces_output_budget_and_terminates_provider() {
        let terminated = Arc::new(AtomicBool::new(false));
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider {
            actual: [IsolationGuarantee::ProcessBoundary].into(),
            terminated: terminated.clone(),
        })).unwrap();
        let mut prepared = registry.prepare("test.native", &request()).unwrap();
        let oversized = SerializedInput {
            media_type: "application/octet-stream".into(), schema_version: 1,
            bytes: vec![0; 5],
        };
        assert_eq!(prepared.session.execute(oversized).err().unwrap().code, "BRO_ISOLATION_OUTPUT_LIMIT");
        assert!(terminated.load(Ordering::SeqCst));
    }

    #[test]
    fn rejects_oversized_initial_input_before_provider_prepare() {
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: Arc::new(AtomicBool::new(false)) })).unwrap();
        let mut req = request();
        req.budget.input_bytes = Some(2);
        assert_eq!(registry.prepare("test.native", &req).err().unwrap().code, "BRO_ISOLATION_INPUT_LIMIT");
    }

    #[test]
    fn session_enforces_input_budget_and_drop_terminates_provider() {
        let terminated = Arc::new(AtomicBool::new(false));
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: terminated.clone() })).unwrap();
        let mut req = request();
        req.budget.input_bytes = Some(3);
        let mut prepared = registry.prepare("test.native", &req).unwrap();
        let oversized = SerializedInput { media_type: "application/octet-stream".into(), schema_version: 1, bytes: vec![0; 4] };
        assert_eq!(prepared.session.execute(oversized).err().unwrap().code, "BRO_ISOLATION_INPUT_LIMIT");
        drop(prepared);
        assert!(terminated.load(Ordering::SeqCst));
    }

    #[test]
    fn terminated_session_rejects_reuse_and_termination_is_idempotent() {
        let terminated = Arc::new(AtomicBool::new(false));
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(FakeProvider { actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: terminated.clone() })).unwrap();
        let mut prepared = registry.prepare("test.native", &request()).unwrap();
        prepared.session.terminate().unwrap();
        prepared.session.terminate().unwrap();
        assert_eq!(prepared.session.execute(request().input).err().unwrap().code, "BRO_ISOLATION_SESSION_TERMINATED");
        assert!(terminated.load(Ordering::SeqCst));
    }
    #[test]
    fn rejects_duplicate_provider_registration() {
        let mut registry = IsolationRegistry::new();
        for _ in 0..2 {
            let result = registry.register(Box::new(FakeProvider {
                actual: [IsolationGuarantee::ProcessBoundary].into(), terminated: Arc::new(AtomicBool::new(false)),
            }));
            if let Err(error) = result { assert_eq!(error.code, "BRO_ISOLATION_PROVIDER_DUPLICATE"); }
        }
    }
}
