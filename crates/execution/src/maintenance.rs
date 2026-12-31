//! Storage-neutral journal maintenance contracts and host facade.
//!
//! Concrete adapters own their locators and persistence format. Hosts interact
//! with these types without depending on filesystem paths or JSON records.

use crate::MoveJournalStore;
use anyhow::Result;
use std::{collections::VecDeque, panic::{catch_unwind, AssertUnwindSafe}, sync::{Arc, Mutex}, time::{Duration, Instant}};

/// Storage-independent classification of a persisted journal record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalRecordState {
    Current,
    NeedsMigration,
    UnsupportedSchema,
    Malformed,
    InvalidRecord,
}

/// One record returned by a read-only maintenance inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRecordInspection {
    pub operation_id: Option<String>,
    /// Adapter-defined opaque locator; never interpreted by the host.
    pub locator: String,
    pub schema_version: Option<u64>,
    pub state: JournalRecordState,
    pub size_bytes: u64,
    pub modified_unix_ms: Option<u128>,
    pub detail: Option<String>,
}

/// Aggregate result of inspecting all persisted journal records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalInspectionReport {
    pub records: Vec<JournalRecordInspection>,
}

/// One validated migration path for a persisted record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationPlan {
    pub operation_id: String,
    pub from_version: u32,
    pub to_version: u32,
    pub steps: Vec<(u32, u32)>,
}

/// A record that cannot be safely migrated by the selected adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationBlock {
    pub operation_id: Option<String>,
    pub locator: String,
    pub detail: String,
}

/// Read-only preview of the migrations available to this store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalMigrationPreviewReport {
    pub migratable: Vec<JournalMigrationPlan>,
    pub already_current: Vec<String>,
    pub blocked: Vec<JournalMigrationBlock>,
}

/// Result of migrating one persisted journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationResult {
    pub operation_id: String,
    pub original_version: u32,
    pub current_version: u32,
    pub applied: Vec<(u32, u32)>,
    pub backup_id: Option<String>,
}

/// Per-record failure from a batch migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationFailure {
    pub operation_id: Option<String>,
    pub locator: String,
    pub detail: String,
}

/// Aggregate result from a store-wide migration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalMigrationBatchReport {
    pub migrated: Vec<JournalMigrationResult>,
    pub already_current: Vec<String>,
    pub failed: Vec<JournalMigrationFailure>,
}

/// Adapter-neutral description of a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalBackupDescriptor {
    pub operation_id: String,
    pub schema_version: u32,
    /// Opaque adapter-owned identifier accepted by restore operations.
    pub backup_id: String,
    pub size_bytes: u64,
    pub modified_unix_ms: Option<u128>,
}

/// Policy for conservative backup retention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalBackupRetentionPolicy {
    pub keep_per_operation: usize,
    pub minimum_age: Duration,
}

/// Outcome of backup pruning, expressed using opaque backup identifiers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalBackupPruneReport {
    pub examined: usize,
    pub removed: Vec<String>,
    pub retained: Vec<String>,
    pub skipped_unverified: Vec<String>,
}

/// Result of restoring a backup while preserving the previous active record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalBackupRestoreReport {
    pub operation_id: String,
    pub restored_schema_version: u32,
    pub backup_id: String,
    pub preserved_active_id: Option<String>,
}

/// Individually discoverable maintenance operations supported by a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JournalMaintenanceCapability {
    Inspect,
    MigrationPreview,
    MigrateOne,
    MigrateAll,
    BackupInventory,
    BackupRestore,
    BackupPrune,
}

/// Versioned capability declaration returned to hosts before dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMaintenanceCapabilities {
    pub contract_version: u32,
    pub operations: Vec<JournalMaintenanceCapability>,
}

impl Default for JournalMaintenanceCapabilities {
    fn default() -> Self {
        Self { contract_version: 1, operations: Vec::new() }
    }
}

impl JournalMaintenanceCapabilities {
    pub fn supports(&self, capability: JournalMaintenanceCapability) -> bool {
        self.operations.contains(&capability)
    }
}

/// Optional maintenance capabilities for a host-owned move journal store.
///
/// Defaults fail closed, preserving compatibility for existing journal stores
/// that implement persistence but do not expose maintenance operations.
pub trait MoveJournalMaintenance: MoveJournalStore {
    fn capabilities(&self) -> JournalMaintenanceCapabilities {
        JournalMaintenanceCapabilities::default()
    }

    fn inspect_records(&self) -> Result<JournalInspectionReport> {
        anyhow::bail!("journal store does not support maintenance inspection")
    }

    fn migrate_operation(&self, _operation_id: &str) -> Result<JournalMigrationResult> {
        anyhow::bail!("journal store does not support schema migration")
    }

    fn migrate_all(&self) -> Result<JournalMigrationBatchReport> {
        anyhow::bail!("journal store does not support batch schema migration")
    }

    fn preview_migrations(&self) -> Result<JournalMigrationPreviewReport> {
        anyhow::bail!("journal store does not support migration previews")
    }

    fn list_backups(&self) -> Result<Vec<JournalBackupDescriptor>> {
        anyhow::bail!("journal store does not support backup inventory")
    }

    fn restore_backup(&self, _operation_id: &str, _backup_id: &str) -> Result<JournalBackupRestoreReport> {
        anyhow::bail!("journal store does not support backup restoration")
    }

    fn prune_backups(&self, _policy: JournalBackupRetentionPolicy) -> Result<JournalBackupPruneReport> {
        anyhow::bail!("journal store does not support backup retention")
    }
}

impl MoveJournalMaintenance for crate::InMemoryMoveJournalStore {}

/// Result classification emitted by the maintenance service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalMaintenanceOutcome { Succeeded, Partial, Failed }

/// Aggregate counters attached to batch maintenance events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JournalMaintenanceBatchCounts {
    pub completed: usize,
    pub unchanged: usize,
    pub failed: usize,
    pub blocked: usize,
}

/// Version of the host-facing maintenance event contract.
pub const JOURNAL_MAINTENANCE_EVENT_VERSION: u32 = 1;

/// Structured, storage-neutral audit event for a maintenance operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMaintenanceEvent {
    pub event_version: u32,
    pub action: String,
    pub operation_id: Option<String>,
    pub outcome: JournalMaintenanceOutcome,
    pub duration_ms: u128,
    pub detail: Option<String>,
    pub batch: Option<JournalMaintenanceBatchCounts>,
}

/// Host-supplied observer. Panics are isolated from maintenance results.
pub trait JournalMaintenanceEventSink: Send + Sync {
    fn record(&self, event: &JournalMaintenanceEvent);
}

impl<F> JournalMaintenanceEventSink for F
where F: Fn(&JournalMaintenanceEvent) + Send + Sync {
    fn record(&self, event: &JournalMaintenanceEvent) { self(event); }
}

/// Host-facing maintenance facade over an injected journal implementation.
///
/// This facade deliberately has no filesystem, database, or serialization
/// dependency. A host may replace the underlying store without changing its
/// maintenance workflows.
pub struct MoveJournalMaintenanceService<'a> {
    store: &'a dyn MoveJournalMaintenance,
    event_sink: Option<Arc<dyn JournalMaintenanceEventSink>>,
    audit_history: Option<(usize, Arc<Mutex<VecDeque<JournalMaintenanceEvent>>>)>,
    recovery_engine: Option<&'a dyn crate::ExecutionEngine>,
}

impl<'a> MoveJournalMaintenanceService<'a> {
    pub fn new(store: &'a dyn MoveJournalMaintenance) -> Self {
        Self { store, event_sink: None, audit_history: None, recovery_engine: None }
    }

    /// Attach a host-owned audit observer without coupling the store to logging.
    pub fn with_event_sink(mut self, sink: Arc<dyn JournalMaintenanceEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// Enable bounded, process-local audit history. Durable audit retention remains host-owned.
    pub fn with_audit_history(mut self, capacity: usize) -> Self {
        self.audit_history = Some((capacity, Arc::new(Mutex::new(VecDeque::with_capacity(capacity)))));
        self
    }

    /// Attach an execution engine to expose the move saga recovery service.
    pub fn with_recovery_engine(mut self, engine: &'a dyn crate::ExecutionEngine) -> Self {
        self.recovery_engine = Some(engine);
        self
    }

    /// Return the newest audit events, optionally restricted to one operation.
    /// Results are returned in chronological order.
    pub fn audit_events(&self, operation_id: Option<&str>, limit: usize) -> Vec<JournalMaintenanceEvent> {
        let Some((_, history)) = &self.audit_history else { return Vec::new() };
        if limit == 0 { return Vec::new(); }
        let Ok(history) = history.lock() else { return Vec::new() };
        history.iter()
            .filter(|event| operation_id.is_none_or(|id| event.operation_id.as_deref() == Some(id)))
            .rev()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    fn finish<T>(&self, action: &str, operation_id: Option<&str>, started: Instant,
        result: Result<T>, batch: Option<JournalMaintenanceBatchCounts>) -> Result<T> {
        if self.event_sink.is_some() || self.audit_history.is_some() {
            let event = match &result {
                Ok(_) => JournalMaintenanceEvent {
                    event_version: JOURNAL_MAINTENANCE_EVENT_VERSION,
                    action: action.to_owned(),
                    operation_id: operation_id.map(str::to_owned),
                    outcome: if batch.is_some_and(|counts| counts.failed > 0 || counts.blocked > 0) {
                        JournalMaintenanceOutcome::Partial
                    } else { JournalMaintenanceOutcome::Succeeded },
                    duration_ms: started.elapsed().as_millis(),
                    detail: None,
                    batch,
                },
                Err(error) => JournalMaintenanceEvent {
                    event_version: JOURNAL_MAINTENANCE_EVENT_VERSION,
                    action: action.to_owned(),
                    operation_id: operation_id.map(str::to_owned),
                    outcome: JournalMaintenanceOutcome::Failed,
                    duration_ms: started.elapsed().as_millis(),
                    detail: Some(format!("{error:#}")),
                    batch,
                },
            };
            if let Some((capacity, history)) = &self.audit_history {
                if *capacity > 0 {
                    if let Ok(mut history) = history.lock() {
                        history.push_back(event.clone());
                        while history.len() > *capacity { history.pop_front(); }
                    }
                }
            }
            if let Some(sink) = &self.event_sink {
                let _ = catch_unwind(AssertUnwindSafe(|| sink.record(&event)));
            }
        }
        result
    }

    /// Inspect one pending move using the injected engine; never replays mutations.
    pub fn inspect_recovery(&self, operation_id: &str) -> Result<Option<crate::MoveRecoveryInspection>> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "operation identifier cannot be empty");
        let started = Instant::now();
        let result = match self.recovery_engine {
            Some(engine) => crate::MoveRecoveryService::new(engine, self.store).inspect(operation_id),
            None => anyhow::bail!("move recovery requires an injected execution engine"),
        };
        self.finish("inspect_recovery", Some(operation_id), started, result, None)
    }

    /// Inspect every pending move without executing source deletion.
    pub fn inspect_all_recoveries(&self) -> Result<Vec<crate::MoveRecoveryInspection>> {
        let started = Instant::now();
        let result = match self.recovery_engine {
            Some(engine) => crate::MoveRecoveryService::new(engine, self.store).inspect_all(),
            None => anyhow::bail!("move recovery requires an injected execution engine"),
        };
        let counts = result.as_ref().ok().map(|items| JournalMaintenanceBatchCounts {
            completed: items.iter().filter(|item| item.eligibility == crate::MoveRecoveryEligibility::SourceDeletionCommitted).count(),
            unchanged: items.iter().filter(|item| item.eligibility == crate::MoveRecoveryEligibility::SafeToResume).count(),
            failed: items.iter().filter(|item| matches!(item.eligibility, crate::MoveRecoveryEligibility::Blocked | crate::MoveRecoveryEligibility::InvalidJournal)).count(),
            blocked: items.iter().filter(|item| matches!(item.eligibility, crate::MoveRecoveryEligibility::AwaitingProvider | crate::MoveRecoveryEligibility::DestinationNotVerified | crate::MoveRecoveryEligibility::PreflightRejected)).count(),
        });
        self.finish("inspect_all_recoveries", None, started, result, counts)
    }

    /// Recover exactly one operation; unrelated pending journals are untouched.
    pub fn recover_operation(&self, operation_id: &str) -> Result<Option<(String, crate::MoveRecoveryAttempt)>> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "operation identifier cannot be empty");
        let started = Instant::now();
        let result = match self.recovery_engine {
            Some(engine) => crate::MoveRecoveryService::new(engine, self.store).recover(operation_id),
            None => anyhow::bail!("move recovery requires an injected execution engine"),
        };
        let counts = result.as_ref().ok().and_then(|attempt| attempt.as_ref()).map(|(_, attempt)| {
            let completed = if matches!(attempt, crate::MoveRecoveryAttempt::Completed { .. }) { 1 } else { 0 };
            let failed = if matches!(attempt, crate::MoveRecoveryAttempt::StillPending(_)) { 1 } else { 0 };
            let blocked = if matches!(attempt, crate::MoveRecoveryAttempt::JournalRemovalFailed { .. }) { 1 } else { 0 };
            JournalMaintenanceBatchCounts { completed, unchanged: 0, failed, blocked }
        });
        self.finish("recover_operation", Some(operation_id), started, result, counts)
    }

    /// Recover all pending move operations and return the service aggregate report.
    pub fn recover_all(&self) -> Result<crate::MoveRecoveryReport> {
        let started = Instant::now();
        let result = match self.recovery_engine {
            Some(engine) => crate::MoveRecoveryService::new(engine, self.store).recover_all(),
            None => anyhow::bail!("move recovery requires an injected execution engine"),
        };
        let counts = result.as_ref().ok().map(|report| JournalMaintenanceBatchCounts {
            completed: report.completed, unchanged: 0, failed: report.still_pending,
            blocked: report.journal_removal_failed,
        });
        self.finish("recover_all", None, started, result, counts)
    }

    pub fn capabilities(&self) -> JournalMaintenanceCapabilities {
        self.store.capabilities()
    }

    pub fn inspect(&self) -> Result<JournalInspectionReport> {
        let started = Instant::now();
        self.finish("inspect", None, started, self.store.inspect_records(), None)
    }

    pub fn verify(&self) -> Result<JournalInspectionReport> {
        let started = Instant::now();
        self.finish("verify", None, started, self.store.inspect_records(), None)
    }

    /// Inspect one operation without requiring callers to filter adapter data.
    pub fn inspect_operation(&self, operation_id: &str) -> Result<Option<JournalRecordInspection>> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "operation identifier cannot be empty");
        let started = Instant::now();
        let result = self.store.inspect_records().map(|report| report.records.into_iter()
            .find(|record| record.operation_id.as_deref() == Some(operation_id)));
        self.finish("inspect_operation", Some(operation_id), started, result, None)
    }

    /// Verify one operation's persisted record. A missing operation is explicit.
    pub fn verify_operation(&self, operation_id: &str) -> Result<JournalRecordInspection> {
        let started = Instant::now();
        let result = self.store.inspect_records().and_then(|report| {
            let record = report.records.into_iter()
                .find(|record| record.operation_id.as_deref() == Some(operation_id))
                .ok_or_else(|| anyhow::anyhow!("journal '{operation_id}' does not exist"))?;
            anyhow::ensure!(record.state == JournalRecordState::Current,
                "journal '{operation_id}' is not valid at the current schema: {:?}", record.state);
            Ok(record)
        });
        self.finish("verify_operation", Some(operation_id), started, result, None)
    }

    /// Preview only the migration path for one operation.
    pub fn preview_migration(&self, operation_id: &str) -> Result<Option<JournalMigrationPlan>> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "operation identifier cannot be empty");
        let started = Instant::now();
        let result = self.store.preview_migrations().map(|report| report.migratable.into_iter()
            .find(|plan| plan.operation_id == operation_id));
        self.finish("preview_migration", Some(operation_id), started, result, None)
    }

    pub fn migrate(&self, operation_id: &str) -> Result<JournalMigrationResult> {
        let started = Instant::now();
        self.finish("migrate", Some(operation_id), started, self.store.migrate_operation(operation_id), None)
    }

    pub fn migrate_all(&self) -> Result<JournalMigrationBatchReport> {
        let started = Instant::now();
        let result = self.store.migrate_all();
        let counts = result.as_ref().ok().map(|report| JournalMaintenanceBatchCounts {
            completed: report.migrated.len(), unchanged: report.already_current.len(), failed: report.failed.len(), blocked: 0,
        });
        self.finish("migrate_all", None, started, result, counts)
    }

    pub fn preview_migrations(&self) -> Result<JournalMigrationPreviewReport> {
        let started = Instant::now();
        self.finish("preview_migrations", None, started, self.store.preview_migrations(), None)
    }

    pub fn list_backups(&self) -> Result<Vec<JournalBackupDescriptor>> {
        let started = Instant::now();
        self.finish("list_backups", None, started, self.store.list_backups(), None)
    }

    pub fn restore_backup(&self, operation_id: &str, backup_id: &str) -> Result<JournalBackupRestoreReport> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "operation identifier cannot be empty");
        anyhow::ensure!(!backup_id.trim().is_empty(), "backup identifier cannot be empty");
        let started = Instant::now();
        self.finish("restore_backup", Some(operation_id), started, self.store.restore_backup(operation_id, backup_id), None)
    }

    pub fn prune_backups(&self, policy: JournalBackupRetentionPolicy) -> Result<JournalBackupPruneReport> {
        let started = Instant::now();
        let result = self.store.prune_backups(policy);
        let counts = result.as_ref().ok().map(|report| JournalMaintenanceBatchCounts {
            completed: report.removed.len(), unchanged: report.retained.len(), failed: 0, blocked: report.skipped_unverified.len(),
        });
        self.finish("prune_backups", None, started, result, counts)
    }
}
