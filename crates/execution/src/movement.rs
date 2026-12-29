//! Recoverable cross-provider move composition.
//!
//! A move is a saga, not a distributed transaction: content is committed to
//! the destination and verified before the source is deleted. A failed source
//! deletion returns a journal that the host can persist and later resume.

use crate::ExecutionEngine;
use provider::{
    ExecutionPlan, OperationKind, OperationRequest,
    FencingToken, PlannedOperation, ResourcePayload,
};
use resource::ResourceDescriptor;
use serde::{Deserialize, Serialize};
use anyhow::Context;

/// Durable host-owned recovery record for a move whose destination is committed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceMoveJournal {
    /// Caller-generated stable identifier used to correlate retries and logs.
    #[serde(default = "default_move_journal_version")]
    pub schema_version: u32,
    /// Monotonically increasing store revision used for compare-and-swap updates.
    #[serde(default)]
    pub revision: u64,
    pub operation_id: String,
    pub source: ResourceDescriptor,
    pub destination: ResourceDescriptor,
    pub source_provider: String,
    pub destination_provider: String,
    pub bytes: usize,
    pub media_type: Option<String>,
    /// Non-cryptographic content fingerprint used to detect accidental mismatch.
    pub content_fingerprint: u64,
    pub state: ResourceMoveState,
}

fn default_move_journal_version() -> u32 { 1 }

/// Saga state recorded after destination content has been written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMoveState {
    SourceDeletionPending,
}

/// Completed cross-provider move receipt.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceMoveReceipt {
    pub operation_id: String,
    pub source: ResourceDescriptor,
    pub destination: ResourceDescriptor,
    pub bytes_moved: usize,
    pub media_type: Option<String>,
}

/// The destination is committed, but source deletion still requires recovery.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceMovePending {
    pub journal: ResourceMoveJournal,
    pub reason: String,
}

/// Outcome deliberately distinguishes a completed move from a partial saga.
#[derive(Debug, Clone, PartialEq)]
pub enum ResourceMoveOutcome {
    Completed(ResourceMoveReceipt),
    SourceRetained(ResourceMovePending),
}

fn single_result(
    engine: &dyn ExecutionEngine,
    provider: &str,
    request: OperationRequest,
    context: &'static str,
) -> anyhow::Result<provider::ExecutionStepResult> {
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation { provider: provider.to_owned(), request });
    let mut results = engine.execute(&plan).with_context(|| context)?;
    anyhow::ensure!(results.len() == 1, "{context}: provider returned an unexpected result count");
    let result = results.pop().expect("result count was checked");
    anyhow::ensure!(result.provider == provider, "{context}: provider identity mismatch");
    Ok(result)
}

fn fingerprint(bytes: &[u8]) -> u64 {
    // FNV-1a is an integrity check, not a security primitive.
    bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

fn validate_pair(source: &ResourceDescriptor, destination: &ResourceDescriptor) -> anyhow::Result<(String, String)> {
    source.validate().context("invalid move source resource")?;
    destination.validate().context("invalid move destination resource")?;
    let source_provider = source.provider.as_deref().context("move source has no provider owner")?;
    let destination_provider = destination.provider.as_deref().context("move destination has no provider owner")?;
    anyhow::ensure!(!source_provider.trim().is_empty(), "move source provider cannot be empty");
    anyhow::ensure!(!destination_provider.trim().is_empty(), "move destination provider cannot be empty");
    anyhow::ensure!(source_provider != destination_provider,
        "cross-provider move requires distinct source and destination providers");
    Ok((source_provider.to_owned(), destination_provider.to_owned()))
}

fn verify_destination(engine: &dyn ExecutionEngine, journal: &ResourceMoveJournal) -> anyhow::Result<()> {
    let mut plan = ExecutionPlan::new();
    plan.push(PlannedOperation {
        provider: journal.destination_provider.clone(),
        request: OperationRequest::new(OperationKind::Read).with_inputs([journal.destination.clone()]),
    });
    let mut results = engine.execute(&plan).context("destination verification read failed")?;
    anyhow::ensure!(results.len() == 1, "destination verification returned an unexpected result count");
    let result = results.pop().unwrap();
    anyhow::ensure!(result.provider == journal.destination_provider, "destination verification provider mismatch");
    anyhow::ensure!(result.output.iter().any(|resource|
        resource.id == journal.destination.id
            && resource.provider.as_deref() == Some(journal.destination_provider.as_str())),
        "destination provider did not confirm the moved resource");
    let mut payloads = result.payloads.into_iter().filter(|payload| payload.resource_id == journal.destination.id);
    let payload = payloads.next().context("destination verification returned no content payload")?;
    anyhow::ensure!(payloads.next().is_none(), "destination verification returned duplicate content payloads");
    anyhow::ensure!(payload.bytes.len() == journal.bytes, "destination content length does not match the move journal");
    anyhow::ensure!(payload.media_type == journal.media_type, "destination media type does not match the move journal");
    anyhow::ensure!(fingerprint(&payload.bytes) == journal.content_fingerprint,
        "destination content fingerprint does not match the move journal");
    Ok(())
}

/// Move opaque content between existing resources owned by different providers.
///
/// All three capabilities (source Read, destination payload Write, source
/// Delete) are preflighted before the source is read. The destination is then
/// written and read back for verification. Only after verification is source
/// deletion attempted. If deletion fails, a serializable journal is returned.
pub fn move_resource_content(
    engine: &dyn ExecutionEngine,
    operation_id: impl Into<String>,
    source: ResourceDescriptor,
    destination: ResourceDescriptor,
) -> anyhow::Result<ResourceMoveOutcome> {
    let operation_id = operation_id.into();
    anyhow::ensure!(!operation_id.trim().is_empty(), "move operation id cannot be empty");
    let (source_provider, destination_provider) = validate_pair(&source, &destination)?;
    let source_read = OperationRequest::new(OperationKind::Read).with_inputs([source.clone()]);
    let destination_probe = OperationRequest::new(OperationKind::Write)
        .with_idempotency_key(format!("{operation_id}:destination-write"))
        .with_inputs([destination.clone()])
        .with_payloads([ResourcePayload::new(&destination.id, Vec::new())?]);
    let destination_verify = OperationRequest::new(OperationKind::Read).with_inputs([destination.clone()]);
    let source_delete = OperationRequest::new(OperationKind::Delete)
        .with_idempotency_key(format!("{operation_id}:source-delete"))
        .with_inputs([source.clone()]);
    let mut preflight = ExecutionPlan::new();
    preflight.push(PlannedOperation { provider: source_provider.clone(), request: source_read.clone() });
    preflight.push(PlannedOperation { provider: destination_provider.clone(), request: destination_probe });
    preflight.push(PlannedOperation { provider: destination_provider.clone(), request: destination_verify });
    preflight.push(PlannedOperation { provider: source_provider.clone(), request: source_delete });
    engine.preview(&preflight).context("cross-provider move preflight failed")?;

    let read = single_result(engine, &source_provider, source_read, "move source read failed")?;
    anyhow::ensure!(read.output.iter().any(|resource|
        resource.id == source.id && resource.provider.as_deref() == Some(source_provider.as_str())),
        "source provider did not return the requested move resource");
    let mut payloads = read.payloads.into_iter().filter(|payload| payload.resource_id == source.id);
    let payload = payloads.next().context("source provider returned no content for the move resource")?;
    anyhow::ensure!(payloads.next().is_none(), "source provider returned duplicate content payloads");
    let bytes = payload.bytes.len();
    let media_type = payload.media_type.clone();
    let content_fingerprint = fingerprint(&payload.bytes);
    let destination_payload = ResourcePayload {
        resource_id: destination.id.clone(),
        media_type: payload.media_type,
        bytes: payload.bytes,
    };
    let destination_write_key = format!("{operation_id}:destination-write");
    single_result(
        engine,
        &destination_provider,
        OperationRequest::new(OperationKind::Write)
            .with_idempotency_key(destination_write_key)
            .with_inputs([destination.clone()])
            .with_payloads([destination_payload]),
        "destination write failed; source resource was retained",
    )?;

    let journal = ResourceMoveJournal {
        schema_version: 1,
        revision: 0,
        operation_id,
        source,
        destination,
        source_provider,
        destination_provider,
        bytes,
        media_type,
        content_fingerprint,
        state: ResourceMoveState::SourceDeletionPending,
    };
    Ok(resume_resource_move(engine, journal))
}

fn validate_journal(journal: &ResourceMoveJournal) -> anyhow::Result<()> {
    anyhow::ensure!(journal.schema_version == 1, "unsupported move journal schema version {}", journal.schema_version);
    anyhow::ensure!(!journal.operation_id.trim().is_empty(), "move journal operation id cannot be empty");
    journal.source.validate().context("move journal contains an invalid source resource")?;
    journal.destination.validate().context("move journal contains an invalid destination resource")?;
    anyhow::ensure!(journal.source.provider.as_deref() == Some(journal.source_provider.as_str()),
        "move journal source provider does not match source resource ownership");
    anyhow::ensure!(journal.destination.provider.as_deref() == Some(journal.destination_provider.as_str()),
        "move journal destination provider does not match destination resource ownership");
    anyhow::ensure!(journal.source_provider != journal.destination_provider,
        "move journal must reference distinct providers");
    anyhow::ensure!(journal.state == ResourceMoveState::SourceDeletionPending,
        "move journal is not in a resumable state");
    Ok(())
}

/// Resume source deletion from a persisted move journal.
///
/// The destination is re-read and verified on every attempt. This prevents
/// deletion based solely on a stale journal or an unverified destination.
pub fn resume_resource_move(
    engine: &dyn ExecutionEngine,
    journal: ResourceMoveJournal,
) -> ResourceMoveOutcome {
    resume_resource_move_with_fencing(engine, journal, None)
}

/// Resume a move while presenting a provider-enforced fencing generation for
/// the source deletion. Providers that do not advertise fencing reject it
/// during complete-plan preflight, before any mutation.
pub fn resume_resource_move_with_fencing(
    engine: &dyn ExecutionEngine,
    journal: ResourceMoveJournal,
    fencing: Option<FencingToken>,
) -> ResourceMoveOutcome {
    if let Err(error) = validate_journal(&journal) {
        return ResourceMoveOutcome::SourceRetained(ResourceMovePending {
            journal,
            reason: format!("invalid move recovery journal; source was retained: {error:#}"),
        });
    }
    let mut preflight = ExecutionPlan::new();
    preflight.push(PlannedOperation {
        provider: journal.destination_provider.clone(),
        request: OperationRequest::new(OperationKind::Read).with_inputs([journal.destination.clone()]),
    });
    preflight.push(source_delete_operation(&journal, fencing.clone()));
    if let Err(error) = engine.preview(&preflight).context("move recovery preflight failed") {
        return ResourceMoveOutcome::SourceRetained(ResourceMovePending { journal, reason: format!("{error:#}") });
    }
    if let Err(error) = verify_destination(engine, &journal) {
        return ResourceMoveOutcome::SourceRetained(ResourceMovePending {
            journal,
            reason: format!("destination is not verified; source was retained: {error:#}"),
        });
    }
    let delete = source_delete_operation(&journal, fencing);
    match single_result(
        engine,
        &journal.source_provider,
        delete.request,
        "source deletion failed after destination commit",
    ) {
        Ok(result) if result.output.iter().any(|resource|
            resource.id == journal.source.id
                && resource.provider.as_deref() == Some(journal.source_provider.as_str())) => {
            ResourceMoveOutcome::Completed(ResourceMoveReceipt {
                operation_id: journal.operation_id,
                source: journal.source,
                destination: journal.destination,
                bytes_moved: journal.bytes,
                media_type: journal.media_type,
            })
        }
        Ok(_) => ResourceMoveOutcome::SourceRetained(ResourceMovePending {
            journal,
            reason: "source provider did not confirm deletion of the requested resource".into(),
        }),
        Err(error) => ResourceMoveOutcome::SourceRetained(ResourceMovePending { journal, reason: format!("{error:#}") }),
    }
}



/// Host-owned persistence contract for pending cross-provider move sagas.
///
/// Implementations should make save_pending atomic per operation ID and retain
/// records across process restarts. Bro deliberately does not choose a
/// database, filesystem format, encryption policy, or retention policy.
pub trait MoveJournalStore: Send + Sync {
    fn save_pending(&self, journal: &ResourceMoveJournal) -> anyhow::Result<()>;
    fn load_pending(&self, operation_id: &str) -> anyhow::Result<Option<ResourceMoveJournal>>;
    fn list_pending(&self) -> anyhow::Result<Vec<ResourceMoveJournal>>;
    fn remove_pending(&self, operation_id: &str) -> anyhow::Result<bool>;

    /// Atomically replace or remove a journal only when its current revision
    /// matches expected_revision. Replacement revisions must be exactly one
    /// greater and cannot alter immutable move identity. False means stale.
    fn compare_and_swap_pending(&self, _operation_id: &str, _expected_revision: u64,
        _replacement: Option<&ResourceMoveJournal>) -> anyhow::Result<bool> {
        anyhow::bail!("journal store does not implement atomic compare-and-swap")
    }
}

/// A time-bounded claim on one move-recovery operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRecoveryLease {
    pub operation_id: String,
    pub owner_id: String,
    /// Monotonically increasing per operation; never reused after expiry/release.
    pub fencing_token: u64,
    pub expires_at_unix_ms: u128,
}

/// Host-owned cross-process recovery coordination contract.
///
/// Implementations must serialize acquire/renew/release atomically. Time is
/// supplied by the caller so hosts can use a consistent clock source and tests
/// can exercise expiry deterministically.
pub trait MoveRecoveryLeaseStore: Send + Sync {
    fn acquire(&self, operation_id: &str, owner_id: &str, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>>;
    fn renew(&self, lease: &MoveRecoveryLease, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>>;
    fn release(&self, lease: &MoveRecoveryLease) -> anyhow::Result<bool>;
}

/// Process-local reference implementation. Use a durable adapter for
/// coordination across process restarts or hosts.
#[derive(Default)]
pub struct InMemoryMoveRecoveryLeaseStore {
    leases: std::sync::Mutex<std::collections::BTreeMap<String, (u64, Option<MoveRecoveryLease>)>>,
}

impl MoveRecoveryLeaseStore for InMemoryMoveRecoveryLeaseStore {
    fn acquire(&self, operation_id: &str, owner_id: &str, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "recovery operation id cannot be empty");
        anyhow::ensure!(!owner_id.trim().is_empty(), "recovery lease owner cannot be empty");
        anyhow::ensure!(ttl_ms > 0, "recovery lease duration must be positive");
        let expires_at_unix_ms = now_unix_ms.checked_add(ttl_ms).context("recovery lease expiry overflow")?;
        let mut leases = self.leases.lock().map_err(|_| anyhow::anyhow!("recovery lease lock poisoned"))?;
        let entry = leases.entry(operation_id.to_owned()).or_insert((0, None));
        if entry.1.as_ref().is_some_and(|active| active.expires_at_unix_ms > now_unix_ms) {
            return Ok(None);
        }
        entry.0 = entry.0.checked_add(1).context("recovery fencing token overflow")?;
        let lease = MoveRecoveryLease { operation_id: operation_id.to_owned(), owner_id: owner_id.to_owned(),
            fencing_token: entry.0, expires_at_unix_ms };
        entry.1 = Some(lease.clone());
        Ok(Some(lease))
    }

    fn renew(&self, lease: &MoveRecoveryLease, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>> {
        anyhow::ensure!(ttl_ms > 0, "recovery lease duration must be positive");
        let expires_at_unix_ms = now_unix_ms.checked_add(ttl_ms).context("recovery lease expiry overflow")?;
        let mut leases = self.leases.lock().map_err(|_| anyhow::anyhow!("recovery lease lock poisoned"))?;
        let Some((_, Some(active))) = leases.get_mut(&lease.operation_id) else { return Ok(None) };
        if active.owner_id != lease.owner_id || active.fencing_token != lease.fencing_token
            || active.expires_at_unix_ms <= now_unix_ms { return Ok(None); }
        active.expires_at_unix_ms = expires_at_unix_ms;
        Ok(Some(active.clone()))
    }

    fn release(&self, lease: &MoveRecoveryLease) -> anyhow::Result<bool> {
        let mut leases = self.leases.lock().map_err(|_| anyhow::anyhow!("recovery lease lock poisoned"))?;
        let Some((_, active)) = leases.get_mut(&lease.operation_id) else { return Ok(false) };
        if active.as_ref().is_some_and(|current| current.owner_id == lease.owner_id
            && current.fencing_token == lease.fencing_token) {
            *active = None;
            return Ok(true);
        }
        Ok(false)
    }
}

/// Thread-safe in-memory journal store for tests and ephemeral hosts.
/// It is not durable across process restarts.
#[derive(Default)]
pub struct InMemoryMoveJournalStore {
    records: std::sync::Mutex<std::collections::BTreeMap<String, ResourceMoveJournal>>,
}

impl MoveJournalStore for InMemoryMoveJournalStore {
    fn save_pending(&self, journal: &ResourceMoveJournal) -> anyhow::Result<()> {
        anyhow::ensure!(!journal.operation_id.trim().is_empty(), "move journal operation id cannot be empty");
        anyhow::ensure!(journal.revision == 0, "new move journals must start at revision zero");
        let mut records = self.records.lock().map_err(|_| anyhow::anyhow!("move journal store lock poisoned"))?;
        if let Some(existing) = records.get(&journal.operation_id) {
            anyhow::ensure!(existing == journal, "operation id '{}' is already associated with a different move journal", journal.operation_id);
            return Ok(());
        }
        records.insert(journal.operation_id.clone(), journal.clone());
        Ok(())
    }

    fn load_pending(&self, operation_id: &str) -> anyhow::Result<Option<ResourceMoveJournal>> {
        let records = self.records.lock().map_err(|_| anyhow::anyhow!("move journal store lock poisoned"))?;
        Ok(records.get(operation_id).cloned())
    }

    fn list_pending(&self) -> anyhow::Result<Vec<ResourceMoveJournal>> {
        let records = self.records.lock().map_err(|_| anyhow::anyhow!("move journal store lock poisoned"))?;
        Ok(records.values().cloned().collect())
    }

    fn remove_pending(&self, operation_id: &str) -> anyhow::Result<bool> {
        let mut records = self.records.lock().map_err(|_| anyhow::anyhow!("move journal store lock poisoned"))?;
        Ok(records.remove(operation_id).is_some())
    }

    fn compare_and_swap_pending(&self, operation_id: &str, expected_revision: u64,
        replacement: Option<&ResourceMoveJournal>) -> anyhow::Result<bool> {
        let mut records = self.records.lock().map_err(|_| anyhow::anyhow!("move journal store lock poisoned"))?;
        let Some(current) = records.get(operation_id) else { return Ok(false) };
        if current.revision != expected_revision { return Ok(false); }
        match replacement {
            Some(next) => {
                anyhow::ensure!(next.operation_id == operation_id, "replacement operation id mismatch");
                anyhow::ensure!(next.revision == expected_revision.checked_add(1).context("journal revision overflow")?,
                    "replacement journal revision must increment exactly once");
                let mut expected = current.clone();
                expected.revision = next.revision;
                anyhow::ensure!(expected == *next, "journal compare-and-swap cannot alter immutable move data");
                records.insert(operation_id.to_owned(), next.clone());
            }
            None => { records.remove(operation_id); }
        }
        Ok(true)
    }
}

/// Result of starting a move with host-owned journal persistence enabled.
#[derive(Debug, Clone, PartialEq)]
pub enum ManagedMoveOutcome {
    Completed(ResourceMoveReceipt),
    PendingPersisted(ResourceMovePending),
    PendingUnpersisted { pending: ResourceMovePending, persistence_error: String },
}

/// Result of attempting recovery for one stored journal.
#[derive(Debug, Clone, PartialEq)]
pub enum MoveRecoveryAttempt {
    Completed { receipt: ResourceMoveReceipt, journal_removed: bool },
    StillPending(ResourceMovePending),
    JournalRemovalFailed { receipt: ResourceMoveReceipt, error: String },
}

/// Execute a move and persist any partial-completion journal before returning.
///
/// A persistence failure is explicit and includes the complete journal. The
/// caller must retain that value and alert an operator; a plain error would
/// hide the committed destination and the still-existing source.
pub fn move_resource_content_managed(
    engine: &dyn ExecutionEngine,
    store: &dyn MoveJournalStore,
    operation_id: impl Into<String>,
    source: ResourceDescriptor,
    destination: ResourceDescriptor,
) -> anyhow::Result<ManagedMoveOutcome> {
    match move_resource_content(engine, operation_id, source, destination)? {
        ResourceMoveOutcome::Completed(receipt) => Ok(ManagedMoveOutcome::Completed(receipt)),
        ResourceMoveOutcome::SourceRetained(pending) => {
            match store.save_pending(&pending.journal) {
                Ok(()) => Ok(ManagedMoveOutcome::PendingPersisted(pending)),
                Err(error) => Ok(ManagedMoveOutcome::PendingUnpersisted {
                    pending,
                    persistence_error: format!("{error:#}"),
                }),
            }
        }
    }
}

/// Recovery eligibility derived without replaying the source mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveRecoveryEligibility {
    /// Destination content is verified and the same idempotency key can safely be retried.
    SafeToResume,
    /// Provider confirms source deletion committed; only journal cleanup remains.
    SourceDeletionCommitted,
    /// Provider reports an in-flight deletion; wait for its terminal status.
    AwaitingProvider,
    /// Destination verification failed; source must remain untouched.
    DestinationNotVerified,
    /// Provider confirmed a non-retryable failure.
    Blocked,
    /// The journal failed structural or ownership validation.
    InvalidJournal,
    /// Provider preflight rejected the required read/idempotent-delete contract.
    PreflightRejected,
}

/// Read-only inspection of a persisted cross-provider move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveRecoveryInspection {
    pub operation_id: String,
    pub journal: ResourceMoveJournal,
    pub destination_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletion_status: Option<provider::ProviderOperationStatus>,
    pub eligibility: MoveRecoveryEligibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn source_delete_operation(journal: &ResourceMoveJournal, fencing: Option<FencingToken>) -> PlannedOperation {
    let mut request = OperationRequest::new(OperationKind::Delete)
        .with_idempotency_key(format!("{}:source-delete", journal.operation_id))
        .with_inputs([journal.source.clone()]);
    if let Some(fencing) = fencing { request.fencing = Some(fencing); }
    PlannedOperation { provider: journal.source_provider.clone(), request }
}

/// Inspect one move without mutating resources. Destination verification is a
/// read; deletion status is queried through the engine's read-only status API.
/// The delete plan is previewed first to prove the provider accepts the same
/// idempotency key that recovery would reuse.
pub fn inspect_resource_move_recovery(
    engine: &dyn ExecutionEngine,
    journal: ResourceMoveJournal,
) -> MoveRecoveryInspection {
    let operation_id = journal.operation_id.clone();
    if let Err(error) = validate_journal(&journal) {
        return MoveRecoveryInspection {
            operation_id, journal, destination_verified: false, deletion_status: None,
            eligibility: MoveRecoveryEligibility::InvalidJournal,
            reason: Some(format!("invalid move recovery journal: {error:#}")),
        };
    }

    let delete = source_delete_operation(&journal, None);
    let mut preflight = ExecutionPlan::new();
    preflight.push(PlannedOperation {
        provider: journal.destination_provider.clone(),
        request: OperationRequest::new(OperationKind::Read).with_inputs([journal.destination.clone()]),
    });
    preflight.push(delete.clone());
    if let Err(error) = engine.preview(&preflight) {
        return MoveRecoveryInspection {
            operation_id, journal, destination_verified: false, deletion_status: None,
            eligibility: MoveRecoveryEligibility::PreflightRejected,
            reason: Some(format!("recovery preflight rejected: {error:#}")),
        };
    }

    if let Err(error) = verify_destination(engine, &journal) {
        return MoveRecoveryInspection {
            operation_id, journal, destination_verified: false, deletion_status: None,
            eligibility: MoveRecoveryEligibility::DestinationNotVerified,
            reason: Some(format!("destination is not verified; source was retained: {error:#}")),
        };
    }

    let status = match engine.operation_status(&delete) {
        Ok(status) => status,
        Err(error) => return MoveRecoveryInspection {
            operation_id, journal, destination_verified: true, deletion_status: None,
            eligibility: MoveRecoveryEligibility::Blocked,
            reason: Some(format!("provider operation status lookup failed: {error:#}")),
        },
    };
    let (eligibility, reason) = match &status {
        provider::ProviderOperationStatus::Committed(output) => {
            let source_confirmed = output.resources.iter().any(|resource|
                resource.id == journal.source.id
                    && resource.provider.as_deref() == Some(journal.source_provider.as_str()));
            if source_confirmed {
                (MoveRecoveryEligibility::SourceDeletionCommitted, None)
            } else {
                (MoveRecoveryEligibility::Blocked, Some(
                    "provider reported a committed operation without confirming the journaled source resource".into()
                ))
            }
        },
        provider::ProviderOperationStatus::InProgress =>
            (MoveRecoveryEligibility::AwaitingProvider, Some("source deletion is still in progress".into())),
        provider::ProviderOperationStatus::Failed { retryable: true, message } =>
            (MoveRecoveryEligibility::SafeToResume, Some(format!("provider confirmed a retryable failure: {message}"))),
        provider::ProviderOperationStatus::Failed { retryable: false, message } =>
            (MoveRecoveryEligibility::Blocked, Some(format!("provider confirmed a non-retryable failure: {message}"))),
        provider::ProviderOperationStatus::Unknown =>
            (MoveRecoveryEligibility::SafeToResume, Some("provider has no status record; retry is safe only because the original idempotency key is retained".into())),
        provider::ProviderOperationStatus::Unsupported =>
            (MoveRecoveryEligibility::SafeToResume, Some("provider status lookup is unsupported; retry is safe only because preflight confirmed idempotency for the original key".into())),
    };
    MoveRecoveryInspection { operation_id, journal, destination_verified: true,
        deletion_status: Some(status), eligibility, reason }
}

/// Inspect every pending journal without replaying any mutation.
pub fn inspect_pending_moves(
    engine: &dyn ExecutionEngine,
    store: &dyn MoveJournalStore,
) -> anyhow::Result<Vec<MoveRecoveryInspection>> {
    Ok(store.list_pending()?.into_iter()
        .map(|journal| inspect_resource_move_recovery(engine, journal))
        .collect())
}

fn reconcile_move_inspection(
    engine: &dyn ExecutionEngine,
    store: &dyn MoveJournalStore,
    inspection: MoveRecoveryInspection,
) -> (String, MoveRecoveryAttempt) {
    reconcile_move_inspection_with_fencing(engine, store, inspection, None)
}

fn reconcile_move_inspection_with_fencing(
    engine: &dyn ExecutionEngine,
    store: &dyn MoveJournalStore,
    inspection: MoveRecoveryInspection,
    fencing: Option<FencingToken>,
) -> (String, MoveRecoveryAttempt) {
    let operation_id = inspection.operation_id.clone();
    let attempt = match inspection.eligibility {
        MoveRecoveryEligibility::SourceDeletionCommitted => {
            let journal = inspection.journal;
            let receipt = ResourceMoveReceipt {
                operation_id: journal.operation_id.clone(), source: journal.source.clone(),
                destination: journal.destination.clone(), bytes_moved: journal.bytes,
                media_type: journal.media_type.clone(),
            };
            match store.compare_and_swap_pending(&operation_id, journal.revision, None) {
                Ok(true) => MoveRecoveryAttempt::Completed { receipt, journal_removed: true },
                Ok(false) => MoveRecoveryAttempt::StillPending(ResourceMovePending {
                    journal, reason: "move journal changed during provider reconciliation; inspect again".into()
                }),
                Err(error) => MoveRecoveryAttempt::JournalRemovalFailed { receipt, error: format!("{error:#}") },
            }
        }
        MoveRecoveryEligibility::SafeToResume => {
            let journal = inspection.journal;
            let revision = journal.revision;
            match resume_resource_move_with_fencing(engine, journal.clone(), fencing) {
                ResourceMoveOutcome::SourceRetained(pending) => MoveRecoveryAttempt::StillPending(pending),
                ResourceMoveOutcome::Completed(receipt) => match store.compare_and_swap_pending(&operation_id, revision, None) {
                    Ok(true) => MoveRecoveryAttempt::Completed { receipt, journal_removed: true },
                    Ok(false) => MoveRecoveryAttempt::StillPending(ResourceMovePending {
                        journal, reason: "move journal changed during recovery; inspect again before cleanup".into()
                    }),
                    Err(error) => MoveRecoveryAttempt::JournalRemovalFailed { receipt, error: format!("{error:#}") },
                },
            }
        }
        _ => MoveRecoveryAttempt::StillPending(ResourceMovePending {
            journal: inspection.journal,
            reason: inspection.reason.unwrap_or_else(|| format!(
                "move recovery is not currently eligible: {:?}", inspection.eligibility
            )),
        }),
    };
    (operation_id, attempt)
}

/// Summary of an explicitly requested recovery batch.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveRecoveryReport {
    pub inspected: usize,
    pub completed: usize,
    pub still_pending: usize,
    pub journal_removal_failed: usize,
    pub attempts: Vec<(String, MoveRecoveryAttempt)>,
}

impl MoveRecoveryReport {
    fn from_attempts(attempts: Vec<(String, MoveRecoveryAttempt)>) -> Self {
        let completed = attempts.iter().filter(|(_, attempt)|
            matches!(attempt, MoveRecoveryAttempt::Completed { .. })
        ).count();
        let journal_removal_failed = attempts.iter().filter(|(_, attempt)|
            matches!(attempt, MoveRecoveryAttempt::JournalRemovalFailed { .. })
        ).count();
        let still_pending = attempts.len() - completed - journal_removal_failed;
        Self { inspected: attempts.len(), completed, still_pending, journal_removal_failed, attempts }
    }
}

/// Result of a recovery attempt coordinated through a lease store.
#[derive(Debug, Clone, PartialEq)]
pub enum MoveRecoveryLeaseOutcome {
    Missing,
    Busy,
    Recovered { lease: MoveRecoveryLease, attempt: Box<MoveRecoveryAttempt> },
}

/// Host-facing recovery service. It owns no persistence or provider state;
/// both remain injected contracts. Single-operation methods support operator
/// workflows without accidentally recovering unrelated journals.
pub struct MoveRecoveryService<'a> {
    engine: &'a dyn ExecutionEngine,
    store: &'a dyn MoveJournalStore,
}

impl<'a> MoveRecoveryService<'a> {
    pub fn new(engine: &'a dyn ExecutionEngine, store: &'a dyn MoveJournalStore) -> Self {
        Self { engine, store }
    }

    /// Inspect one operation. None means no pending journal exists.
    pub fn inspect(&self, operation_id: &str) -> anyhow::Result<Option<MoveRecoveryInspection>> {
        let Some(journal) = self.store.load_pending(operation_id)? else { return Ok(None) };
        Ok(Some(inspect_resource_move_recovery(self.engine, journal)))
    }

    /// Inspect all pending move journals without executing mutations.
    pub fn inspect_all(&self) -> anyhow::Result<Vec<MoveRecoveryInspection>> {
        inspect_pending_moves(self.engine, self.store)
    }

    /// Recover exactly one operation. Missing operations are not errors.
    pub fn recover(&self, operation_id: &str) -> anyhow::Result<Option<(String, MoveRecoveryAttempt)>> {
        let Some(inspection) = self.inspect(operation_id)? else { return Ok(None) };
        Ok(Some(reconcile_move_inspection(self.engine, self.store, inspection)))
    }

    /// Recover one operation while holding a host-owned lease.
    ///
    /// The lease is released after the attempt on both success and failure.
    /// Hosts must pass a stable owner identity and a clock shared by their
    /// coordination domain. The returned fencing token is available for
    /// downstream provider enforcement and audit correlation.
    pub fn recover_claimed(
        &self,
        operation_id: &str,
        leases: &dyn MoveRecoveryLeaseStore,
        owner_id: &str,
        now_unix_ms: u128,
        ttl_ms: u128,
    ) -> anyhow::Result<MoveRecoveryLeaseOutcome> {
        if self.store.load_pending(operation_id)?.is_none() {
            return Ok(MoveRecoveryLeaseOutcome::Missing);
        }
        let Some(lease) = leases.acquire(operation_id, owner_id, now_unix_ms, ttl_ms)? else {
            return Ok(MoveRecoveryLeaseOutcome::Busy);
        };
        let attempt = match self.inspect(operation_id) {
            Ok(Some(inspection)) => Ok(Some(reconcile_move_inspection_with_fencing(
                self.engine, self.store, inspection,
                Some(FencingToken { scope: operation_id.to_owned(), token: lease.fencing_token }),
            ))),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        let release = leases.release(&lease);
        match (attempt, release) {
            (Ok(Some((_, attempt))), Ok(_)) => Ok(MoveRecoveryLeaseOutcome::Recovered { lease, attempt: Box::new(attempt) }),
            (Ok(None), Ok(_)) => Ok(MoveRecoveryLeaseOutcome::Missing),
            (Err(error), Ok(_)) => Err(error),
            (Ok(_), Err(error)) => Err(error.context("recovery completed but its lease could not be released")),
            (Err(error), Err(release_error)) => Err(error.context(format!("recovery lease release also failed: {release_error:#}"))),
        }
    }

    /// Recover all currently pending operations and return an aggregate report.
    pub fn recover_all(&self) -> anyhow::Result<MoveRecoveryReport> {
        let inspections = self.inspect_all()?;
        let attempts = inspections.into_iter()
            .map(|inspection| reconcile_move_inspection(self.engine, self.store, inspection))
            .collect();
        Ok(MoveRecoveryReport::from_attempts(attempts))
    }
}

/// Backward-compatible batch recovery API. Prefer MoveRecoveryService when
/// a host needs per-operation control or an aggregate operational report.
pub fn recover_pending_moves(
    engine: &dyn ExecutionEngine,
    store: &dyn MoveJournalStore,
) -> anyhow::Result<Vec<(String, MoveRecoveryAttempt)>> {
    Ok(MoveRecoveryService::new(engine, store).recover_all()?.attempts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use provider::{ExecutionPlanPreview, ExecutionPlanStepPreview, ExecutionStepResult};
    use serde_json::Map;
    use std::{collections::BTreeMap, sync::{Mutex, atomic::{AtomicBool, Ordering}}};

    #[derive(Default)]
    struct Store {
        resources: BTreeMap<String, ResourceDescriptor>,
        payloads: BTreeMap<String, ResourcePayload>,
    }

    struct SagaEngine {
        stores: Mutex<BTreeMap<String, Store>>,
        fail_delete: AtomicBool,
        fail_write: AtomicBool,
        supports_fencing: AtomicBool,
        operation_status: Mutex<provider::ProviderOperationStatus>,
        delete_calls: std::sync::atomic::AtomicUsize,
        observed_idempotency: Mutex<Vec<(OperationKind, Option<String>)>>,
        observed_fencing: Mutex<Vec<Option<FencingToken>>>,
    }

    impl SagaEngine {
        fn new(source: ResourceDescriptor, destination: ResourceDescriptor, bytes: Vec<u8>) -> Self {
            let mut stores = BTreeMap::new();
            let mut source_store = Store::default();
            source_store.resources.insert(source.id.clone(), source.clone());
            source_store.payloads.insert(source.id.clone(), ResourcePayload::new(&source.id, bytes)
                .unwrap().with_media_type("application/octet-stream").unwrap());
            let mut destination_store = Store::default();
            destination_store.resources.insert(destination.id.clone(), destination.clone());
            stores.insert(source.provider.clone().unwrap(), source_store);
            stores.insert(destination.provider.clone().unwrap(), destination_store);
            Self { stores: Mutex::new(stores), fail_delete: AtomicBool::new(false), fail_write: AtomicBool::new(false), supports_fencing: AtomicBool::new(true), operation_status: Mutex::new(provider::ProviderOperationStatus::Unsupported), delete_calls: std::sync::atomic::AtomicUsize::new(0), observed_idempotency: Mutex::new(Vec::new()), observed_fencing: Mutex::new(Vec::new()) }
        }
        fn has_resource(&self, provider: &str, id: &str) -> bool {
            self.stores.lock().unwrap().get(provider).is_some_and(|store| store.resources.contains_key(id))
        }
        fn set_status(&self, status: provider::ProviderOperationStatus) { *self.operation_status.lock().unwrap() = status; }
        fn bytes(&self, provider: &str, id: &str) -> Option<Vec<u8>> {
            self.stores.lock().unwrap().get(provider)?.payloads.get(id).map(|p| p.bytes.clone())
        }
    }

    impl ExecutionEngine for SagaEngine {
        fn id(&self) -> &str { "test.saga" }
        fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
            plan.validate()?;
            self.observed_idempotency.lock().unwrap().extend(plan.steps.iter().map(|step| (step.request.kind, step.request.idempotency_key.clone())));
            self.observed_fencing.lock().unwrap().extend(plan.steps.iter().map(|step| step.request.fencing.clone()));
            anyhow::ensure!(self.supports_fencing.load(Ordering::SeqCst) || plan.steps.iter().all(|step| step.request.fencing.is_none()), "provider does not enforce fencing");
            let stores = self.stores.lock().unwrap();
            let mut steps = Vec::new();
            for (index, step) in plan.steps.iter().enumerate() {
                anyhow::ensure!(stores.contains_key(&step.provider), "unknown provider");
                let supported = match step.request.kind {
                    OperationKind::Read | OperationKind::Delete => true,
                    OperationKind::Write => !step.request.payloads.is_empty(),
                    _ => false,
                };
                anyhow::ensure!(supported, "unsupported operation");
                steps.push(ExecutionPlanStepPreview {
                    step_index: index, provider: step.provider.clone(), operation: step.request.kind,
                    inputs: step.request.inputs.clone(), parameters: Map::new(),
                    idempotency_key: step.request.idempotency_key.clone(),
                });
            }
            Ok(ExecutionPlanPreview { version: plan.version, steps })
        }
        fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
            self.preview(plan)?;
            let mut stores = self.stores.lock().unwrap();
            let mut results = Vec::new();
            for (index, step) in plan.steps.iter().enumerate() {
                let store = stores.get_mut(&step.provider).unwrap();
                let mut output = Vec::new();
                let mut payloads = Vec::new();
                match step.request.kind {
                    OperationKind::Read => for input in &step.request.inputs {
                        output.push(store.resources.get(&input.id).cloned().context("resource missing")?);
                        if let Some(payload) = store.payloads.get(&input.id) { payloads.push(payload.clone()); }
                    },
                    OperationKind::Write => {
                        anyhow::ensure!(!self.fail_write.load(Ordering::SeqCst), "injected write failure");
                        for input in &step.request.inputs { output.push(store.resources.get(&input.id).cloned().context("resource missing")?); }
                        for payload in &step.request.payloads { store.payloads.insert(payload.resource_id.clone(), payload.clone()); }
                    },
                    OperationKind::Delete => {
                        self.delete_calls.fetch_add(1, Ordering::SeqCst);
                        anyhow::ensure!(!self.fail_delete.load(Ordering::SeqCst), "injected delete failure");
                        for input in &step.request.inputs {
                            output.push(store.resources.remove(&input.id).context("resource missing")?);
                            store.payloads.remove(&input.id);
                        }
                    },
                    _ => anyhow::bail!("unsupported operation"),
                }
                results.push(ExecutionStepResult {
                    step_index: index, provider: step.provider.clone(), output, payloads, metadata: None,
                });
            }
            Ok(results)
        }
        fn operation_status(&self, _operation: &PlannedOperation) -> anyhow::Result<provider::ProviderOperationStatus> {
            Ok(self.operation_status.lock().unwrap().clone())
        }
    }

    fn resources() -> (ResourceDescriptor, ResourceDescriptor) {
        (
            ResourceDescriptor::new("source", "file", Some("source://source")).unwrap().with_provider("source-store"),
            ResourceDescriptor::new("destination", "file", Some("archive://destination")).unwrap().with_provider("archive-store"),
        )
    }

    #[test]
    fn move_verifies_destination_before_deleting_source() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![0, 255, 7, 0]);
        let outcome = move_resource_content(&engine, "move-001", source.clone(), destination).unwrap();
        let ResourceMoveOutcome::Completed(receipt) = outcome else { panic!("move should complete") };
        assert_eq!(receipt.bytes_moved, 4);
        assert!(!engine.has_resource("source-store", "source"));
        assert_eq!(engine.bytes("archive-store", "destination"), Some(vec![0, 255, 7, 0]));
    }

    #[test]
    fn failed_source_delete_returns_journal_and_resume_completes_move() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![1, 2, 3]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let outcome = move_resource_content(&engine, "move-002", source.clone(), destination).unwrap();
        let ResourceMoveOutcome::SourceRetained(pending) = outcome else { panic!("expected recoverable partial move") };
        assert!(engine.has_resource("source-store", "source"));
        assert_eq!(engine.bytes("archive-store", "destination"), Some(vec![1, 2, 3]));
        let persisted = serde_json::to_string(&pending.journal).unwrap();
        let journal: ResourceMoveJournal = serde_json::from_str(&persisted).unwrap();
        engine.fail_delete.store(false, Ordering::SeqCst);
        let resumed = resume_resource_move(&engine, journal);
        assert!(matches!(resumed, ResourceMoveOutcome::Completed(_)));
        assert!(!engine.has_resource("source-store", "source"));
    }

    #[test]
    fn destination_write_failure_never_deletes_source() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![8, 9]);
        engine.fail_write.store(true, Ordering::SeqCst);
        assert!(move_resource_content(&engine, "move-003", source.clone(), destination).is_err());
        assert!(engine.has_resource("source-store", "source"));
        assert_eq!(engine.bytes("archive-store", "destination"), None);
    }

    #[test]
    fn managed_move_persists_pending_journal_and_startup_recovery_removes_it() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![4, 0, 5, 255]);
        let store = InMemoryMoveJournalStore::default();
        engine.fail_delete.store(true, Ordering::SeqCst);
        let outcome = move_resource_content_managed(
            &engine, &store, "managed-001", source.clone(), destination,
        ).unwrap();
        let ManagedMoveOutcome::PendingPersisted(pending) = outcome else {
            panic!("expected persisted pending move");
        };
        assert_eq!(store.load_pending("managed-001").unwrap(), Some(pending.journal.clone()));
        assert!(engine.observed_idempotency.lock().unwrap().contains(&(OperationKind::Delete, Some("managed-001:source-delete".into()))));
        assert!(engine.has_resource("source-store", "source"));
        engine.fail_delete.store(false, Ordering::SeqCst);
        let attempts = recover_pending_moves(&engine, &store).unwrap();
        assert_eq!(attempts.len(), 1);
        assert!(matches!(&attempts[0].1, MoveRecoveryAttempt::Completed { journal_removed: true, .. }));
        assert!(!engine.has_resource("source-store", "source"));
        assert!(store.list_pending().unwrap().is_empty());
    }


    #[test]
    fn recovery_service_requires_a_lease_and_reports_fencing_identity() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![7, 8, 9]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let journals = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &journals, "leased-recovery", source, destination).unwrap()
        else { panic!("expected persisted pending move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        let leases = InMemoryMoveRecoveryLeaseStore::default();
        let competing = leases.acquire("leased-recovery", "worker-a", 10_000, 5_000).unwrap().unwrap();
        let service = MoveRecoveryService::new(&engine, &journals);
        let before = engine.delete_calls.load(Ordering::SeqCst);
        assert_eq!(service.recover_claimed("leased-recovery", &leases, "worker-b", 10_100, 5_000).unwrap(),
            MoveRecoveryLeaseOutcome::Busy);
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), before);
        assert!(leases.release(&competing).unwrap());
        let outcome = service.recover_claimed("leased-recovery", &leases, "worker-b", 10_200, 5_000).unwrap();
        let MoveRecoveryLeaseOutcome::Recovered { lease, attempt } = outcome else {
            panic!("expected leased recovery")
        };
        assert_eq!(lease.fencing_token, 2);
        assert_eq!(lease.owner_id, "worker-b");
        assert!(engine.observed_fencing.lock().unwrap().iter().any(|fence| fence.as_ref().is_some_and(|f| f.scope == "leased-recovery" && f.token == 2)),
            "claimed recovery must pass its lease fencing token to the source provider");
        assert!(matches!(*attempt, MoveRecoveryAttempt::Completed { journal_removed: true, .. }));
        assert!(journals.list_pending().unwrap().is_empty());
    }


    #[test]
    fn claimed_recovery_fails_closed_when_source_provider_lacks_fencing() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![2, 4, 6]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let journals = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &journals, "no-fencing-provider", source, destination).unwrap()
        else { panic!("expected persisted pending move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        engine.supports_fencing.store(false, Ordering::SeqCst);
        let leases = InMemoryMoveRecoveryLeaseStore::default();
        let before = engine.delete_calls.load(Ordering::SeqCst);
        let outcome = MoveRecoveryService::new(&engine, &journals)
            .recover_claimed("no-fencing-provider", &leases, "worker", 20_000, 5_000)
            .unwrap();
        let MoveRecoveryLeaseOutcome::Recovered { attempt, .. } = outcome else {
            panic!("expected a completed recovery attempt envelope")
        };
        assert!(matches!(*attempt, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), before);
        assert!(journals.load_pending("no-fencing-provider").unwrap().is_some());
    }


    #[test]
    fn inspection_is_read_only_and_marks_in_progress_provider_work() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![3, 4, 5]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(pending) =
            move_resource_content_managed(&engine, &store, "inspect-progress", source, destination).unwrap()
        else { panic!("expected persisted move") };
        let calls_before = engine.delete_calls.load(Ordering::SeqCst);
        engine.set_status(provider::ProviderOperationStatus::InProgress);
        let inspected = inspect_pending_moves(&engine, &store).unwrap();
        assert_eq!(inspected.len(), 1);
        assert_eq!(inspected[0].eligibility, MoveRecoveryEligibility::AwaitingProvider);
        assert!(inspected[0].destination_verified);
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), calls_before);
        engine.fail_delete.store(false, Ordering::SeqCst);
        let recovered = recover_pending_moves(&engine, &store).unwrap();
        assert!(matches!(recovered[0].1, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), calls_before);
        assert!(engine.has_resource("source-store", "source"));
        assert_eq!(store.load_pending("inspect-progress").unwrap(), Some(pending.journal));
    }

    #[test]
    fn committed_delete_status_cleans_journal_without_replaying_mutation() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![9, 8, 7]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(pending) =
            move_resource_content_managed(&engine, &store, "inspect-committed", source.clone(), destination).unwrap()
        else { panic!("expected persisted move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        let mut delete = ExecutionPlan::new();
        delete.push(source_delete_operation(&pending.journal, None));
        engine.execute(&delete).unwrap();
        engine.set_status(provider::ProviderOperationStatus::Committed(
            provider::ProviderExecutionOutput::resources([source.clone()])
        ));
        let calls_before = engine.delete_calls.load(Ordering::SeqCst);
        let inspected = inspect_pending_moves(&engine, &store).unwrap();
        assert_eq!(inspected[0].eligibility, MoveRecoveryEligibility::SourceDeletionCommitted);
        let recovered = recover_pending_moves(&engine, &store).unwrap();
        assert!(matches!(recovered[0].1, MoveRecoveryAttempt::Completed { journal_removed: true, .. }));
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), calls_before);
        assert!(!engine.has_resource("source-store", "source"));
        assert!(store.list_pending().unwrap().is_empty());
    }

    #[test]
    fn in_memory_journal_compare_and_swap_rejects_stale_revisions_and_identity_changes() {
        let store = InMemoryMoveJournalStore::default();
        let (source, destination) = resources();
        let original = ResourceMoveJournal {
            schema_version: 1,
            revision: 0,
            operation_id: "revision-cas".into(),
            source,
            destination,
            source_provider: "source-store".into(),
            destination_provider: "archive-store".into(),
            bytes: 3,
            media_type: Some("application/octet-stream".into()),
            content_fingerprint: 0x1234,
            state: ResourceMoveState::SourceDeletionPending,
        };
        store.save_pending(&original).unwrap();
        let mut next = original.clone();
        next.revision = 1;
        assert!(store.compare_and_swap_pending("revision-cas", 0, Some(&next)).unwrap());
        assert!(!store.compare_and_swap_pending("revision-cas", 0, None).unwrap());
        let mut tampered = next.clone();
        tampered.bytes += 1;
        tampered.revision = 2;
        assert!(store.compare_and_swap_pending("revision-cas", 1, Some(&tampered)).is_err());
        assert_eq!(store.load_pending("revision-cas").unwrap(), Some(next));
    }

    #[test]
    fn concurrent_recovery_from_the_same_snapshot_has_one_cleanup_winner() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let (source, destination) = resources();
        let engine = Arc::new(SagaEngine::new(source.clone(), destination.clone(), vec![1, 3, 5]));
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = Arc::new(InMemoryMoveJournalStore::default());
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(engine.as_ref(), store.as_ref(), "concurrent-recovery",
                source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        let snapshot = inspect_pending_moves(engine.as_ref(), store.as_ref()).unwrap().remove(0);
        let barrier = Arc::new(Barrier::new(2));
        let workers = (0..2).map(|_| {
            let engine = engine.clone();
            let store = store.clone();
            let barrier = barrier.clone();
            let inspection = snapshot.clone();
            thread::spawn(move || {
                barrier.wait();
                reconcile_move_inspection(engine.as_ref(), store.as_ref(), inspection)
            })
        }).collect::<Vec<_>>();
        let attempts = workers.into_iter().map(|worker| worker.join().unwrap().1).collect::<Vec<_>>();
        assert_eq!(attempts.iter().filter(|attempt|
            matches!(attempt, MoveRecoveryAttempt::Completed { journal_removed: true, .. })
        ).count(), 1);
        assert!(store.load_pending("concurrent-recovery").unwrap().is_none());
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn recovery_does_not_remove_a_journal_that_changed_after_inspection() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![5, 6, 7]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &store, "stale-cleanup", source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        let inspection = inspect_pending_moves(&engine, &store).unwrap().remove(0);
        let mut replacement = inspection.journal.clone();
        replacement.revision += 1;
        assert!(store.compare_and_swap_pending("stale-cleanup", inspection.journal.revision, Some(&replacement)).unwrap());
        let (_, attempt) = reconcile_move_inspection(&engine, &store, inspection);
        assert!(matches!(attempt, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(store.load_pending("stale-cleanup").unwrap(), Some(replacement));
    }

    #[test]
    fn recovery_service_targets_one_operation_and_reports_batch_totals() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![2, 4, 6]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        for id in ["service-one", "service-two"] {
            let ManagedMoveOutcome::PendingPersisted(_) =
                move_resource_content_managed(&engine, &store, id, source.clone(), destination.clone()).unwrap()
            else { panic!("expected persisted move") };
        }
        engine.fail_delete.store(false, Ordering::SeqCst);
        let service = MoveRecoveryService::new(&engine, &store);
        assert!(service.inspect("missing").unwrap().is_none());
        let inspected = service.inspect("service-one").unwrap().unwrap();
        assert_eq!(inspected.operation_id, "service-one");
        let recovered = service.recover("service-one").unwrap().unwrap();
        assert!(matches!(recovered.1, MoveRecoveryAttempt::Completed { journal_removed: true, .. }));
        assert!(store.load_pending("service-one").unwrap().is_none());
        assert!(store.load_pending("service-two").unwrap().is_some());
        engine.set_status(provider::ProviderOperationStatus::InProgress);
        let report = service.recover_all().unwrap();
        assert_eq!(report.inspected, 1);
        assert_eq!(report.completed, 0);
        assert_eq!(report.still_pending, 1);
        assert_eq!(report.journal_removal_failed, 0);
        assert_eq!(report.attempts.len(), 1);
        assert!(matches!(report.attempts[0].1, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(store.list_pending().unwrap().len(), 1);
    }

    #[test]
    fn maintenance_facade_inspects_and_recovers_moves_with_operation_audit_history() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![8, 6, 4]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &store, "facade-recovery", source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.fail_delete.store(false, Ordering::SeqCst);

        let service = crate::MoveJournalMaintenanceService::new(&store)
            .with_recovery_engine(&engine)
            .with_audit_history(8);
        let inspection = service.inspect_recovery("facade-recovery").unwrap().unwrap();
        assert_eq!(inspection.eligibility, MoveRecoveryEligibility::SafeToResume);
        assert!(service.audit_events(Some("facade-recovery"), 10).iter()
            .any(|event| event.action == "inspect_recovery"));

        let recovered = service.recover_operation("facade-recovery").unwrap().unwrap();
        assert!(matches!(recovered.1, MoveRecoveryAttempt::Completed { journal_removed: true, .. }));
        assert!(store.load_pending("facade-recovery").unwrap().is_none());
        let events = service.audit_events(Some("facade-recovery"), 10);
        assert_eq!(events.iter().filter(|event| event.action == "inspect_recovery").count(), 1);
        assert_eq!(events.iter().filter(|event| event.action == "recover_operation").count(), 1);
        assert!(events.iter().all(|event| event.event_version == crate::JOURNAL_MAINTENANCE_EVENT_VERSION));
    }

    #[test]
    fn recovery_preflight_uses_the_same_idempotency_key_as_the_delete() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![4, 5, 6]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &store, "inspect-key", source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.fail_delete.store(false, Ordering::SeqCst);
        let before = engine.observed_idempotency.lock().unwrap().len();
        let _ = inspect_pending_moves(&engine, &store).unwrap();
        let observed = engine.observed_idempotency.lock().unwrap();
        let recovery_keys = &observed[before..];
        assert!(recovery_keys.iter().any(|(kind, key)|
            *kind == OperationKind::Delete && key.as_deref() == Some("inspect-key:source-delete")
        ), "recovery preflight must validate the exact delete idempotency key: {recovery_keys:?}");
    }

    #[test]
    fn committed_status_must_confirm_the_journaled_source_identity() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![7, 7, 7]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &store, "inspect-wrong-commit", source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.set_status(provider::ProviderOperationStatus::Committed(
            provider::ProviderExecutionOutput::default()
        ));
        let inspected = inspect_pending_moves(&engine, &store).unwrap();
        assert_eq!(inspected[0].eligibility, MoveRecoveryEligibility::Blocked);
        assert!(inspected[0].reason.as_deref().unwrap().contains("without confirming"));
        let before = engine.delete_calls.load(Ordering::SeqCst);
        let recovered = recover_pending_moves(&engine, &store).unwrap();
        assert!(matches!(recovered[0].1, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), before);
        assert_eq!(store.list_pending().unwrap().len(), 1);
        assert!(engine.has_resource("source-store", "source"));
    }

    #[test]
    fn destination_mismatch_blocks_recovery_before_source_delete() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![1, 1, 2]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let store = InMemoryMoveJournalStore::default();
        let ManagedMoveOutcome::PendingPersisted(_) =
            move_resource_content_managed(&engine, &store, "inspect-corrupt-destination", source, destination).unwrap()
        else { panic!("expected persisted move") };
        engine.stores.lock().unwrap().get_mut("archive-store").unwrap()
            .payloads.get_mut("destination").unwrap().bytes = vec![0, 0, 0];
        engine.fail_delete.store(false, Ordering::SeqCst);
        let calls_before = engine.delete_calls.load(Ordering::SeqCst);
        let inspected = inspect_pending_moves(&engine, &store).unwrap();
        assert_eq!(inspected[0].eligibility, MoveRecoveryEligibility::DestinationNotVerified);
        let recovered = recover_pending_moves(&engine, &store).unwrap();
        assert!(matches!(recovered[0].1, MoveRecoveryAttempt::StillPending(_)));
        assert_eq!(engine.delete_calls.load(Ordering::SeqCst), calls_before);
        assert!(engine.has_resource("source-store", "source"));
        assert_eq!(store.list_pending().unwrap().len(), 1);
    }

    #[test]
    fn journal_store_rejects_reusing_operation_id_for_another_move() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![1]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let ResourceMoveOutcome::SourceRetained(pending) =
            move_resource_content(&engine, "collision-001", source.clone(), destination).unwrap()
        else { panic!("expected pending move") };
        let store = InMemoryMoveJournalStore::default();
        store.save_pending(&pending.journal).unwrap();
        let mut conflicting = pending.journal.clone();
        conflicting.bytes += 1;
        assert!(store.save_pending(&conflicting).is_err());
        assert_eq!(store.load_pending("collision-001").unwrap(), Some(pending.journal));
    }

    #[test]
    fn recovery_leases_exclude_live_owners_and_issue_monotonic_fencing_tokens() {
        let store = InMemoryMoveRecoveryLeaseStore::default();
        let first = store.acquire("move-1", "worker-a", 1_000, 500).unwrap().unwrap();
        assert_eq!(first.fencing_token, 1);
        assert!(store.acquire("move-1", "worker-b", 1_100, 500).unwrap().is_none());
        let renewed = store.renew(&first, 1_200, 800).unwrap().unwrap();
        assert_eq!(renewed.expires_at_unix_ms, 2_000);
        assert!(store.acquire("move-1", "worker-b", 1_999, 100).unwrap().is_none());
        assert!(store.acquire("move-1", "worker-b", 2_000, 100).unwrap().is_some_and(|lease| lease.fencing_token == 2));
    }

    #[test]
    fn expired_or_superseded_recovery_lease_cannot_renew_or_release_successor() {
        let store = InMemoryMoveRecoveryLeaseStore::default();
        let first = store.acquire("move-2", "worker-a", 100, 50).unwrap().unwrap();
        assert!(store.renew(&first, 150, 100).unwrap().is_none());
        let second = store.acquire("move-2", "worker-b", 150, 100).unwrap().unwrap();
        assert_eq!(second.fencing_token, 2);
        assert!(!store.release(&first).unwrap());
        assert!(store.renew(&first, 160, 100).unwrap().is_none());
        assert!(store.release(&second).unwrap());
        let third = store.acquire("move-2", "worker-c", 170, 100).unwrap().unwrap();
        assert_eq!(third.fencing_token, 3);
    }

    #[test]
    fn recovery_rejects_tampered_provider_ownership_before_deletion() {
        let (source, destination) = resources();
        let engine = SagaEngine::new(source.clone(), destination.clone(), vec![6, 7]);
        engine.fail_delete.store(true, Ordering::SeqCst);
        let ResourceMoveOutcome::SourceRetained(pending) =
            move_resource_content(&engine, "tampered-001", source.clone(), destination).unwrap()
        else { panic!("expected pending move") };
        let mut journal = pending.journal;
        journal.source_provider = "attacker-controlled-provider".into();
        engine.fail_delete.store(false, Ordering::SeqCst);
        let outcome = resume_resource_move(&engine, journal);
        let ResourceMoveOutcome::SourceRetained(retained) = outcome else {
            panic!("tampered journal must not complete");
        };
        assert!(retained.reason.contains("does not match source resource ownership"));
        assert!(engine.has_resource("source-store", "source"));
    }

}
