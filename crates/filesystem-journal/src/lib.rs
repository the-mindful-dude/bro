//! Durable filesystem adapter for host-owned execution recovery journals.
//!
//! The execution crate owns the journal contract; this crate owns the choice
//! to persist those records as local JSON files.

use anyhow::{Context, bail};
use execution::{
    JournalBackupDescriptor, JournalBackupPruneReport as HostBackupPruneReport,
    JournalBackupRetentionPolicy, JournalBackupRestoreReport as HostBackupRestoreReport,
    JournalInspectionReport as HostInspectionReport, JournalMaintenanceCapabilities, JournalMaintenanceCapability,
    JournalMigrationBatchReport as HostMigrationBatchReport,
    JournalMigrationBlock, JournalMigrationFailure as HostMigrationFailure, JournalMigrationPlan,
    JournalMigrationPreviewReport as HostMigrationPreviewReport, JournalMigrationResult as HostMigrationResult,
    JournalRecordInspection, JournalRecordState, MoveJournalMaintenance, MoveJournalStore,
    MoveRecoveryLease, MoveRecoveryLeaseStore, ResourceMoveJournal,
};
use fs2::FileExt;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Test-only process crash injection at durable publication boundaries.
/// Activated only by an explicit child-process environment setting.
fn publication_crash_point(stage: &str) {
    if std::env::var("BRO_JOURNAL_CRASH_AT").as_deref() == Ok(stage) {
        std::process::abort();
    }
}


/// Current on-disk move-journal schema understood by this adapter.
pub const CURRENT_JOURNAL_SCHEMA_VERSION: u32 = 1;
/// Schema migration failure with explicit source and destination versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationError { pub from_version: u32, pub to_version: u32, pub detail: String }
impl std::fmt::Display for JournalMigrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "journal migration {} -> {} failed: {}", self.from_version, self.to_version, self.detail)
    }
}
impl std::error::Error for JournalMigrationError {}

type JournalMigrationFn = fn(serde_json::Value) -> Result<serde_json::Value, String>;
type JournalMigrationMap = std::collections::BTreeMap<u32, JournalMigrationFn>;

/// Ordered migration functions keyed by their source schema version.
#[derive(Debug, Clone, Default)]
pub struct JournalMigrationRegistry {
    migrations: JournalMigrationMap,
}
impl JournalMigrationRegistry {
    /// Register a migration from `version` to `version + 1`.
    pub fn register(&mut self, version: u32, migration: fn(serde_json::Value) -> Result<serde_json::Value, String>) -> anyhow::Result<()> {
        anyhow::ensure!(version < CURRENT_JOURNAL_SCHEMA_VERSION, "migration source version must be older than current schema");
        anyhow::ensure!(!self.migrations.contains_key(&version), "migration from schema version {version} is already registered");
        self.migrations.insert(version, migration);
        Ok(())
    }
    fn migrate(&self, mut value: serde_json::Value, mut version: u32) -> anyhow::Result<(serde_json::Value, Vec<(u32, u32)>)> {
        let mut applied = Vec::new();
        while version < CURRENT_JOURNAL_SCHEMA_VERSION {
            let migration = self.migrations.get(&version).ok_or_else(|| anyhow::Error::new(JournalMigrationError { from_version: version, to_version: version + 1, detail: "no migration is registered".into() }))?;
            value = migration(value).map_err(|detail| anyhow::Error::new(JournalMigrationError { from_version: version, to_version: version + 1, detail }))?;
            version += 1;
            let declared = value.get("schema_version").and_then(serde_json::Value::as_u64);
            anyhow::ensure!(declared == Some(u64::from(version)), "migration did not write target schema version {version}");
            applied.push((version - 1, version));
        }
        Ok((value, applied))
    }
}

/// Result of an explicit on-disk schema migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationReport {
    pub operation_id: String, pub original_version: u32, pub current_version: u32,
    pub applied: Vec<(u32, u32)>, pub backup_path: Option<PathBuf>,
}
/// A per-record failure returned by a batch migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationFailure { pub path: PathBuf, pub operation_id: Option<String>, pub detail: String }
/// Aggregate result of scanning and migrating all records in a store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalMigrationBatchReport {
    pub migrated: Vec<JournalMigrationReport>,
    pub already_current: Vec<String>,
    pub failed: Vec<JournalMigrationFailure>,
}

/// Classification of one active journal record during maintenance inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalInspectionState { Current, NeedsMigration, UnsupportedSchema, Malformed, InvalidRecord }
/// Non-mutating inspection result for an active journal record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalInspectionEntry {
    pub operation_id: Option<String>, pub path: PathBuf, pub schema_version: Option<u64>,
    pub state: JournalInspectionState, pub size_bytes: u64, pub modified_unix_ms: Option<u128>, pub detail: Option<String>,
}
/// Aggregate read-only store inspection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalInspectionReport { pub entries: Vec<JournalInspectionEntry> }
/// A migration preview; no journal or backup is modified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalMigrationPreview { pub operation_id: String, pub from_version: u32, pub to_version: u32, pub steps: Vec<(u32, u32)> }
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalMigrationPreviewReport { pub migratable: Vec<JournalMigrationPreview>, pub already_current: Vec<String>, pub blocked: Vec<JournalMigrationFailure> }
/// Metadata for a versioned original-record backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalBackupInfo { pub operation_id: String, pub schema_version: u32, pub path: PathBuf, pub size_bytes: u64, pub modified_unix_ms: Option<u128> }
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalBackupPruneReport { pub examined: usize, pub removed: Vec<PathBuf>, pub retained: Vec<PathBuf>, pub skipped_unverified: Vec<String> }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalBackupRestoreReport { pub operation_id: String, pub restored_schema_version: u32, pub backup_path: PathBuf, pub preserved_active_path: Option<PathBuf> }
fn decode_operation_id(encoded: &str) -> Option<String> {
    let chunks = encoded.as_bytes().chunks_exact(2);
    if !chunks.remainder().is_empty() { return None; }
    let bytes = chunks.map(|pair| {
        let pair = std::str::from_utf8(pair).ok()?;
        u8::from_str_radix(pair, 16).ok()
    }).collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok().filter(|value| !value.trim().is_empty())
}
fn migrate_v0_to_v1(mut value: serde_json::Value) -> Result<serde_json::Value, String> {
    let object = value.as_object_mut().ok_or("journal root must be a JSON object")?;
    object.insert("schema_version".into(), serde_json::Value::from(1));
    object.entry("revision").or_insert(serde_json::Value::from(0));
    Ok(value)
}
fn default_migrations() -> JournalMigrationRegistry {
    let mut registry = JournalMigrationRegistry::default();
    registry.register(0, migrate_v0_to_v1).expect("built-in migration is unique");
    registry
}

/// Classification for a journal record that cannot safely be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalRecordErrorKind {
    /// The record is not valid JSON.
    MalformedJson,
    /// The record declares a schema version this adapter cannot read.
    UnsupportedSchema { found: Option<u64>, supported: u32 },
    /// The decoded operation identity does not match its filename.
    IdentityMismatch,
    /// The record is valid JSON but violates the journal data contract.
    InvalidRecord,
}

/// Structured corruption/compatibility diagnostic for a persisted record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRecordError {
    pub path: PathBuf,
    pub kind: JournalRecordErrorKind,
    pub detail: String,
}

impl std::fmt::Display for JournalRecordError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "move journal '{}' is not readable ({:?}): {}",
            self.path.display(), self.kind, self.detail)
    }
}

impl std::error::Error for JournalRecordError {}


#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct RecoveryLeaseState {
    #[serde(default)]
    next_fencing_token: u64,
    #[serde(default)]
    active: Option<MoveRecoveryLease>,
}

/// A durable local journal store.
///
/// All operations are serialized across processes using an advisory lock file.
/// The configured directory must be writable and must not be modified by
/// untrusted users. The directory is created lazily.
#[derive(Debug, Clone)]
pub struct FilesystemMoveJournalStore {
    directory: PathBuf,
    migrations: JournalMigrationRegistry,
}

impl FilesystemMoveJournalStore {
    /// Create a store rooted at `directory`. No filesystem access occurs yet.
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self { directory: directory.into(), migrations: default_migrations() }
    }

    /// Replace the schema migration registry.
    pub fn with_migrations(mut self, migrations: JournalMigrationRegistry) -> Self {
        self.migrations = migrations;
        self
    }

    /// Return the configured storage directory.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn ensure_directory(&self) -> anyhow::Result<()> {
        fs::create_dir_all(&self.directory)
            .with_context(|| format!("create move journal directory '{}'", self.directory.display()))
    }

    fn lock(&self) -> anyhow::Result<File> {
        self.ensure_directory()?;
        let path = self.directory.join(".store.lock");
        let file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path)
            .with_context(|| format!("open move journal lock '{}'", path.display()))?;
        file.lock_exclusive().with_context(|| format!("lock move journal store '{}'", self.directory.display()))?;
        Ok(file)
    }

    fn record_path(&self, operation_id: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "move journal operation id cannot be empty");
        let encoded = operation_id.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        Ok(self.directory.join(format!("move-{encoded}.json")))
    }

    fn lease_path(&self, operation_id: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(!operation_id.trim().is_empty(), "recovery operation id cannot be empty");
        let encoded = operation_id.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        Ok(self.directory.join(format!("lease-{encoded}.json")))
    }

    fn read_lease_state(&self, path: &Path) -> anyhow::Result<RecoveryLeaseState> {
        if !path.exists() { return Ok(RecoveryLeaseState::default()); }
        let state: RecoveryLeaseState = serde_json::from_reader(BufReader::new(File::open(path)?))
            .with_context(|| format!("read recovery lease state '{}'", path.display()))?;
        Ok(state)
    }

    fn write_lease_state(&self, path: &Path, state: &RecoveryLeaseState) -> anyhow::Result<()> {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = self.directory.join(format!(".lease-{}-{sequence}.tmp", std::process::id()));
        let result = (|| -> anyhow::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
            serde_json::to_writer(&mut file, state).context("serialize recovery lease state")?;
            file.write_all(b"\n")?;
            file.sync_all().context("synchronize recovery lease state")?;
            fs::rename(&temporary, path).context("atomically publish recovery lease state")?;
            self.sync_directory()?;
            Ok(())
        })();
        if result.is_err() { let _ = fs::remove_file(&temporary); }
        result
    }

    fn sync_directory(&self) -> anyhow::Result<()> {
        File::open(&self.directory)
            .with_context(|| format!("open move journal directory '{}' for synchronization", self.directory.display()))?
            .sync_all()
            .with_context(|| format!("synchronize move journal directory '{}'", self.directory.display()))
    }

    fn read_record(&self, path: &Path) -> anyhow::Result<ResourceMoveJournal> {
        let file = File::open(path).with_context(|| format!("open move journal '{}'", path.display()))?;
        let value: serde_json::Value = serde_json::from_reader(BufReader::new(file)).map_err(|error| {
            anyhow::Error::new(JournalRecordError {
                path: path.to_path_buf(),
                kind: JournalRecordErrorKind::MalformedJson,
                detail: error.to_string(),
            })
        })?;
        let found = value.get("schema_version").and_then(serde_json::Value::as_u64);
        if found != Some(u64::from(CURRENT_JOURNAL_SCHEMA_VERSION)) {
            return Err(anyhow::Error::new(JournalRecordError {
                path: path.to_path_buf(),
                kind: JournalRecordErrorKind::UnsupportedSchema {
                    found,
                    supported: CURRENT_JOURNAL_SCHEMA_VERSION,
                },
                detail: "record is preserved; no implicit downgrade or destructive migration is attempted".into(),
            }));
        }
        let journal: ResourceMoveJournal = serde_json::from_value(value).map_err(|error| {
            anyhow::Error::new(JournalRecordError {
                path: path.to_path_buf(),
                kind: JournalRecordErrorKind::InvalidRecord,
                detail: error.to_string(),
            })
        })?;
        if journal.operation_id.trim().is_empty() {
            return Err(anyhow::Error::new(JournalRecordError {
                path: path.to_path_buf(),
                kind: JournalRecordErrorKind::InvalidRecord,
                detail: "stored move journal has an empty operation id".into(),
            }));
        }
        if self.record_path(&journal.operation_id)? != path {
            return Err(anyhow::Error::new(JournalRecordError {
                path: path.to_path_buf(),
                kind: JournalRecordErrorKind::IdentityMismatch,
                detail: format!("record identity '{}' does not match its filename", journal.operation_id),
            }));
        }
        Ok(journal)
    }

    fn record_paths(&self) -> anyhow::Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() { continue; }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("move-") && name.ends_with(".json") { paths.push(entry.path()); }
        }
        paths.sort();
        Ok(paths)
    }

    fn decode_record_path(path: &Path) -> Option<String> {
        path.file_name()?.to_str()?.strip_prefix("move-")?.strip_suffix(".json").and_then(decode_operation_id)
    }

    fn modified_unix_ms(path: &Path) -> anyhow::Result<Option<u128>> {
        let modified = fs::metadata(path)?.modified().ok();
        Ok(modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|duration| duration.as_millis()))
    }

    /// Inspect active records without changing files or triggering migration.
    pub fn inspect_all(&self) -> anyhow::Result<JournalInspectionReport> {
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<JournalInspectionReport> {
            let mut report = JournalInspectionReport::default();
            for path in self.record_paths()? {
                let operation_id = Self::decode_record_path(&path);
                let metadata = fs::metadata(&path)?;
                let bytes = fs::read(&path)?;
                let parsed = serde_json::from_slice::<serde_json::Value>(&bytes);
                let (schema_version, state, detail) = match parsed {
                    Err(error) => (None, JournalInspectionState::Malformed, Some(error.to_string())),
                    Ok(value) => {
                        let version = match value.get("schema_version") {
                            None => Some(0),
                            Some(raw) => raw.as_u64(),
                        };
                        match version {
                            None => (None, JournalInspectionState::InvalidRecord, Some("schema_version must be an unsigned integer".into())),
                            Some(version) if version > u64::from(CURRENT_JOURNAL_SCHEMA_VERSION) => (Some(version), JournalInspectionState::UnsupportedSchema, Some("record was written by a newer schema".into())),
                            Some(version) if version == u64::from(CURRENT_JOURNAL_SCHEMA_VERSION) => match self.read_record(&path) {
                                Ok(_) => (Some(version), JournalInspectionState::Current, None),
                                Err(error) => (Some(version), JournalInspectionState::InvalidRecord, Some(format!("{error:#}"))),
                            },
                            Some(version) => {
                                let dry_run = u32::try_from(version).ok().and_then(|v| self.migrations.migrate(value, v).ok())
                                    .and_then(|(migrated, _)| serde_json::from_value::<ResourceMoveJournal>(migrated).ok())
                                    .filter(|journal| operation_id.as_deref() == Some(journal.operation_id.as_str()));
                                if dry_run.is_some() { (Some(version), JournalInspectionState::NeedsMigration, None) }
                                else { (Some(version), JournalInspectionState::InvalidRecord, Some("record cannot be migrated and validated by this adapter".into())) }
                            }
                        }
                    }
                };
                report.entries.push(JournalInspectionEntry { operation_id, path: path.clone(), schema_version, state,
                    size_bytes: metadata.len(), modified_unix_ms: Self::modified_unix_ms(&path)?, detail });
            }
            Ok(report)
        })();
        Self::finish(result, lock)
    }

    /// Preview all migrations without writing backups or changing active records.
    pub fn preview_migrations(&self) -> anyhow::Result<JournalMigrationPreviewReport> {
        let inspection = self.inspect_all()?;
        let mut report = JournalMigrationPreviewReport::default();
        for entry in inspection.entries {
            match &entry.state {
                JournalInspectionState::Current => if let Some(id) = entry.operation_id { report.already_current.push(id); },
                JournalInspectionState::NeedsMigration => {
                    let id = entry.operation_id.expect("migratable records have decoded identities");
                    let version = entry.schema_version.expect("migratable records have a schema version") as u32;
                    let steps = (version..CURRENT_JOURNAL_SCHEMA_VERSION).map(|from| (from, from + 1)).collect();
                    report.migratable.push(JournalMigrationPreview { operation_id: id, from_version: version, to_version: CURRENT_JOURNAL_SCHEMA_VERSION, steps });
                }
                _ => report.blocked.push(JournalMigrationFailure { path: entry.path, operation_id: entry.operation_id, detail: entry.detail.unwrap_or_else(|| format!("record state: {:?}", entry.state)) }),
            }
        }
        Ok(report)
    }

    /// Verify current records and dry-run legacy migrations; never mutate stored data.
    pub fn verify_all(&self) -> anyhow::Result<JournalInspectionReport> { self.inspect_all() }

    /// Enumerate versioned backups without loading or modifying active records.
    pub fn list_backups(&self) -> anyhow::Result<Vec<JournalBackupInfo>> {
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<Vec<JournalBackupInfo>> {
            let mut backups = Vec::new();
            for entry in fs::read_dir(&self.directory)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() { continue; }
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue; };
                let Some(rest) = name.strip_prefix("move-") else { continue; };
                let Some((encoded, version)) = rest.split_once(".json.v") else { continue; };
                let Some(version) = version.strip_suffix(".bak").and_then(|v| v.parse::<u32>().ok()) else { continue; };
                let Some(operation_id) = decode_operation_id(encoded) else { continue; };
                let metadata = entry.metadata()?;
                backups.push(JournalBackupInfo { operation_id, schema_version: version, path: path.clone(),
                    size_bytes: metadata.len(), modified_unix_ms: Self::modified_unix_ms(&path)? });
            }
            backups.sort_by(|a, b| a.operation_id.cmp(&b.operation_id).then(a.schema_version.cmp(&b.schema_version)));
            Ok(backups)
        })();
        Self::finish(result, lock)
    }

    /// Restore a versioned backup atomically. The current active bytes are preserved first.
    /// A legacy backup is restored in its original schema and must be explicitly migrated afterward.
    pub fn restore_backup(&self, operation_id: &str, schema_version: u32) -> anyhow::Result<JournalBackupRestoreReport> {
        let target = self.record_path(operation_id)?;
        let backup = target.with_extension(format!("json.v{schema_version}.bak"));
        let lock = self.lock()?;
        let result = self.restore_backup_locked(operation_id, schema_version, &target, &backup);
        Self::finish(result, lock)
    }

    /// Restore the exact backup selected from inventory while holding one store lock.
    /// This prevents a prune/replace race between backup lookup and publication.
    pub fn restore_backup_by_id(&self, operation_id: &str, backup_id: &str) -> anyhow::Result<JournalBackupRestoreReport> {
        anyhow::ensure!(!backup_id.trim().is_empty(), "backup identifier cannot be empty");
        let target = self.record_path(operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<JournalBackupRestoreReport> {
            let backup = self.list_backups_unlocked()?.into_iter()
                .find(|entry| entry.operation_id == operation_id
                    && entry.path.to_string_lossy() == backup_id)
                .ok_or_else(|| anyhow::anyhow!("backup identifier does not belong to operation '{operation_id}'"))?;
            self.restore_backup_locked(operation_id, backup.schema_version, &target, &backup.path)
        })();
        Self::finish(result, lock)
    }

    fn restore_backup_locked(
        &self,
        operation_id: &str,
        schema_version: u32,
        target: &Path,
        backup: &Path,
    ) -> anyhow::Result<JournalBackupRestoreReport> {
        let original = fs::read(backup).with_context(|| format!("read journal backup '{}'", backup.display()))?;
        let value: serde_json::Value = serde_json::from_slice(&original).context("parse journal backup")?;
        let found = match value.get("schema_version") { None => 0, Some(raw) => raw.as_u64().context("backup schema_version must be an unsigned integer")? };
        anyhow::ensure!(found == u64::from(schema_version), "backup schema version does not match requested version");
        anyhow::ensure!(schema_version <= CURRENT_JOURNAL_SCHEMA_VERSION, "cannot restore a backup from a schema newer than this adapter");
        let (validated, _) = self.migrations.migrate(value, schema_version)?;
        let journal: ResourceMoveJournal = serde_json::from_value(validated).context("validate restorable journal backup")?;
        anyhow::ensure!(journal.operation_id == operation_id, "backup operation identity does not match requested operation");
        let preserved_active_path = if target.exists() {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            let path = target.with_extension(format!("json.pre-restore-{stamp}.bak"));
            let mut file = OpenOptions::new().write(true).create_new(true).open(&path).context("create pre-restore safety copy")?;
            file.write_all(&fs::read(target)?).context("write pre-restore safety copy")?;
            file.sync_all().context("synchronize pre-restore safety copy")?;
            self.sync_directory()?;
            Some(path)
        } else { None };
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = self.directory.join(format!(".restore-{}-{sequence}.tmp", std::process::id()));
        let publish = (|| -> anyhow::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary).context("create restore temporary file")?;
            file.write_all(&original).context("write restored journal")?;
            file.sync_all().context("synchronize restored journal")?;
            fs::rename(&temporary, target).context("atomically publish restored journal")?;
            self.sync_directory()?;
            Ok(())
        })();
        if publish.is_err() { let _ = fs::remove_file(&temporary); }
        publish?;
        Ok(JournalBackupRestoreReport { operation_id: operation_id.into(), restored_schema_version: schema_version, backup_path: backup.to_path_buf(), preserved_active_path })
    }

    /// Prune old backups only when the active journal validates at the current schema.
    /// At least one backup per operation is always retained; `minimum_age` is a deletion grace period.
    pub fn prune_backups(&self, keep_per_operation: usize, minimum_age: Duration) -> anyhow::Result<JournalBackupPruneReport> {
        anyhow::ensure!(keep_per_operation > 0, "at least one backup per operation must be retained");
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<JournalBackupPruneReport> {
            let mut report = JournalBackupPruneReport::default();
            let backups = self.list_backups_unlocked()?;
            report.examined = backups.len();
            let now = SystemTime::now();
            let mut grouped: std::collections::BTreeMap<String, Vec<JournalBackupInfo>> = std::collections::BTreeMap::new();
            for backup in backups { grouped.entry(backup.operation_id.clone()).or_default().push(backup); }
            for (operation_id, mut entries) in grouped {
                let active = self.record_path(&operation_id)?;
                if self.read_record(&active).is_err() {
                    report.skipped_unverified.push(operation_id);
                    report.retained.extend(entries.into_iter().map(|entry| entry.path));
                    continue;
                }
                entries.sort_by_key(|entry| std::cmp::Reverse(entry.modified_unix_ms));
                for (index, entry) in entries.into_iter().enumerate() {
                    let old_enough = fs::metadata(&entry.path)?.modified().ok()
                        .and_then(|modified| now.duration_since(modified).ok())
                        .is_some_and(|age| age >= minimum_age);
                    if index >= keep_per_operation && old_enough {
                        fs::remove_file(&entry.path).with_context(|| format!("remove expired journal backup '{}'", entry.path.display()))?;
                        report.removed.push(entry.path);
                    } else { report.retained.push(entry.path); }
                }
            }
            if !report.removed.is_empty() { self.sync_directory()?; }
            report.retained.sort(); report.removed.sort(); report.skipped_unverified.sort();
            Ok(report)
        })();
        Self::finish(result, lock)
    }

    fn list_backups_unlocked(&self) -> anyhow::Result<Vec<JournalBackupInfo>> {
        let mut backups = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() { continue; }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue; };
            let Some(rest) = name.strip_prefix("move-") else { continue; };
            let Some((encoded, version)) = rest.split_once(".json.v") else { continue; };
            let Some(version) = version.strip_suffix(".bak").and_then(|v| v.parse::<u32>().ok()) else { continue; };
            let Some(operation_id) = decode_operation_id(encoded) else { continue; };
            let metadata = entry.metadata()?;
            backups.push(JournalBackupInfo { operation_id, schema_version: version, path: path.clone(), size_bytes: metadata.len(), modified_unix_ms: Self::modified_unix_ms(&path)? });
        }
        Ok(backups)
    }
    /// Migrate every journal record independently, continuing after per-record failures.
    ///
    /// The directory scan is performed under the store lock. Each record is then
    /// migrated under its own lock acquisition so a failure does not block unrelated
    /// records and concurrent writers are reconciled against the latest on-disk state.
    pub fn migrate_all(&self) -> anyhow::Result<JournalMigrationBatchReport> {
        let lock = self.lock()?;
        let paths = (|| -> anyhow::Result<Vec<PathBuf>> {
            let mut paths = Vec::new();
            for entry in fs::read_dir(&self.directory)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() { continue; }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("move-") && name.ends_with(".json") { paths.push(entry.path()); }
            }
            paths.sort();
            Ok(paths)
        })();
        let paths = Self::finish(paths, lock)?;
        let mut report = JournalMigrationBatchReport::default();
        for path in paths {
            let operation_id = path.file_name().and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("move-")).and_then(|name| name.strip_suffix(".json"))
                .and_then(decode_operation_id);
            let Some(operation_id) = operation_id else {
                report.failed.push(JournalMigrationFailure { path, operation_id: None, detail: "record filename is not a valid encoded operation id".into() });
                continue;
            };
            match self.migrate_pending(&operation_id) {
                Ok(Some(migration)) => report.migrated.push(migration),
                Ok(None) => report.already_current.push(operation_id),
                Err(error) => report.failed.push(JournalMigrationFailure { path, operation_id: Some(operation_id), detail: format!("{error:#}") }),
            }
        }
        Ok(report)
    }
    /// Explicitly migrate one record, preserving exact original bytes before publication.
    pub fn migrate_pending(&self, operation_id: &str) -> anyhow::Result<Option<JournalMigrationReport>> {
        let target = self.record_path(operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<Option<JournalMigrationReport>> {
            if !target.exists() { return Ok(None); }
            let original_bytes = fs::read(&target).context("read journal for migration")?;
            let value: serde_json::Value = serde_json::from_slice(&original_bytes).map_err(|error| anyhow::Error::new(JournalRecordError {
                path: target.clone(), kind: JournalRecordErrorKind::MalformedJson, detail: error.to_string(),
            }))?;
            let version = match value.get("schema_version") {
                None => 0,
                Some(raw) => raw.as_u64().context("journal schema_version must be an unsigned integer")?,
            };
            anyhow::ensure!(version <= u64::from(CURRENT_JOURNAL_SCHEMA_VERSION), "refusing to downgrade future journal schema version {version}");
            let version = u32::try_from(version).context("journal schema version exceeds supported integer range")?;
            if version == CURRENT_JOURNAL_SCHEMA_VERSION { self.read_record(&target)?; return Ok(None); }
            let (migrated, applied) = self.migrations.migrate(value, version)?;
            let journal: ResourceMoveJournal = serde_json::from_value(migrated).context("validate migrated journal")?;
            anyhow::ensure!(journal.operation_id == operation_id, "migration changed journal operation identity");
            let backup = target.with_extension(format!("json.v{version}.bak"));
            if backup.exists() {
                anyhow::ensure!(fs::read(&backup)? == original_bytes, "existing migration backup differs from original journal");
                OpenOptions::new().read(true).write(true).open(&backup)
                    .context("open existing journal migration backup")?
                    .sync_all().context("re-synchronize existing journal migration backup")?;
                self.sync_directory()?;
            } else {
                let mut file = OpenOptions::new().write(true).create_new(true).open(&backup).context("create journal migration backup")?;
                file.write_all(&original_bytes).context("write journal migration backup")?;
                file.sync_all().context("synchronize journal migration backup")?;
                self.sync_directory()?;
            }
            publication_crash_point("migration_after_backup");
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temporary = self.directory.join(format!(".migration-{}-{sequence}.tmp", std::process::id()));
            let publish = (|| -> anyhow::Result<()> {
                let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary).context("create migrated journal temporary file")?;
                serde_json::to_writer(&mut file, &journal).context("serialize migrated journal")?;
                file.write_all(b"\n").context("terminate migrated journal")?;
                file.sync_all().context("synchronize migrated journal")?;
                fs::rename(&temporary, &target).context("atomically publish migrated journal")?;
                publication_crash_point("migration_after_rename");
                self.sync_directory()?;
                Ok(())
            })();
            if publish.is_err() { let _ = fs::remove_file(&temporary); }
            publish?;
            Ok(Some(JournalMigrationReport { operation_id: operation_id.into(), original_version: version,
                current_version: CURRENT_JOURNAL_SCHEMA_VERSION, applied, backup_path: Some(backup) }))
        })();
        Self::finish(result, lock)
    }
    fn release(lock: File) -> anyhow::Result<()> {
        FileExt::unlock(&lock).context("unlock move journal store")
    }

    fn finish<T>(result: anyhow::Result<T>, lock: File) -> anyhow::Result<T> {
        let unlock = Self::release(lock);
        match (result, unlock) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
        }
    }
}

impl MoveJournalStore for FilesystemMoveJournalStore {
    fn save_pending(&self, journal: &ResourceMoveJournal) -> anyhow::Result<()> {
        anyhow::ensure!(journal.revision == 0, "new move journals must start at revision zero");
        let target = self.record_path(&journal.operation_id)?;
        let lock = self.lock()?;
        if target.exists() {
            let existing = self.read_record(&target)?;
            if existing == *journal {
                Self::release(lock)?;
                return Ok(());
            }
            Self::release(lock)?;
            bail!("operation id '{}' is already associated with a different move journal", journal.operation_id);
        }

        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = self.directory.join(format!(
            ".move-{}-{}-{sequence}.tmp",
            std::process::id(),
            target.file_name().and_then(|name| name.to_str()).unwrap_or("record")
        ));
        let write_result = (|| -> anyhow::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)
                .with_context(|| format!("create temporary move journal '{}'", temporary.display()))?;
            serde_json::to_writer(&mut file, journal).context("serialize move journal")?;
            file.write_all(b"\n").context("finish move journal record")?;
            file.sync_all().context("synchronize temporary move journal")?;
            publication_crash_point("after_temp_sync");
            fs::rename(&temporary, &target).with_context(|| format!(
                "atomically publish move journal '{}'", target.display()
            ))?;
            publication_crash_point("after_rename");
            self.sync_directory()?;
            Ok(())
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        let unlock_result = Self::release(lock);
        write_result?;
        unlock_result
    }

    fn load_pending(&self, operation_id: &str) -> anyhow::Result<Option<ResourceMoveJournal>> {
        let path = self.record_path(operation_id)?;
        let lock = self.lock()?;
        let result = if path.exists() {
            self.read_record(&path).map(Some)
        } else {
            Ok(None)
        };
        Self::finish(result, lock)
    }

    fn list_pending(&self) -> anyhow::Result<Vec<ResourceMoveJournal>> {
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<Vec<ResourceMoveJournal>> {
            let mut journals = Vec::new();
            for entry in fs::read_dir(&self.directory)
                .with_context(|| format!("read move journal directory '{}'", self.directory.display()))?
            {
                let entry = entry?;
                let file_type = entry.file_type()?;
                if !file_type.is_file() { continue; }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with("move-") || !name.ends_with(".json") { continue; }
                journals.push(self.read_record(&entry.path())?);
            }
            journals.sort_by(|left, right| left.operation_id.cmp(&right.operation_id));
            Ok(journals)
        })();
        Self::finish(result, lock)
    }

    fn remove_pending(&self, operation_id: &str) -> anyhow::Result<bool> {
        let path = self.record_path(operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<bool> {
            if path.exists() {
                fs::remove_file(&path).with_context(|| format!("remove move journal '{}'", path.display()))?;
                self.sync_directory()?;
                Ok(true)
            } else {
                Ok(false)
            }
        })();
        Self::finish(result, lock)
    }

    fn compare_and_swap_pending(
        &self,
        operation_id: &str,
        expected_revision: u64,
        replacement: Option<&ResourceMoveJournal>,
    ) -> anyhow::Result<bool> {
        let target = self.record_path(operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<bool> {
            if !target.exists() { return Ok(false); }
            let current = self.read_record(&target)?;
            if current.revision != expected_revision { return Ok(false); }
            match replacement {
                None => {
                    fs::remove_file(&target).with_context(|| format!("remove move journal '{}'", target.display()))?;
                    self.sync_directory()?;
                }
                Some(next) => {
                    anyhow::ensure!(next.operation_id == operation_id, "replacement operation id mismatch");
                    anyhow::ensure!(next.revision == expected_revision.checked_add(1)
                        .context("journal revision overflow")?,
                        "replacement journal revision must increment exactly once");
                    let mut expected = current;
                    expected.revision = next.revision;
                    anyhow::ensure!(expected == *next,
                        "journal compare-and-swap cannot alter immutable move data");
                    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                    let temporary = self.directory.join(format!(
                        ".move-{}-{}-{sequence}.tmp",
                        std::process::id(),
                        target.file_name().and_then(|name| name.to_str()).unwrap_or("record")
                    ));
                    let write_result = (|| -> anyhow::Result<()> {
                        let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)
                            .with_context(|| format!("create temporary move journal '{}'", temporary.display()))?;
                        serde_json::to_writer(&mut file, next).context("serialize replacement move journal")?;
                        file.write_all(b"\n").context("finish replacement move journal")?;
                        file.sync_all().context("synchronize replacement move journal")?;
                        publication_crash_point("after_temp_sync");
                        fs::rename(&temporary, &target).with_context(|| format!(
                            "atomically replace move journal '{}'", target.display()
                        ))?;
                        publication_crash_point("after_rename");
                        self.sync_directory()?;
                        Ok(())
                    })();
                    if write_result.is_err() { let _ = fs::remove_file(&temporary); }
                    write_result?;
                }
            }
            Ok(true)
        })();
        Self::finish(result, lock)
    }
}

impl MoveRecoveryLeaseStore for FilesystemMoveJournalStore {
    fn acquire(&self, operation_id: &str, owner_id: &str, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>> {
        anyhow::ensure!(!owner_id.trim().is_empty(), "recovery lease owner cannot be empty");
        anyhow::ensure!(ttl_ms > 0, "recovery lease duration must be positive");
        let expires_at_unix_ms = now_unix_ms.checked_add(ttl_ms).context("recovery lease expiry overflow")?;
        let path = self.lease_path(operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<Option<MoveRecoveryLease>> {
            let mut state = self.read_lease_state(&path)?;
            if state.active.as_ref().is_some_and(|active| active.expires_at_unix_ms > now_unix_ms) {
                return Ok(None);
            }
            state.next_fencing_token = state.next_fencing_token.checked_add(1).context("recovery fencing token overflow")?;
            let lease = MoveRecoveryLease { operation_id: operation_id.into(), owner_id: owner_id.into(),
                fencing_token: state.next_fencing_token, expires_at_unix_ms };
            state.active = Some(lease.clone());
            self.write_lease_state(&path, &state)?;
            Ok(Some(lease))
        })();
        FilesystemMoveJournalStore::finish(result, lock)
    }

    fn renew(&self, lease: &MoveRecoveryLease, now_unix_ms: u128, ttl_ms: u128)
        -> anyhow::Result<Option<MoveRecoveryLease>> {
        anyhow::ensure!(ttl_ms > 0, "recovery lease duration must be positive");
        let expires_at_unix_ms = now_unix_ms.checked_add(ttl_ms).context("recovery lease expiry overflow")?;
        let path = self.lease_path(&lease.operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<Option<MoveRecoveryLease>> {
            let mut state = self.read_lease_state(&path)?;
            let Some(active) = state.active.as_mut() else { return Ok(None) };
            if active.owner_id != lease.owner_id || active.fencing_token != lease.fencing_token
                || active.expires_at_unix_ms <= now_unix_ms { return Ok(None); }
            active.expires_at_unix_ms = expires_at_unix_ms;
            let renewed = active.clone();
            self.write_lease_state(&path, &state)?;
            Ok(Some(renewed))
        })();
        FilesystemMoveJournalStore::finish(result, lock)
    }

    fn release(&self, lease: &MoveRecoveryLease) -> anyhow::Result<bool> {
        let path = self.lease_path(&lease.operation_id)?;
        let lock = self.lock()?;
        let result = (|| -> anyhow::Result<bool> {
            let mut state = self.read_lease_state(&path)?;
            let Some(active) = state.active.as_ref() else { return Ok(false) };
            if active.owner_id != lease.owner_id || active.fencing_token != lease.fencing_token { return Ok(false); }
            state.active = None;
            self.write_lease_state(&path, &state)?;
            Ok(true)
        })();
        FilesystemMoveJournalStore::finish(result, lock)
    }
}

impl MoveJournalMaintenance for FilesystemMoveJournalStore {
    fn capabilities(&self) -> JournalMaintenanceCapabilities {
        JournalMaintenanceCapabilities {
            contract_version: 1,
            operations: vec![
                JournalMaintenanceCapability::Inspect,
                JournalMaintenanceCapability::MigrationPreview,
                JournalMaintenanceCapability::MigrateOne,
                JournalMaintenanceCapability::MigrateAll,
                JournalMaintenanceCapability::BackupInventory,
                JournalMaintenanceCapability::BackupRestore,
                JournalMaintenanceCapability::BackupPrune,
            ],
        }
    }

    fn inspect_records(&self) -> anyhow::Result<HostInspectionReport> {
        let report = FilesystemMoveJournalStore::inspect_all(self)?;
        Ok(HostInspectionReport {
            records: report.entries.into_iter().map(|entry| JournalRecordInspection {
                operation_id: entry.operation_id,
                locator: entry.path.to_string_lossy().into_owned(),
                schema_version: entry.schema_version,
                state: match entry.state {
                    JournalInspectionState::Current => JournalRecordState::Current,
                    JournalInspectionState::NeedsMigration => JournalRecordState::NeedsMigration,
                    JournalInspectionState::UnsupportedSchema => JournalRecordState::UnsupportedSchema,
                    JournalInspectionState::Malformed => JournalRecordState::Malformed,
                    JournalInspectionState::InvalidRecord => JournalRecordState::InvalidRecord,
                },
                size_bytes: entry.size_bytes,
                modified_unix_ms: entry.modified_unix_ms,
                detail: entry.detail,
            }).collect(),
        })
    }

    fn migrate_operation(&self, operation_id: &str) -> anyhow::Result<HostMigrationResult> {
        let report = match FilesystemMoveJournalStore::migrate_pending(self, operation_id)? {
            Some(report) => report,
            None => {
                let inspection = FilesystemMoveJournalStore::inspect_all(self)?;
                let record = inspection.entries.into_iter()
                    .find(|entry| entry.operation_id.as_deref() == Some(operation_id))
                    .ok_or_else(|| anyhow::anyhow!("journal '{operation_id}' does not exist"))?;
                anyhow::ensure!(
                    record.state == JournalInspectionState::Current,
                    "journal '{operation_id}' cannot be migrated: {:?}",
                    record.state
                );
                return Ok(HostMigrationResult {
                    operation_id: operation_id.to_owned(),
                    original_version: CURRENT_JOURNAL_SCHEMA_VERSION,
                    current_version: CURRENT_JOURNAL_SCHEMA_VERSION,
                    applied: Vec::new(),
                    backup_id: None,
                });
            }
        };
        Ok(HostMigrationResult {
            operation_id: report.operation_id,
            original_version: report.original_version,
            current_version: report.current_version,
            applied: report.applied,
            backup_id: report.backup_path.map(|path| path.to_string_lossy().into_owned()),
        })
    }

    fn migrate_all(&self) -> anyhow::Result<HostMigrationBatchReport> {
        let report = FilesystemMoveJournalStore::migrate_all(self)?;
        Ok(HostMigrationBatchReport {
            migrated: report.migrated.into_iter().map(|entry| HostMigrationResult {
                operation_id: entry.operation_id,
                original_version: entry.original_version,
                current_version: entry.current_version,
                applied: entry.applied,
                backup_id: entry.backup_path.map(|path| path.to_string_lossy().into_owned()),
            }).collect(),
            already_current: report.already_current,
            failed: report.failed.into_iter().map(|entry| HostMigrationFailure {
                operation_id: entry.operation_id,
                locator: entry.path.to_string_lossy().into_owned(),
                detail: entry.detail,
            }).collect(),
        })
    }

    fn preview_migrations(&self) -> anyhow::Result<HostMigrationPreviewReport> {
        let report = FilesystemMoveJournalStore::preview_migrations(self)?;
        Ok(HostMigrationPreviewReport {
            migratable: report.migratable.into_iter().map(|entry| JournalMigrationPlan {
                operation_id: entry.operation_id,
                from_version: entry.from_version,
                to_version: entry.to_version,
                steps: entry.steps,
            }).collect(),
            already_current: report.already_current,
            blocked: report.blocked.into_iter().map(|entry| JournalMigrationBlock {
                operation_id: entry.operation_id,
                locator: entry.path.to_string_lossy().into_owned(),
                detail: entry.detail,
            }).collect(),
        })
    }

    fn list_backups(&self) -> anyhow::Result<Vec<JournalBackupDescriptor>> {
        Ok(FilesystemMoveJournalStore::list_backups(self)?.into_iter().map(|entry| JournalBackupDescriptor {
            operation_id: entry.operation_id,
            schema_version: entry.schema_version,
            backup_id: entry.path.to_string_lossy().into_owned(),
            size_bytes: entry.size_bytes,
            modified_unix_ms: entry.modified_unix_ms,
        }).collect())
    }

    fn restore_backup(&self, operation_id: &str, backup_id: &str) -> anyhow::Result<HostBackupRestoreReport> {
        anyhow::ensure!(!backup_id.trim().is_empty(), "backup identifier cannot be empty");
        let report = FilesystemMoveJournalStore::restore_backup_by_id(self, operation_id, backup_id)?;
        Ok(HostBackupRestoreReport {
            operation_id: report.operation_id,
            restored_schema_version: report.restored_schema_version,
            backup_id: report.backup_path.to_string_lossy().into_owned(),
            preserved_active_id: report.preserved_active_path.map(|path| path.to_string_lossy().into_owned()),
        })
    }

    fn prune_backups(&self, policy: JournalBackupRetentionPolicy) -> anyhow::Result<HostBackupPruneReport> {
        let report = FilesystemMoveJournalStore::prune_backups(self, policy.keep_per_operation, policy.minimum_age)?;
        Ok(HostBackupPruneReport {
            examined: report.examined,
            removed: report.removed.into_iter().map(|path| path.to_string_lossy().into_owned()).collect(),
            retained: report.retained.into_iter().map(|path| path.to_string_lossy().into_owned()).collect(),
            skipped_unverified: report.skipped_unverified,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use execution::{MoveJournalStore, ResourceMoveState};
    use resource::ResourceDescriptor;
    use std::{sync::{Arc, Barrier}, thread};

    fn journal(operation_id: &str) -> ResourceMoveJournal {
        let source = ResourceDescriptor::new("source", "file", Some("source://one")).unwrap()
            .with_provider("source-provider");
        let destination = ResourceDescriptor::new("destination", "file", Some("archive://one")).unwrap()
            .with_provider("archive-provider");
        ResourceMoveJournal {
            schema_version: 1,
            revision: 0,
            operation_id: operation_id.into(),
            source,
            destination,
            source_provider: "source-provider".into(),
            destination_provider: "archive-provider".into(),
            bytes: 42,
            media_type: Some("application/octet-stream".into()),
            content_fingerprint: 0x1234,
            state: ResourceMoveState::SourceDeletionPending,
        }
    }

    #[test]
    fn filesystem_store_passes_shared_journal_conformance_suite() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let report = execution::testing::run_move_journal_store_conformance(
            &store,
            "filesystem-conformance",
        ).unwrap();
        assert_eq!(report.cases.len(), 10);
        assert!(store.list_pending().unwrap().is_empty());
    }

    #[test]
    fn journal_survives_store_reconstruction_and_round_trips_exactly() {
        let directory = tempfile::tempdir().unwrap();
        let first = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("restart/recovery:001");
        first.save_pending(&expected).unwrap();

        let restarted = FilesystemMoveJournalStore::new(directory.path());
        assert_eq!(restarted.load_pending(&expected.operation_id).unwrap(), Some(expected.clone()));
        assert_eq!(restarted.list_pending().unwrap(), vec![expected]);
    }

    #[test]
    fn save_is_idempotent_for_equal_journal_and_rejects_conflicting_reuse() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let original = journal("same-key");
        store.save_pending(&original).unwrap();
        store.save_pending(&original).unwrap();

        let mut conflicting = original.clone();
        conflicting.bytes += 1;
        assert!(store.save_pending(&conflicting).is_err());
        assert_eq!(store.load_pending("same-key").unwrap(), Some(original));
    }

    #[test]
    fn compare_and_swap_is_revision_checked_and_survives_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let original = journal("revision-cas");
        store.save_pending(&original).unwrap();
        let mut next = original.clone();
        next.revision = 1;
        assert!(store.compare_and_swap_pending("revision-cas", 0, Some(&next)).unwrap());
        let record_path = store.record_path("revision-cas").unwrap();
        let persisted = std::fs::read(&record_path).unwrap();
        assert!(persisted.ends_with(b"\n"));
        assert!(!persisted.ends_with(b"\\n"));
        assert!(!store.compare_and_swap_pending("revision-cas", 0, None).unwrap());
        let reopened = FilesystemMoveJournalStore::new(directory.path());
        assert_eq!(reopened.load_pending("revision-cas").unwrap(), Some(next.clone()));
        assert!(reopened.compare_and_swap_pending("revision-cas", 1, None).unwrap());
        assert!(!reopened.compare_and_swap_pending("revision-cas", 1, None).unwrap());
    }

    #[test]
    fn concurrent_compare_and_swap_has_exactly_one_winner_across_store_instances() {
        let directory = tempfile::tempdir().unwrap();
        let initial = FilesystemMoveJournalStore::new(directory.path());
        let original = journal("one-winner");
        initial.save_pending(&original).unwrap();
        let barrier = Arc::new(Barrier::new(8));
        let handles = (0..8).map(|_| {
            let path = directory.path().to_path_buf();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let store = FilesystemMoveJournalStore::new(path);
                let mut next = journal("one-winner");
                next.revision = 1;
                barrier.wait();
                store.compare_and_swap_pending("one-winner", 0, Some(&next)).unwrap()
            })
        }).collect::<Vec<_>>();
        let winners = handles.into_iter().map(|handle| handle.join().unwrap()).filter(|won| *won).count();
        assert_eq!(winners, 1);
        assert_eq!(initial.load_pending("one-winner").unwrap().unwrap().revision, 1);
    }

    #[test]
    fn cross_process_compare_and_swap_has_exactly_one_winner() {
        if let (Ok(directory), Ok(result_path)) = (
            std::env::var("BRO_JOURNAL_CAS_CHILD_DIRECTORY"),
            std::env::var("BRO_JOURNAL_CAS_CHILD_RESULT"),
        ) {
            let store = FilesystemMoveJournalStore::new(directory);
            let mut next = journal("cross-process-one-winner");
            next.revision = 1;
            let won = store.compare_and_swap_pending("cross-process-one-winner", 0, Some(&next)).unwrap();
            std::fs::write(result_path, if won { &b"won"[..] } else { &b"lost"[..] }).unwrap();
            return;
        }

        let directory = tempfile::tempdir().unwrap();
        let initial = FilesystemMoveJournalStore::new(directory.path());
        initial.save_pending(&journal("cross-process-one-winner")).unwrap();

        let executable = std::env::current_exe().unwrap();
        let mut children = Vec::new();
        let mut result_paths = Vec::new();
        for index in 0..8 {
            let result_path = directory.path().join(format!("child-{index}.result"));
            let child = std::process::Command::new(&executable)
                .arg("--exact")
                .arg("tests::cross_process_compare_and_swap_has_exactly_one_winner")
                .arg("--nocapture")
                .env("BRO_JOURNAL_CAS_CHILD_DIRECTORY", directory.path())
                .env("BRO_JOURNAL_CAS_CHILD_RESULT", &result_path)
                .spawn()
                .unwrap();
            children.push(child);
            result_paths.push(result_path);
        }

        for mut child in children {
            assert!(child.wait().unwrap().success(), "CAS child process failed");
        }
        let winners = result_paths.iter()
            .filter(|path| std::fs::read(path).unwrap().as_slice() == b"won")
            .count();
        assert_eq!(winners, 1, "exactly one independent process must win the revision transition");
        assert_eq!(
            initial.load_pending("cross-process-one-winner").unwrap().unwrap().revision,
            1
        );
    }

    #[test]
    fn operation_ids_cannot_escape_the_store_directory() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("../../outside/record");
        store.save_pending(&expected).unwrap();
        assert_eq!(store.load_pending(&expected.operation_id).unwrap(), Some(expected));
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().filter_map(Result::ok).count(), 2);
    }

    #[test]
    fn concurrent_store_instances_serialize_same_key_writes() {
        let directory = tempfile::tempdir().unwrap();
        let barrier = Arc::new(Barrier::new(8));
        let expected = journal("concurrent-key");
        let handles = (0..8).map(|_| {
            let path = directory.path().to_path_buf();
            let barrier = barrier.clone();
            let expected = expected.clone();
            thread::spawn(move || {
                let store = FilesystemMoveJournalStore::new(path);
                barrier.wait();
                store.save_pending(&expected).unwrap();
            })
        }).collect::<Vec<_>>();
        for handle in handles { handle.join().unwrap(); }
        let store = FilesystemMoveJournalStore::new(directory.path());
        assert_eq!(store.list_pending().unwrap(), vec![expected]);
    }

    #[test]
    fn process_crash_at_publication_boundaries_preserves_recoverable_state() {
        if let (Ok(directory), Ok(stage)) = (
            std::env::var("BRO_JOURNAL_CRASH_CHILD_DIRECTORY"),
            std::env::var("BRO_JOURNAL_CRASH_CHILD_STAGE"),
        ) {
            let store = FilesystemMoveJournalStore::new(directory);
            store.save_pending(&journal("crash-publication")).unwrap();
            panic!("configured crash point was not reached: {stage}");
        }

        for (stage, expect_published) in [
            ("after_temp_sync", false),
            ("after_rename", true),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let executable = std::env::current_exe().unwrap();
            let status = std::process::Command::new(&executable)
                .arg("--exact")
                .arg("tests::process_crash_at_publication_boundaries_preserves_recoverable_state")
                .arg("--nocapture")
                .env("BRO_JOURNAL_CRASH_CHILD_DIRECTORY", directory.path())
                .env("BRO_JOURNAL_CRASH_CHILD_STAGE", stage)
                .env("BRO_JOURNAL_CRASH_AT", stage)
                .status()
                .unwrap();
            assert!(!status.success(), "child must terminate at injected crash point");

            let restarted = FilesystemMoveJournalStore::new(directory.path());
            let recovered = restarted.load_pending("crash-publication").unwrap();
            assert_eq!(recovered.is_some(), expect_published,
                "unexpected recovery state after crash at {stage}");
            if let Some(record) = recovered {
                assert_eq!(record.operation_id, "crash-publication");
            }
            assert_eq!(restarted.list_pending().unwrap().len(), usize::from(expect_published));
        }
    }

    fn migration_a(mut value: serde_json::Value) -> Result<serde_json::Value, String> { value["schema_version"] = serde_json::Value::from(1); Ok(value) }
    fn migration_b(_value: serde_json::Value) -> Result<serde_json::Value, String> { Err("must not replace registered migration".into()) }

    #[test]
    fn interrupted_migration_recovers_original_or_published_record_with_backup() {
        if let (Ok(directory), Ok(stage)) = (std::env::var("BRO_JOURNAL_MIGRATION_CHILD_DIRECTORY"), std::env::var("BRO_JOURNAL_MIGRATION_CHILD_STAGE")) {
            let store = FilesystemMoveJournalStore::new(&directory);
            let expected = journal("migration-crash");
            let mut value = serde_json::to_value(expected).unwrap();
            value.as_object_mut().unwrap().remove("schema_version");
            value.as_object_mut().unwrap().remove("revision");
            std::fs::write(store.record_path("migration-crash").unwrap(), serde_json::to_vec(&value).unwrap()).unwrap();
            store.migrate_pending("migration-crash").unwrap();
            panic!("migration crash point was not reached: {stage}");
        }
        for (stage, published) in [("migration_after_backup", false), ("migration_after_rename", true)] {
            let directory = tempfile::tempdir().unwrap();
            let executable = std::env::current_exe().unwrap();
            let status = std::process::Command::new(&executable).arg("--exact")
                .arg("tests::interrupted_migration_recovers_original_or_published_record_with_backup")
                .arg("--nocapture").env("BRO_JOURNAL_MIGRATION_CHILD_DIRECTORY", directory.path())
                .env("BRO_JOURNAL_MIGRATION_CHILD_STAGE", stage).env("BRO_JOURNAL_CRASH_AT", stage).status().unwrap();
            assert!(!status.success());
            let restarted = FilesystemMoveJournalStore::new(directory.path());
            let record = restarted.record_path("migration-crash").unwrap();
            let backup = record.with_extension("json.v0.bak");
            assert!(backup.exists());
            let backup_value: serde_json::Value = serde_json::from_slice(&std::fs::read(&backup).unwrap()).unwrap();
            assert!(backup_value.get("schema_version").is_none());
            if published {
                assert_eq!(restarted.load_pending("migration-crash").unwrap().unwrap().schema_version, 1);
            } else {
                assert!(restarted.load_pending("migration-crash").is_err());
                assert!(std::fs::read_to_string(record).unwrap().contains("migration-crash"));
            }
        }
    }
    #[test]
    fn duplicate_migration_registration_does_not_replace_original() {
        let mut registry = JournalMigrationRegistry::default();
        registry.register(0, migration_a).unwrap();
        assert!(registry.register(0, migration_b).is_err());
        let value = serde_json::json!({"schema_version": 0});
        let (migrated, _) = registry.migrate(value, 0).unwrap();
        assert_eq!(migrated["schema_version"], 1);
    }
    #[test]
    fn inspection_and_migration_preview_are_read_only() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let mut legacy = serde_json::to_value(journal("inspect-legacy")).unwrap();
        legacy.as_object_mut().unwrap().remove("schema_version");
        legacy.as_object_mut().unwrap().remove("revision");
        let legacy_path = store.record_path("inspect-legacy").unwrap();
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        std::fs::write(&legacy_path, &legacy_bytes).unwrap();
        store.save_pending(&journal("inspect-current")).unwrap();
        std::fs::write(store.record_path("inspect-corrupt").unwrap(), b"{bad").unwrap();
        let inspection = store.inspect_all().unwrap();
        assert_eq!(inspection.entries.len(), 3);
        assert_eq!(inspection.entries.iter().filter(|entry| entry.state == JournalInspectionState::NeedsMigration).count(), 1);
        assert_eq!(inspection.entries.iter().filter(|entry| entry.state == JournalInspectionState::Current).count(), 1);
        assert_eq!(inspection.entries.iter().filter(|entry| entry.state == JournalInspectionState::Malformed).count(), 1);
        let preview = store.preview_migrations().unwrap();
        assert_eq!(preview.migratable.len(), 1);
        assert_eq!(preview.already_current, vec!["inspect-current"]);
        assert_eq!(preview.blocked.len(), 1);
        assert_eq!(std::fs::read(&legacy_path).unwrap(), legacy_bytes);
        assert!(store.list_backups().unwrap().is_empty());
    }

    #[test]
    fn backup_restore_preserves_active_record_and_can_be_migrated_again() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("restore-roundtrip");
        let mut legacy = serde_json::to_value(&expected).unwrap();
        legacy.as_object_mut().unwrap().remove("schema_version");
        legacy.as_object_mut().unwrap().remove("revision");
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        std::fs::write(store.record_path("restore-roundtrip").unwrap(), &legacy_bytes).unwrap();
        store.migrate_pending("restore-roundtrip").unwrap();
        let current_bytes = std::fs::read(store.record_path("restore-roundtrip").unwrap()).unwrap();
        let backups = store.list_backups().unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].schema_version, 0);
        let restored = store.restore_backup("restore-roundtrip", 0).unwrap();
        assert_eq!(restored.restored_schema_version, 0);
        let preserved = restored.preserved_active_path.unwrap();
        assert_eq!(std::fs::read(preserved).unwrap(), current_bytes);
        assert_eq!(std::fs::read(restored.backup_path).unwrap(), legacy_bytes);
        assert!(store.load_pending("restore-roundtrip").is_err());
        store.migrate_pending("restore-roundtrip").unwrap();
        assert_eq!(store.load_pending("restore-roundtrip").unwrap().unwrap(), expected);
    }

    #[test]
    fn backup_retention_keeps_one_and_skips_unverified_active_records() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("retention-safe");
        store.save_pending(&expected).unwrap();
        let active = store.record_path("retention-safe").unwrap();
        let bytes = std::fs::read(&active).unwrap();
        std::fs::write(active.with_extension("json.v0.bak"), &bytes).unwrap();
        std::fs::write(active.with_extension("json.v1.bak"), &bytes).unwrap();
        let pruned = store.prune_backups(1, Duration::ZERO).unwrap();
        assert_eq!(pruned.examined, 2);
        assert_eq!(pruned.removed.len(), 1);
        assert_eq!(store.list_backups().unwrap().len(), 1);
        std::fs::write(&active, b"{corrupt").unwrap();
        std::fs::write(active.with_extension("json.v2.bak"), &bytes).unwrap();
        let skipped = store.prune_backups(1, Duration::ZERO).unwrap();
        assert_eq!(skipped.skipped_unverified, vec!["retention-safe"]);
        assert_eq!(store.list_backups().unwrap().len(), 2);
    }

    #[test]
    fn host_maintenance_service_uses_storage_neutral_contract_end_to_end() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("host-maintenance");
        let mut legacy = serde_json::to_value(&expected).unwrap();
        legacy.as_object_mut().unwrap().remove("schema_version");
        legacy.as_object_mut().unwrap().remove("revision");
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        std::fs::write(store.record_path("host-maintenance").unwrap(), &legacy_bytes).unwrap();

        let service = execution::MoveJournalMaintenanceService::new(&store);
        let inspection = service.inspect().unwrap();
        assert_eq!(inspection.records.len(), 1);
        assert_eq!(inspection.records[0].state, execution::JournalRecordState::NeedsMigration);
        assert!(inspection.records[0].locator.contains("move-"));
        assert_eq!(service.inspect_operation("host-maintenance").unwrap().unwrap().state,
            execution::JournalRecordState::NeedsMigration);
        assert!(service.verify_operation("host-maintenance").is_err());
        assert!(service.inspect_operation("missing-operation").unwrap().is_none());
        let targeted_preview = service.preview_migration("host-maintenance").unwrap().unwrap();
        assert_eq!(targeted_preview.steps, vec![(0, 1)]);
        assert!(service.preview_migration("missing-operation").unwrap().is_none());
        assert_eq!(service.verify().unwrap(), inspection);

        let preview = service.preview_migrations().unwrap();
        assert_eq!(preview.migratable.len(), 1);
        assert_eq!(preview.migratable[0].steps, vec![(0, 1)]);
        assert!(service.list_backups().unwrap().is_empty());
        assert_eq!(std::fs::read(store.record_path("host-maintenance").unwrap()).unwrap(), legacy_bytes);

        let migrated = service.migrate("host-maintenance").unwrap();
        assert_eq!(migrated.applied, vec![(0, 1)]);
        assert!(migrated.backup_id.as_deref().unwrap().contains(".bak"));
        let backups = service.list_backups().unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].operation_id, "host-maintenance");
        assert_eq!(backups[0].schema_version, 0);
        assert!(service.restore_backup("host-maintenance", "unlisted-backup").is_err());
        assert!(service.restore_backup("another-operation", &backups[0].backup_id).is_err());
        let restored = service.restore_backup("host-maintenance", &backups[0].backup_id).unwrap();
        assert_eq!(restored.restored_schema_version, 0);
        assert!(restored.backup_id.contains(".bak"));
        assert!(restored.preserved_active_id.unwrap().contains("pre-restore"));
        assert_eq!(service.inspect().unwrap().records[0].state, execution::JournalRecordState::NeedsMigration);

        service.migrate("host-maintenance").unwrap();
        let pruned = service.prune_backups(execution::JournalBackupRetentionPolicy {
            keep_per_operation: 1,
            minimum_age: Duration::ZERO,
        }).unwrap();
        assert_eq!(pruned.examined, 1);
        assert_eq!(pruned.retained.len(), 1);
        assert!(pruned.removed.is_empty());
    }

    #[test]
    fn host_maintenance_batch_migration_reports_success_current_and_failure() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let mut legacy = serde_json::to_value(journal("batch-legacy")).unwrap();
        legacy.as_object_mut().unwrap().remove("schema_version");
        legacy.as_object_mut().unwrap().remove("revision");
        std::fs::write(store.record_path("batch-legacy").unwrap(), serde_json::to_vec(&legacy).unwrap()).unwrap();
        store.save_pending(&journal("batch-current")).unwrap();
        std::fs::write(store.record_path("batch-corrupt").unwrap(), b"{broken").unwrap();

        let service = execution::MoveJournalMaintenanceService::new(&store);
        let report = service.migrate_all().unwrap();
        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].operation_id, "batch-legacy");
        assert_eq!(report.migrated[0].applied, vec![(0, 1)]);
        assert_eq!(report.already_current, vec!["batch-current"]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].operation_id.as_deref(), Some("batch-corrupt"));
        assert!(store.load_pending("batch-legacy").unwrap().is_some());
        assert!(store.record_path("batch-corrupt").unwrap().exists());
    }

    #[test]
    fn maintenance_capabilities_are_discoverable_and_migration_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        store.save_pending(&journal("already-current")).unwrap();
        let service = execution::MoveJournalMaintenanceService::new(&store);
        let capabilities = service.capabilities();
        assert_eq!(capabilities.contract_version, 1);
        for capability in [
            execution::JournalMaintenanceCapability::Inspect,
            execution::JournalMaintenanceCapability::MigrationPreview,
            execution::JournalMaintenanceCapability::MigrateOne,
            execution::JournalMaintenanceCapability::MigrateAll,
            execution::JournalMaintenanceCapability::BackupInventory,
            execution::JournalMaintenanceCapability::BackupRestore,
            execution::JournalMaintenanceCapability::BackupPrune,
        ] {
            assert!(capabilities.supports(capability));
        }
        let result = service.migrate("already-current").unwrap();
        assert_eq!(result.original_version, CURRENT_JOURNAL_SCHEMA_VERSION);
        assert_eq!(result.current_version, CURRENT_JOURNAL_SCHEMA_VERSION);
        assert!(result.applied.is_empty());
        assert!(result.backup_id.is_none());
        assert!(service.list_backups().unwrap().is_empty());
    }

    #[test]
    fn unsupported_host_maintenance_capabilities_fail_closed() {
        let store = execution::InMemoryMoveJournalStore::default();
        let service = execution::MoveJournalMaintenanceService::new(&store);
        assert!(service.capabilities().operations.is_empty());
        assert_eq!(service.capabilities().contract_version, 1);
        assert!(service.inspect().unwrap_err().to_string().contains("does not support"));
        assert!(service.list_backups().unwrap_err().to_string().contains("does not support"));
    }

    #[test]
    fn batch_migration_continues_after_corrupt_record() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let legacy = journal("batch-legacy");
        let mut value = serde_json::to_value(legacy).unwrap();
        value.as_object_mut().unwrap().remove("schema_version");
        value.as_object_mut().unwrap().remove("revision");
        std::fs::write(store.record_path("batch-legacy").unwrap(), serde_json::to_vec(&value).unwrap()).unwrap();
        store.save_pending(&journal("batch-current")).unwrap();
        std::fs::write(store.record_path("batch-corrupt").unwrap(), b"{bad-json").unwrap();
        let report = store.migrate_all().unwrap();
        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].operation_id, "batch-legacy");
        assert_eq!(report.already_current, vec!["batch-current"]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].operation_id.as_deref(), Some("batch-corrupt"));
        assert_eq!(store.load_pending("batch-legacy").unwrap().unwrap().schema_version, 1);
        assert!(store.record_path("batch-corrupt").unwrap().exists());
    }
    #[test]
    fn legacy_unversioned_record_migrates_with_exact_backup() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("legacy-v0");
        let mut value = serde_json::to_value(&expected).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("schema_version");
        object.remove("revision");
        let original = serde_json::to_vec(&value).unwrap();
        let target = store.record_path("legacy-v0").unwrap();
        std::fs::write(&target, &original).unwrap();
        let report = store.migrate_pending("legacy-v0").unwrap().unwrap();
        assert_eq!(report.applied, vec![(0, 1)]);
        assert_eq!(std::fs::read(report.backup_path.unwrap()).unwrap(), original);
        let migrated = store.load_pending("legacy-v0").unwrap().unwrap();
        assert_eq!(migrated.schema_version, 1);
        assert_eq!(migrated.revision, 0);
        assert_eq!(migrated.operation_id, "legacy-v0");
        assert!(store.migrate_pending("legacy-v0").unwrap().is_none());
    }

    #[test]
    fn malformed_schema_version_is_not_treated_as_legacy() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let target = store.record_path("malformed-version").unwrap();
        let original = br#"{"schema_version":"zero","operation_id":"malformed-version"}"#;
        std::fs::write(&target, original).unwrap();
        assert!(store.migrate_pending("malformed-version").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), original);
        assert!(!target.with_extension("json.v0.bak").exists());
    }
    #[test]
    fn failed_migration_preserves_original_and_future_versions_are_not_downgraded() {
        let directory = tempfile::tempdir().unwrap();
        let target_store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("legacy-failure");
        let mut value = serde_json::to_value(&expected).unwrap();
        value.as_object_mut().unwrap().remove("schema_version");
        let original = serde_json::to_vec(&value).unwrap();
        let target = target_store.record_path("legacy-failure").unwrap();
        std::fs::write(&target, &original).unwrap();
        let mut migrations = JournalMigrationRegistry::default();
        migrations.register(0, |_| Err("intentional failure".into())).unwrap();
        let failing = FilesystemMoveJournalStore::new(directory.path()).with_migrations(migrations);
        assert!(failing.migrate_pending("legacy-failure").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), original);
        assert!(!target.with_extension("json.v0.bak").exists());
        let future = target_store.record_path("future-migration").unwrap();
        let future_bytes = br#"{"schema_version":88,"operation_id":"future-migration"}"#;
        std::fs::write(&future, future_bytes).unwrap();
        assert!(target_store.migrate_pending("future-migration").is_err());
        assert_eq!(std::fs::read(&future).unwrap(), future_bytes);
    }
    #[test]
    fn unsupported_schema_is_classified_and_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let path = store.record_path("future-schema").unwrap();
        std::fs::create_dir_all(directory.path()).unwrap();
        std::fs::write(&path, br#"{"schema_version":99,"operation_id":"future-schema"}"#).unwrap();

        let error = store.load_pending("future-schema").unwrap_err();
        let diagnostic = error.downcast_ref::<JournalRecordError>().unwrap();
        assert_eq!(diagnostic.kind, JournalRecordErrorKind::UnsupportedSchema {
            found: Some(99),
            supported: CURRENT_JOURNAL_SCHEMA_VERSION,
        });
        assert!(path.exists(), "unsupported records must remain available for a newer adapter");
    }

    #[test]
    fn malformed_json_is_classified_and_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let path = store.record_path("malformed-json").unwrap();
        std::fs::create_dir_all(directory.path()).unwrap();
        std::fs::write(&path, b"{not-json").unwrap();

        let error = store.load_pending("malformed-json").unwrap_err();
        let diagnostic = error.downcast_ref::<JournalRecordError>().unwrap();
        assert_eq!(diagnostic.kind, JournalRecordErrorKind::MalformedJson);
        assert!(path.exists());
    }

    #[test]
    fn corrupt_records_are_reported_and_not_silently_removed() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let path = store.record_path("broken").unwrap();
        std::fs::create_dir_all(directory.path()).unwrap();
        std::fs::write(path, b"{not-json").unwrap();
        assert!(store.list_pending().is_err());
    }

    #[test]
    fn removal_is_durable_and_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let expected = journal("remove-me");
        store.save_pending(&expected).unwrap();
        assert!(store.remove_pending("remove-me").unwrap());
        assert!(!store.remove_pending("remove-me").unwrap());
        assert!(store.list_pending().unwrap().is_empty());
    }

    #[test]
    fn maintenance_service_emits_structured_success_failure_and_batch_events() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        let mut legacy = serde_json::to_value(journal("event-legacy")).unwrap();
        legacy.as_object_mut().unwrap().remove("schema_version");
        legacy.as_object_mut().unwrap().remove("revision");
        std::fs::write(store.record_path("event-legacy").unwrap(), serde_json::to_vec(&legacy).unwrap()).unwrap();
        store.save_pending(&journal("event-current")).unwrap();
        std::fs::write(store.record_path("event-corrupt").unwrap(), b"{broken").unwrap();

        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = events.clone();
        let service = execution::MoveJournalMaintenanceService::new(&store)
            .with_event_sink(std::sync::Arc::new(move |event: &execution::JournalMaintenanceEvent| {
                captured.lock().unwrap().push(event.clone());
            }));

        service.inspect().unwrap();
        let batch = service.migrate_all().unwrap();
        assert_eq!(batch.migrated.len(), 1);
        assert_eq!(batch.already_current.len(), 1);
        assert_eq!(batch.failed.len(), 1);
        assert!(service.verify_operation("event-corrupt").is_err());

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].event_version, execution::JOURNAL_MAINTENANCE_EVENT_VERSION);
        assert_eq!(events[0].action, "inspect");
        assert_eq!(events[0].outcome, execution::JournalMaintenanceOutcome::Succeeded);
        assert_eq!(events[1].action, "migrate_all");
        assert_eq!(events[1].outcome, execution::JournalMaintenanceOutcome::Partial);
        assert_eq!(events[1].batch, Some(execution::JournalMaintenanceBatchCounts {
            completed: 1, unchanged: 1, failed: 1, blocked: 0,
        }));
        assert_eq!(events[2].action, "verify_operation");
        assert_eq!(events[2].operation_id.as_deref(), Some("event-corrupt"));
        assert_eq!(events[2].outcome, execution::JournalMaintenanceOutcome::Failed);
        assert!(events[2].detail.as_deref().unwrap().contains("not valid"));
    }

    #[test]
    fn maintenance_audit_history_is_bounded_and_available_without_a_sink() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        store.save_pending(&journal("history-one")).unwrap();
        store.save_pending(&journal("history-two")).unwrap();
        let service = execution::MoveJournalMaintenanceService::new(&store).with_audit_history(2);

        service.inspect_operation("history-one").unwrap();
        service.verify_operation("history-one").unwrap();
        service.inspect_operation("history-two").unwrap();

        let all = service.audit_events(None, 10);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].action, "verify_operation");
        assert_eq!(all[0].operation_id.as_deref(), Some("history-one"));
        assert_eq!(all[1].operation_id.as_deref(), Some("history-two"));
        assert_eq!(service.audit_events(Some("history-one"), 10).len(), 1);
        assert!(service.audit_events(None, 0).is_empty());
    }

    #[test]
    fn filesystem_recovery_leases_are_durable_expiring_and_fenced() {
        let directory = tempfile::tempdir().unwrap();
        let first_store = FilesystemMoveJournalStore::new(directory.path());
        let second_store = FilesystemMoveJournalStore::new(directory.path());
        let first = first_store.acquire("lease-move", "worker-a", 1_000, 100).unwrap().unwrap();
        assert_eq!(first.fencing_token, 1);
        assert!(second_store.acquire("lease-move", "worker-b", 1_050, 100).unwrap().is_none());
        let renewed = second_store.renew(&first, 1_060, 200).unwrap().unwrap();
        assert_eq!(renewed.expires_at_unix_ms, 1_260);
        assert!(first_store.acquire("lease-move", "worker-b", 1_259, 100).unwrap().is_none());
        let second = first_store.acquire("lease-move", "worker-b", 1_260, 100).unwrap().unwrap();
        assert_eq!(second.fencing_token, 2);
        assert!(!second_store.release(&first).unwrap(), "stale owner must not release successor lease");
        assert!(second_store.renew(&first, 1_270, 100).unwrap().is_none());
        assert!(second_store.release(&second).unwrap());
        let third = first_store.acquire("lease-move", "worker-c", 1_300, 100).unwrap().unwrap();
        assert_eq!(third.fencing_token, 3, "fencing token must survive release");
    }

    #[test]
    fn filesystem_recovery_lease_acquisition_is_single_winner_across_store_instances() {
        let directory = tempfile::tempdir().unwrap();
        let stores = (0..8).map(|_| FilesystemMoveJournalStore::new(directory.path())).collect::<Vec<_>>();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(stores.len()));
        let workers = stores.into_iter().enumerate().map(|(index, store)| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                store.acquire("contended-move", &format!("worker-{index}"), 5_000, 10_000).unwrap()
            })
        }).collect::<Vec<_>>();
        let winners = workers.into_iter().filter_map(|worker| worker.join().unwrap()).collect::<Vec<_>>();
        assert_eq!(winners.len(), 1);
        assert_eq!(winners[0].fencing_token, 1);
    }

    #[test]
    fn maintenance_event_observer_panic_does_not_change_operation_result() {
        let directory = tempfile::tempdir().unwrap();
        let store = FilesystemMoveJournalStore::new(directory.path());
        store.save_pending(&journal("observer-panic")).unwrap();
        let service = execution::MoveJournalMaintenanceService::new(&store)
            .with_event_sink(std::sync::Arc::new(|_: &execution::JournalMaintenanceEvent| {
                panic!("observer failure must be isolated");
            }));
        assert_eq!(service.inspect().unwrap().records.len(), 1);
    }

}
