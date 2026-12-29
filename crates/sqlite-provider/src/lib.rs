//! Durable SQLite-backed resource provider.
//!
//! Resource metadata, opaque payloads, idempotency outcomes, and fencing
//! generations share one SQLite transaction. SQLite's write lock serializes
//! independent provider instances and processes using the same database file.

use anyhow::{Context, bail};
use execution::ProviderExecutionEngine;
use provider::{
    OperationKind, OperationRequest, PlannedOperation,
    ProviderCapabilities, ProviderExecutionOutput, ProviderOperationStatus,
    ResourcePayload, ResourceProvider,
};
use resource::ResourceDescriptor;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SQLITE_PROVIDER_ID: &str = "sqlite";
const DATABASE_SCHEMA_VERSION: i64 = 1;

/// A persistent provider whose mutation, idempotency record, and fencing state
/// are committed atomically in one SQLite transaction.
pub struct SqliteProvider {
    path: PathBuf,
    connection: Mutex<Connection>,
}

impl std::fmt::Debug for SqliteProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SqliteProvider").field("path", &self.path).finish_non_exhaustive()
    }
}

impl SqliteProvider {
    /// Open or create a durable database at `path`.
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating SQLite provider directory '{}'", parent.display()))?;
        }
        let connection = Connection::open(&path)
            .with_context(|| format!("opening SQLite provider database '{}'", path.display()))?;
        Self::configure(connection, path)
    }

    fn configure(connection: Connection, path: PathBuf) -> anyhow::Result<Self> {
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA wal_autocheckpoint = 1000;"
        )?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        anyhow::ensure!(
            version <= DATABASE_SCHEMA_VERSION,
            "SQLite provider database schema version {version} is newer than supported version {DATABASE_SCHEMA_VERSION}"
        );
        if version == 0 {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(
                "CREATE TABLE resources (
                    id TEXT PRIMARY KEY NOT NULL,
                    descriptor_json TEXT NOT NULL,
                    payload BLOB,
                    media_type TEXT
                 );
                 CREATE TABLE idempotency (
                    operation_key TEXT PRIMARY KEY NOT NULL,
                    logical_request_json TEXT NOT NULL,
                    output_json TEXT NOT NULL
                 );
                 CREATE TABLE fencing (
                    scope TEXT PRIMARY KEY NOT NULL,
                    highest_token INTEGER NOT NULL CHECK(highest_token > 0)
                 );
                 PRAGMA user_version = 1;"
            )?;
            transaction.commit()?;
        }
        Ok(Self { path, connection: Mutex::new(connection) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Open this provider and return a provider-backed execution engine.
    ///
    /// The returned engine can be injected into a Bro host or composed with
    /// additional providers by registering them on the engine before sharing it.
    pub fn open_engine(path: impl AsRef<Path>) -> anyhow::Result<ProviderExecutionEngine> {
        let provider = Arc::new(Self::open(path)?);
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(provider)?;
        Ok(engine)
    }

    fn lock(&self) -> anyhow::Result<std::sync::MutexGuard<'_, Connection>> {
        self.connection.lock().map_err(|_| anyhow::anyhow!("SQLite provider connection lock was poisoned"))
    }

    fn logical_request(request: &OperationRequest) -> anyhow::Result<String> {
        let mut logical = request.clone();
        logical.idempotency_key = None;
        logical.fencing = None;
        Ok(serde_json::to_string(&logical)?)
    }

    fn validate_operation(&self, operation: &PlannedOperation) -> anyhow::Result<()> {
        anyhow::ensure!(operation.provider == SQLITE_PROVIDER_ID,
            "SQLite provider received operation assigned to '{}'", operation.provider);
        for resource in &operation.request.inputs {
            resource.validate()?;
            anyhow::ensure!(resource.provider.as_deref() == Some(SQLITE_PROVIDER_ID),
                "SQLite provider cannot operate on resource '{}' owned by {:?}",
                resource.id, resource.provider);
        }
        let mut identities = std::collections::BTreeSet::new();
        for resource in &operation.request.inputs {
            anyhow::ensure!(identities.insert(resource.id.as_str()),
                "SQLite provider received duplicate input resource '{}'", resource.id);
        }
        match operation.request.kind {
            OperationKind::Discover => {
                anyhow::ensure!(operation.request.inputs.is_empty(),
                    "SQLite '{}' does not accept input resources", operation.request.kind.as_str());
            }
            OperationKind::Create => {
                anyhow::ensure!(operation.request.inputs.is_empty(),
                    "SQLite create does not accept input resources");
                if let Some(resource) = operation.request.parameters.get("resource") {
                    anyhow::ensure!(!operation.request.parameters.contains_key("targets"),
                        "SQLite create cannot combine 'resource' and 'targets' parameters");
                    let resource: ResourceDescriptor = serde_json::from_value(resource.clone())
                        .context("SQLite create parameter 'resource' must be a resource descriptor")?;
                    resource.validate()?;
                    anyhow::ensure!(resource.provider.as_deref().is_none_or(|id| id == SQLITE_PROVIDER_ID),
                        "SQLite provider cannot create a resource owned by another provider");
                } else {
                    let targets = operation.request.parameters.get("targets")
                        .and_then(Value::as_array)
                        .context("SQLite create requires an array parameter 'targets'")?;
                    anyhow::ensure!(!targets.is_empty(), "SQLite create requires at least one target");
                    let mut target_ids = std::collections::BTreeSet::new();
                    for target in targets {
                        let target = target.as_str().context("SQLite create targets must be strings")?;
                        anyhow::ensure!(!target.trim().is_empty(), "SQLite create target cannot be empty");
                        anyhow::ensure!(target_ids.insert(target),
                            "SQLite create received duplicate target '{target}'");
                    }
                    if let Some(kind) = operation.request.parameters.get("kind") {
                        anyhow::ensure!(kind.as_str().is_some_and(|value| !value.trim().is_empty()),
                            "SQLite create parameter 'kind' must be a non-empty string");
                    }
                }
            }
            OperationKind::Read | OperationKind::Delete | OperationKind::Write => {
                anyhow::ensure!(!operation.request.inputs.is_empty(),
                    "SQLite '{}' requires at least one input resource", operation.request.kind.as_str());
            }
            OperationKind::Copy | OperationKind::Move => {
                anyhow::ensure!(operation.request.inputs.len() == 1,
                    "SQLite '{}' requires exactly one input resource", operation.request.kind.as_str());
                let new_id = operation.request.parameters.get("new_id")
                    .or_else(|| operation.request.parameters.get("destination"))
                    .and_then(Value::as_str)
                    .context("SQLite copy/move requires string parameter 'destination' or 'new_id'")?;
                anyhow::ensure!(!new_id.trim().is_empty(), "SQLite copy/move parameter 'new_id' cannot be empty");
            }
            OperationKind::Search => bail!("SQLite provider does not implement search"),
        }
        if let Some(content) = operation.request.parameters.get("content") {
            anyhow::ensure!(content.as_str().is_some(), "SQLite write parameter 'content' must be a string");
        }
        if let Some(location) = operation.request.parameters.get("location") {
            anyhow::ensure!(location.as_str().is_some_and(|value| !value.trim().is_empty()),
                "SQLite write parameter 'location' must be a non-empty string");
        }
        if let Some(attributes) = operation.request.parameters.get("attributes") {
            anyhow::ensure!(attributes.is_object(), "SQLite write parameter 'attributes' must be an object");
        }
        for payload in &operation.request.payloads {
            payload.validate()?;
            anyhow::ensure!(operation.request.kind == OperationKind::Write,
                "SQLite content payloads are only supported on Write");
            anyhow::ensure!(operation.request.inputs.iter().any(|resource| resource.id == payload.resource_id),
                "SQLite payload resource '{}' is not an operation input", payload.resource_id);
        }
        if let Some(fencing) = &operation.request.fencing {
            anyhow::ensure!(!fencing.scope.trim().is_empty() && fencing.token > 0,
                "SQLite fencing token requires a non-empty scope and positive generation");
        }
        if let Some(key) = &operation.request.idempotency_key {
            anyhow::ensure!(!key.trim().is_empty(), "SQLite idempotency key cannot be empty");
        }
        Ok(())
    }

    fn load_resource(transaction: &Transaction<'_>, id: &str) -> anyhow::Result<(ResourceDescriptor, Option<Vec<u8>>, Option<String>)> {
        let record = transaction.query_row(
            "SELECT descriptor_json, payload, media_type FROM resources WHERE id = ?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<Vec<u8>>>(1)?, row.get::<_, Option<String>>(2)?)),
        ).optional()?.with_context(|| format!("SQLite resource '{id}' does not exist"))?;
        let descriptor = serde_json::from_str(&record.0)
            .with_context(|| format!("decoding SQLite resource '{id}'"))?;
        Ok((descriptor, record.1, record.2))
    }

    fn insert_resource(
        transaction: &Transaction<'_>,
        resource: &ResourceDescriptor,
        payload: Option<&[u8]>,
        media_type: Option<&str>,
    ) -> anyhow::Result<()> {
        resource.validate()?;
        let encoded = serde_json::to_string(resource)?;
        transaction.execute(
            "INSERT INTO resources(id, descriptor_json, payload, media_type)
             VALUES(?1, ?2, ?3, ?4)",
            params![resource.id, encoded, payload, media_type],
        )?;
        Ok(())
    }

    fn save_resource(
        transaction: &Transaction<'_>,
        resource: &ResourceDescriptor,
        payload: Option<&[u8]>,
        media_type: Option<&str>,
    ) -> anyhow::Result<()> {
        resource.validate()?;
        let encoded = serde_json::to_string(resource)?;
        if payload.is_some() {
            transaction.execute(
                "UPDATE resources SET descriptor_json = ?2, payload = ?3, media_type = ?4 WHERE id = ?1",
                params![resource.id, encoded, payload, media_type],
            )?;
        } else {
            transaction.execute(
                "UPDATE resources SET descriptor_json = ?2 WHERE id = ?1",
                params![resource.id, encoded],
            )?;
        }
        anyhow::ensure!(transaction.changes() == 1, "SQLite resource '{}' disappeared during update", resource.id);
        Ok(())
    }

    fn apply(transaction: &Transaction<'_>, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        let mut output = ProviderExecutionOutput::default();
        match operation.request.kind {
            OperationKind::Discover => {
                let root = operation.request.parameters.get("root").and_then(Value::as_str);
                let kind = operation.request.parameters.get("kind").and_then(Value::as_str);
                let recursive = operation.request.parameters.get("recursive")
                    .and_then(Value::as_bool).unwrap_or(true);
                let mut statement = transaction.prepare("SELECT descriptor_json FROM resources ORDER BY id")?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                for row in rows {
                    let resource: ResourceDescriptor = serde_json::from_str(&row?)?;
                    if kind.is_some_and(|kind| resource.kind.as_str() != kind) {
                        continue;
                    }
                    if let Some(root) = root {
                        let locator = resource.location.as_deref().unwrap_or(&resource.id);
                        let root = root.trim_end_matches('/');
                        let Some(relative) = locator.strip_prefix(root) else {
                            if locator == root { output.resources.push(resource); }
                            continue;
                        };
                        if !relative.is_empty() && !relative.starts_with('/') && !relative.starts_with("://") {
                            continue;
                        }
                        let relative = relative.trim_start_matches('/');
                        if !recursive && relative.contains('/') {
                            continue;
                        }
                    }
                    output.resources.push(resource);
                }
            }
            OperationKind::Create => {
                if let Some(value) = operation.request.parameters.get("resource") {
                    // Preserve the low-level descriptor API used by provider hosts.
                    let mut resource: ResourceDescriptor = serde_json::from_value(value.clone())
                        .context("SQLite create parameter 'resource' must be a resource descriptor")?;
                    anyhow::ensure!(resource.provider.as_deref().is_none_or(|id| id == SQLITE_PROVIDER_ID),
                        "SQLite provider cannot create a resource owned by another provider");
                    resource.provider = Some(SQLITE_PROVIDER_ID.to_owned());
                    resource.validate()?;
                    Self::insert_resource(transaction, &resource, None, None)?;
                    output.resources.push(resource);
                } else {
                    // The generic CLI create contract is a list of opaque locators
                    // plus an optional provider-defined kind. Resolve no filesystem
                    // semantics here; persist each locator as the resource identity.
                    let targets = operation.request.parameters["targets"].as_array()
                        .expect("targets validated");
                    let kind = operation.request.parameters.get("kind")
                        .and_then(Value::as_str).unwrap_or("resource");
                    for target in targets {
                        let locator = target.as_str().expect("targets validated");
                        let resource = ResourceDescriptor::new(
                            locator,
                            kind,
                            Some(locator.to_owned()),
                        )?.with_provider(SQLITE_PROVIDER_ID);
                        Self::insert_resource(transaction, &resource, None, None)?;
                        output.resources.push(resource);
                    }
                }
            }
            OperationKind::Read => {
                for input in &operation.request.inputs {
                    let (resource, bytes, media_type) = Self::load_resource(transaction, &input.id)?;
                    output.resources.push(resource.clone());
                    if let Some(bytes) = bytes {
                        output.payloads.push(ResourcePayload::new(resource.id, bytes)?
                            .with_optional_media_type(media_type)?);
                    }
                }
            }
            OperationKind::Copy => {
                let input = &operation.request.inputs[0];
                let (mut resource, payload, media_type) = Self::load_resource(transaction, &input.id)?;
                let new_id = operation.request.parameters.get("new_id")
                    .or_else(|| operation.request.parameters.get("destination"))
                    .and_then(Value::as_str).expect("destination validated").to_owned();
                resource.id = new_id.clone();
                if let Some(destination) = operation.request.parameters.get("destination").and_then(Value::as_str) {
                    resource.location = Some(destination.to_owned());
                }
                if let Some(location) = operation.request.parameters.get("new_location") {
                    let location = location.as_str().context("SQLite copy parameter 'new_location' must be a string")?;
                    anyhow::ensure!(!location.trim().is_empty(), "SQLite copy parameter 'new_location' cannot be empty");
                    resource.location = Some(location.to_owned());
                }
                Self::insert_resource(transaction, &resource, payload.as_deref(), media_type.as_deref())?;
                output.resources.push(resource);
            }
            OperationKind::Move => {
                let input = &operation.request.inputs[0];
                let (mut resource, payload, media_type) = Self::load_resource(transaction, &input.id)?;
                let new_id = operation.request.parameters.get("new_id")
                    .or_else(|| operation.request.parameters.get("destination"))
                    .and_then(Value::as_str).expect("destination validated").to_owned();
                resource.id = new_id.clone();
                if let Some(destination) = operation.request.parameters.get("destination").and_then(Value::as_str) {
                    resource.location = Some(destination.to_owned());
                }
                if let Some(location) = operation.request.parameters.get("new_location") {
                    let location = location.as_str().context("SQLite move parameter 'new_location' must be a string")?;
                    anyhow::ensure!(!location.trim().is_empty(), "SQLite move parameter 'new_location' cannot be empty");
                    resource.location = Some(location.to_owned());
                }
                if resource.id != input.id {
                    Self::insert_resource(transaction, &resource, payload.as_deref(), media_type.as_deref())?;
                    transaction.execute("DELETE FROM resources WHERE id = ?1", [&input.id])?;
                } else {
                    Self::save_resource(transaction, &resource, payload.as_deref(), media_type.as_deref())?;
                }
                output.resources.push(resource);
            }
            OperationKind::Delete => {
                for input in &operation.request.inputs {
                    let (resource, _, _) = Self::load_resource(transaction, &input.id)?;
                    output.resources.push(resource);
                }
                for resource in &output.resources {
                    transaction.execute("DELETE FROM resources WHERE id = ?1", [&resource.id])?;
                }
            }
            OperationKind::Write => {
                let attributes = operation.request.parameters.get("attributes").and_then(Value::as_object);
                let location = operation.request.parameters.get("location").and_then(Value::as_str);
                let content = operation.request.parameters.get("content").and_then(Value::as_str);
                for input in &operation.request.inputs {
                    let (mut resource, _, _) = Self::load_resource(transaction, &input.id)?;
                    if let Some(attributes) = attributes {
                        for (key, value) in attributes {
                            resource.attributes.insert(key.clone(), value.clone());
                        }
                    }
                    if let Some(location) = location {
                        resource.location = Some(location.to_owned());
                    }
                    resource.validate()?;
                    let supplied_payload = operation.request.payloads.iter()
                        .find(|payload| payload.resource_id == resource.id);
                    let inline_payload = content.map(|value| {
                        ResourcePayload::new(resource.id.clone(), value.as_bytes().to_vec())
                            .and_then(|payload| payload.with_media_type("text/plain; charset=utf-8"))
                    }).transpose()?;
                    let payload = supplied_payload.cloned().or(inline_payload);
                    Self::save_resource(
                        transaction,
                        &resource,
                        payload.as_ref().map(|payload| payload.bytes.as_slice()),
                        payload.as_ref().and_then(|payload| payload.media_type.as_deref()),
                    )?;
                    if let Some(payload) = payload {
                        output.payloads.push(payload);
                    }
                    output.resources.push(resource);
                }
            }
            OperationKind::Search => bail!("SQLite provider does not implement search"),
        }
        Ok(output)
    }

    fn execute_transaction(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        self.validate_operation(operation)?;
        let mut connection = self.lock()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if let Some(fencing) = &operation.request.fencing {
            let highest: Option<i64> = transaction.query_row(
                "SELECT highest_token FROM fencing WHERE scope = ?1",
                [&fencing.scope],
                |row| row.get(0),
            ).optional()?;
            let highest = highest.unwrap_or(0);
            let requested = i64::try_from(fencing.token).context("SQLite fencing token exceeds signed 64-bit storage")?;
            anyhow::ensure!(requested >= highest,
                "stale fencing token {} for scope '{}' (highest accepted token is {})",
                requested, fencing.scope, highest);
            if requested > highest {
                transaction.execute(
                    "INSERT INTO fencing(scope, highest_token) VALUES(?1, ?2)
                     ON CONFLICT(scope) DO UPDATE SET highest_token = excluded.highest_token",
                    params![fencing.scope, requested],
                )?;
            }
        }

        let logical_request = Self::logical_request(&operation.request)?;
        if let Some(key) = operation.request.idempotency_key.as_deref() {
            let cached: Option<(String, String)> = transaction.query_row(
                "SELECT logical_request_json, output_json FROM idempotency WHERE operation_key = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            if let Some((cached_request, cached_output)) = cached {
                anyhow::ensure!(cached_request == logical_request,
                    "idempotency key '{key}' was already used for a different logical request");
                let output: ProviderExecutionOutput = serde_json::from_str(&cached_output)?;
                transaction.commit()?;
                return Ok(output);
            }
        }

        transaction.execute_batch("SAVEPOINT mutation")?;
        let output = match Self::apply(&transaction, operation) {
            Ok(output) => output,
            Err(error) => {
                transaction.execute_batch("ROLLBACK TO mutation; RELEASE mutation")?;
                if operation.request.fencing.is_some() {
                    transaction.commit()?;
                } else {
                    transaction.rollback()?;
                }
                return Err(error);
            }
        };
        transaction.execute_batch("RELEASE mutation")?;

        if let Some(key) = operation.request.idempotency_key.as_deref() {
            transaction.execute(
                "INSERT INTO idempotency(operation_key, logical_request_json, output_json)
                 VALUES(?1, ?2, ?3)",
                params![key, logical_request, serde_json::to_string(&output)?],
            )?;
        }
        #[cfg(test)]
        crash_at_commit_boundary("before_commit");
        transaction.commit()?;
        #[cfg(test)]
        crash_at_commit_boundary("after_commit");
        Ok(output)
    }
}

#[cfg(test)]
fn crash_at_commit_boundary(stage: &str) {
    if std::env::var("BRO_SQLITE_CRASH_AT").as_deref() == Ok(stage) {
        std::process::abort();
    }
}

impl ResourceProvider for SqliteProvider {
    fn id(&self) -> &str { SQLITE_PROVIDER_ID }

    fn capabilities(&self) -> ProviderCapabilities {
        let mut capabilities = ProviderCapabilities::new([
            OperationKind::Discover, OperationKind::Read, OperationKind::Create,
            OperationKind::Copy, OperationKind::Move, OperationKind::Delete, OperationKind::Write,
        ]).with_payload_write();
        for kind in [OperationKind::Create, OperationKind::Copy, OperationKind::Move, OperationKind::Delete, OperationKind::Write] {
            capabilities = capabilities.with_durable_idempotency(kind).with_durable_fencing(kind);
        }
        capabilities
    }

    fn validate(&self, operation: &PlannedOperation) -> anyhow::Result<()> {
        self.validate_operation(operation)
    }

    fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        Ok(self.execute_transaction(operation)?.resources)
    }

    fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        self.execute_transaction(operation)
    }

    fn operation_status(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderOperationStatus> {
        self.validate_operation(operation)?;
        let key = operation.request.idempotency_key.as_deref()
            .context("SQLite operation status requires an idempotency key")?;
        let logical_request = Self::logical_request(&operation.request)?;
        let connection = self.lock()?;
        let cached: Option<(String, String)> = connection.query_row(
            "SELECT logical_request_json, output_json FROM idempotency WHERE operation_key = ?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        match cached {
            Some((cached_request, output)) => {
                anyhow::ensure!(cached_request == logical_request,
                    "idempotency key '{key}' was already used for a different logical request");
                Ok(ProviderOperationStatus::Committed(serde_json::from_str(&output)?))
            }
            None => Ok(ProviderOperationStatus::Unknown),
        }
    }
}

trait OptionalMediaType {
    fn with_optional_media_type(self, media_type: Option<String>) -> anyhow::Result<Self>
    where Self: Sized;
}

impl OptionalMediaType for ResourcePayload {
    fn with_optional_media_type(self, media_type: Option<String>) -> anyhow::Result<Self> {
        match media_type {
            Some(media_type) => self.with_media_type(media_type),
            None => Ok(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use provider::restart_testing::run_provider_restart_conformance;
    use std::sync::Arc;
    use tempfile::tempdir;

    fn resource(id: &str) -> anyhow::Result<ResourceDescriptor> {
        ResourceDescriptor::new(id, "record", Some(format!("sqlite://{id}")))
            .map(|resource| resource.with_attribute("status", "new"))
    }

    fn run(provider: &SqliteProvider, request: OperationRequest) -> anyhow::Result<ProviderExecutionOutput> {
        provider.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request,
        })
    }

    #[test]
    fn sqlite_provider_crash_child() -> anyhow::Result<()> {
        let Ok(stage) = std::env::var("BRO_SQLITE_CRASH_CHILD_STAGE") else {
            return Ok(());
        };
        let path = std::env::var_os("BRO_SQLITE_CRASH_CHILD_DATABASE")
            .context("missing crash-test database path")?;
        let provider = SqliteProvider::open(path)?;
        run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("crash/record")?)?)
            .with_idempotency_key("crash:create")
            .with_fencing("crash:create", 7))?;
        anyhow::bail!("crash injection at '{stage}' did not terminate the child");
    }

    #[test]
    fn process_crash_at_sqlite_commit_boundaries_is_recoverable() -> anyhow::Result<()> {
        use std::process::Command;

        for (stage, should_commit) in [("before_commit", false), ("after_commit", true)] {
            let directory = tempdir()?;
            let path = directory.path().join("crash.sqlite");
            let output = Command::new(std::env::current_exe()?)
                .args(["--exact", "tests::sqlite_provider_crash_child", "--nocapture"])
                .env("BRO_SQLITE_CRASH_CHILD_STAGE", stage)
                .env("BRO_SQLITE_CRASH_CHILD_DATABASE", &path)
                .env("BRO_SQLITE_CRASH_AT", stage)
                .output()?;
            anyhow::ensure!(!output.status.success(),
                "crash child unexpectedly succeeded at {stage}: {}",
                String::from_utf8_lossy(&output.stdout));
            let reopened = SqliteProvider::open(&path)?;
            let operation = PlannedOperation {
                provider: SQLITE_PROVIDER_ID.to_owned(),
                request: OperationRequest::new(OperationKind::Create)
                    .with_parameter("resource", serde_json::to_value(resource("crash/record")?)?)
                    .with_idempotency_key("crash:create")
                    .with_fencing("crash:create", 7),
            };
            let status = reopened.operation_status(&operation)?;
            let discovery = run(&reopened, OperationRequest::new(OperationKind::Discover))?;
            if should_commit {
                assert!(matches!(status, ProviderOperationStatus::Committed(_)),
                    "committed operation missing after crash at {stage}");
                assert_eq!(discovery.resources.len(), 1);
                assert_eq!(discovery.resources[0].id, "crash/record");
            } else {
                assert!(matches!(status, ProviderOperationStatus::Unknown),
                    "uncommitted operation unexpectedly visible after crash at {stage}");
                assert!(discovery.resources.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn open_engine_executes_plans_and_exposes_restart_safe_capabilities() -> anyhow::Result<()> {
        use execution::ExecutionEngine;

        let directory = tempdir()?;
        let engine = SqliteProvider::open_engine(directory.path().join("engine.sqlite"))?;
        let operation = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(resource("engine/record")?)?),
        };
        let mut plan = provider::ExecutionPlan::new();
        plan.push(operation);
        let preview = engine.preview(&plan)?;
        assert_eq!(preview.steps.len(), 1);
        let result = engine.execute(&plan)?;
        assert_eq!(result[0].output[0].id, "engine/record");
        let capabilities = engine.providers().get(SQLITE_PROVIDER_ID)
            .context("SQLite provider was not registered")?.capabilities();
        assert_eq!(capabilities.idempotency_durability(OperationKind::Create),
            Some(provider::ProviderGuaranteeDurability::RestartSafe));
        assert_eq!(capabilities.fencing_durability(OperationKind::Delete),
            Some(provider::ProviderGuaranteeDurability::RestartSafe));
        Ok(())
    }

    #[test]
    fn sqlite_provider_creates_multiple_opaque_targets_and_rejects_duplicates() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let provider = SqliteProvider::open(directory.path().join("targets.sqlite"))?;
        let created = run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("targets", serde_json::json!(["queue://jobs/one", "queue://jobs/two"]))
            .with_parameter("kind", "queue_record"))?;
        assert_eq!(created.resources.len(), 2);
        assert!(created.resources.iter().all(|resource|
            resource.provider.as_deref() == Some(SQLITE_PROVIDER_ID)
                && resource.kind.as_str() == "queue_record"));
        let discovered = run(&provider, OperationRequest::new(OperationKind::Discover))?;
        assert_eq!(discovered.resources.len(), 2);
        assert!(run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("targets", serde_json::json!(["queue://jobs/one", "queue://jobs/one"]))).is_err());
        Ok(())
    }

    #[test]
    fn sqlite_discover_applies_opaque_locator_prefix_and_kind_filters() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let provider = SqliteProvider::open(directory.path().join("discover.sqlite"))?;
        run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("targets", serde_json::json!([
                "queue://jobs/one",
                "queue://jobs/two",
                "queue://jobs/archive/three",
                "queue://users/one"
            ]))
            .with_parameter("kind", "queue_record"))?;
        let listed = run(&provider, OperationRequest::new(OperationKind::Discover)
            .with_parameter("root", "queue://jobs")
            .with_parameter("kind", "queue_record")
            .with_parameter("recursive", false))?;
        assert_eq!(listed.resources.iter().map(|resource| resource.id.as_str()).collect::<Vec<_>>(),
            vec!["queue://jobs/one", "queue://jobs/two"]);
        Ok(())
    }

    #[test]
    fn sqlite_provider_supports_transactional_resource_lifecycle() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("lifecycle.sqlite");
        let provider = SqliteProvider::open(&path)?;
        let created = run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        assert_eq!(created.resources[0].provider.as_deref(), Some(SQLITE_PROVIDER_ID));

        let read = run(&provider, OperationRequest::new(OperationKind::Read)
            .with_inputs(created.resources.clone()))?;
        assert_eq!(read.resources, created.resources);

        let copied = run(&provider, OperationRequest::new(OperationKind::Copy)
            .with_inputs(created.resources.clone())
            .with_parameter("new_id", "records/2"))?;
        assert_eq!(copied.resources[0].id, "records/2");

        let moved = run(&provider, OperationRequest::new(OperationKind::Move)
            .with_inputs(copied.resources)
            .with_parameter("new_id", "records/3"))?;
        assert_eq!(moved.resources[0].id, "records/3");

        let written = run(&provider, OperationRequest::new(OperationKind::Write)
            .with_inputs(moved.resources.clone())
            .with_parameter("attributes", serde_json::json!({"status":"updated","revision":2})))?;
        assert_eq!(written.resources[0].attributes["status"], "updated");

        let deleted = run(&provider, OperationRequest::new(OperationKind::Delete)
            .with_inputs(written.resources))?;
        assert_eq!(deleted.resources[0].id, "records/3");
        let discovered = run(&provider, OperationRequest::new(OperationKind::Discover))?;
        assert_eq!(discovered.resources.len(), 1);
        assert_eq!(discovered.resources[0].id, "records/1");
        Ok(())
    }


    #[test]
    fn durable_mutation_idempotency_and_fencing_survive_reopen() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("resources.sqlite");
        let provider = SqliteProvider::open(&path)?;
        let initial = resource("records/1")?;
        let created = provider.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(initial)?),
        })?;
        let request = OperationRequest::new(OperationKind::Delete)
            .with_inputs(created.resources)
            .with_idempotency_key("restart:delete:1");
        let factory_path = path.clone();
        let report = run_provider_restart_conformance(
            || Ok(Arc::new(SqliteProvider::open(&factory_path)?) as Arc<dyn ResourceProvider>),
            request,
            "restart:delete",
            10,
        )?;
        assert!(report.recovered_original_result);
        assert!(report.stale_token_rejected);
        let reopened = SqliteProvider::open(&path)?;
        assert!(reopened.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Read)
                .with_inputs([resource("records/1")?.with_provider(SQLITE_PROVIDER_ID)]),
        }).is_err());
        Ok(())
    }

    #[test]
    fn failed_fenced_mutation_persists_generation_without_partial_resource_changes() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("resources.sqlite");
        let provider = SqliteProvider::open(&path)?;
        let initial = resource("records/1")?.with_provider(SQLITE_PROVIDER_ID);
        let create = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&initial)?),
        };
        provider.execute_with_data(&create)?;
        // Force a transactional failure by colliding with an existing resource.
        let second = resource("records/2")?.with_provider(SQLITE_PROVIDER_ID);
        provider.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(second)?),
        })?;
        let collision = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Move)
                .with_inputs([initial.clone()])
                .with_parameter("new_id", "records/2")
                .with_fencing("scope", 20),
        };
        assert!(provider.execute_with_data(&collision).is_err());
        let stale = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Delete)
                .with_inputs([initial])
                .with_fencing("scope", 19),
        };
        assert!(provider.execute_with_data(&stale).unwrap_err().to_string().contains("stale fencing token"));
        let read = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Read)
                .with_inputs([resource("records/1")?.with_provider(SQLITE_PROVIDER_ID)]),
        };
        assert_eq!(provider.execute_with_data(&read)?.resources.len(), 1);
        Ok(())
    }

    #[test]
    fn independent_connections_serialize_duplicate_idempotent_mutations() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("resources.sqlite");
        let seed = SqliteProvider::open(&path)?;
        let initial = resource("records/1")?;
        seed.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(initial.clone())?),
        })?;
        drop(seed);

        let mut workers = Vec::new();
        for _ in 0..8 {
            let path = path.clone();
            let input = initial.clone().with_provider(SQLITE_PROVIDER_ID);
            workers.push(std::thread::spawn(move || -> anyhow::Result<ProviderExecutionOutput> {
                let provider = SqliteProvider::open(path)?;
                let operation = PlannedOperation {
                    provider: SQLITE_PROVIDER_ID.to_owned(),
                    request: OperationRequest::new(OperationKind::Delete)
                        .with_inputs([input])
                        .with_idempotency_key("concurrent:delete")
                        .with_fencing("concurrent", 5),
                };
                provider.execute_with_data(&operation)
            }));
        }
        let results = workers.into_iter().map(|worker| worker.join().expect("worker thread")).collect::<anyhow::Result<Vec<_>>>()?;
        assert!(results.iter().all(|result| result == &results[0]));
        let reopened = SqliteProvider::open(&path)?;
        let status = reopened.operation_status(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Delete)
                .with_inputs([initial.with_provider(SQLITE_PROVIDER_ID)])
                .with_idempotency_key("concurrent:delete")
                .with_fencing("concurrent", 5),
        })?;
        assert!(matches!(status, ProviderOperationStatus::Committed(_)));
        Ok(())
    }

    #[test]
    fn idempotency_key_cannot_be_reused_for_a_different_mutation() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("idempotency.sqlite");
        let provider = SqliteProvider::open(&path)?;
        let created = run(&provider, OperationRequest::new(OperationKind::Create)
            .with_parameter("resource", serde_json::to_value(resource("records/1")?)?))?;
        let first = OperationRequest::new(OperationKind::Write)
            .with_inputs(created.resources.clone())
            .with_parameter("attributes", serde_json::json!({"status":"first"}))
            .with_idempotency_key("same-key");
        let committed = run(&provider, first)?;
        assert_eq!(committed.resources[0].attributes["status"], "first");

        let conflicting = OperationRequest::new(OperationKind::Write)
            .with_inputs(created.resources.clone())
            .with_parameter("attributes", serde_json::json!({"status":"different"}))
            .with_idempotency_key("same-key");
        assert!(run(&provider, conflicting).unwrap_err().to_string().contains("different logical request"));

        let read = run(&provider, OperationRequest::new(OperationKind::Read)
            .with_inputs(created.resources))?;
        assert_eq!(read.resources[0].attributes["status"], "first");
        Ok(())
    }

    #[test]
    fn payload_bytes_are_committed_and_restored_with_resource() -> anyhow::Result<()> {
        let directory = tempdir()?;
        let path = directory.path().join("resources.sqlite");
        let provider = SqliteProvider::open(&path)?;
        let initial = resource("objects/1")?;
        let created = provider.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(initial)?),
        })?;
        let payload = ResourcePayload::new("objects/1", vec![0, 255, 1, 2])?
            .with_media_type("application/octet-stream")?;
        let write = PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Write)
                .with_inputs(created.resources)
                .with_payloads([payload])
                .with_idempotency_key("payload:write"),
        };
        provider.execute_with_data(&write)?;
        drop(provider);
        let reopened = SqliteProvider::open(&path)?;
        let read = reopened.execute_with_data(&PlannedOperation {
            provider: SQLITE_PROVIDER_ID.to_owned(),
            request: OperationRequest::new(OperationKind::Read)
                .with_inputs([resource("objects/1")?.with_provider(SQLITE_PROVIDER_ID)]),
        })?;
        assert_eq!(read.payloads[0].bytes, vec![0, 255, 1, 2]);
        assert_eq!(read.payloads[0].media_type.as_deref(), Some("application/octet-stream"));
        Ok(())
    }
}
