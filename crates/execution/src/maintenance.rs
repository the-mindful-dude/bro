//! Storage-neutral journal maintenance contracts and host facade.
//!
//! Concrete adapters own their locators and persistence format. Hosts interact
//! with these types without depending on filesystem paths or JSON records.

use crate::MoveJournalStore;
use anyhow::Result;
use std::{panic::{catch_unwind, AssertUnwindSafe}, sync::Arc, time::{Duration, Instant}};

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

    fn restore_backup(&self, _operation_id: &str, _schema_version: u32) -> Result<JournalBackupRestoreReport> {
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
}

impl<'a> MoveJournalMaintenanceService<'a> {
    pub fn new(store: &'a dyn MoveJournalMaintenance) -> Self {
        Self { store, event_sink: None }
    }

    /// Attach a host-owned audit observer without coupling the store to logging.
    pub fn with_event_sink(mut self, sink: Arc<dyn JournalMaintenanceEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    fn finish<T>(&self, action: &str, operation_id: Option<&str>, started: Instant,
        result: Result<T>, batch: Option<JournalMaintenanceBatchCounts>) -> Result<T> {
        if let Some(sink) = &self.event_sink {
            let event = match &result {
                Ok(_) => JournalMaintenanceEvent { event_version: JOURNAL_MAINTENANCE_EVENT_VERSION, action: action.to_owned(),
                    operation_id: operation_id.map(str::to_owned),
                    outcome: if batch.is_some_and(|counts| counts.failed > 0 || counts.blocked > 0) {
                        JournalMaintenanceOutcome::Partial
                    } else { JournalMaintenanceOutcome::Succeeded },
                    duration_ms: started.elapsed().as_millis(), detail: None, batch },
                Err(error) => JournalMaintenanceEvent { event_version: JOURNAL_MAINTENANCE_EVENT_VERSION, action: action.to_owned(),
                    operation_id: operation_id.map(str::to_owned), outcome: JournalMaintenanceOutcome::Failed,
                    duration_ms: started.elapsed().as_millis(), detail: Some(format!("{error:#}")), batch },
            };
            let _ = catch_unwind(AssertUnwindSafe(|| sink.record(&event)));
        }
        result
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

    pub fn restore_backup(&self, operation_id: &str, schema_version: u32) -> Result<JournalBackupRestoreReport> {
        let started = Instant::now();
        self.finish("restore_backup", Some(operation_id), started, self.store.restore_backup(operation_id, schema_version), None)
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
