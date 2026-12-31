# filesystem-journal

Provides an optional durable filesystem implementation of the host-owned `execution::MoveJournalStore` contract.

This crate is an integration adapter, not part of the execution core. The execution crate remains independent of filesystem paths and storage formats. Hosts choose this adapter only when local filesystem persistence is appropriate; database, object-store, encrypted, and remote journal implementations remain possible.

Records are versioned JSON files keyed by a hex-encoded operation ID. Writes use a same-directory temporary file, file synchronization, atomic rename, and directory synchronization. A cross-process exclusive lock serializes store operations. Existing operation IDs are idempotent only when the complete journal matches; conflicting reuse fails. Corrupt records are reported rather than silently discarded.

The store protects journal integrity and crash-safe replacement on filesystems that provide the expected rename and synchronization semantics. It does not provide encryption, replication, backup, multi-host shared-filesystem guarantees, or a distributed transaction with resource providers. Hosts must protect the journal directory and apply their own retention and operational policies.

Verify with `cargo test -p filesystem-journal`.


Journal records include a monotonic revision. The store implements compare-and-swap replacement/removal while holding the same cross-process lock used for reads and writes. Stale revisions are rejected without changing the record; replacements must increment exactly once and preserve immutable move identity. New records are required to start at revision zero. Atomic replacement retains the temporary-file, fsync, rename, and directory-sync publication sequence.


## Schema compatibility and corruption policy

The current on-disk schema is version 1. Every record is decoded through an explicit schema gate before deserialization. Missing, malformed, or unsupported schema versions produce a typed `JournalRecordError` with the record path and classification (`MalformedJson`, `UnsupportedSchema`, `IdentityMismatch`, or `InvalidRecord`). The adapter does not rewrite, delete, or downgrade a record it cannot understand. This is intentional: an older binary must not destroy state written by a newer binary. A future schema upgrade must add an explicit, tested migration path and publish the migrated record atomically while preserving a recoverable original until publication is durable.


Publication crash testing exercises process termination after the temporary record is synchronized and after atomic rename but before directory synchronization. Restart checks establish the intended visibility boundary: an unpublished temporary record is ignored, while a renamed record is readable and enumerated. The crash injection is activated only by an explicit test-process environment variable and is not enabled in normal operation.


## Explicit schema migration

Schema migrations are registered as consecutive JSON-value transformations. The built-in migration upgrades legacy unversioned schema-zero records to schema one by adding the schema and revision fields. Migration is explicit through `FilesystemMoveJournalStore::migrate_pending`; normal reads never mutate records. Before publication, the adapter writes and synchronizes a versioned backup containing the exact original bytes, then publishes the migrated record using a same-directory temporary file, file synchronization, atomic rename, and directory synchronization. A failed migration leaves the original record unchanged. Future schema versions are never downgraded.

Migration crash tests terminate a child process after the original backup is synchronized and after the migrated record is renamed into place. On restart, both cases retain the exact schema-zero backup; the former leaves the original active record, while the latter exposes the schema-one record.


For store-wide upgrades, `migrate_all` scans record files and returns a batch report with migrated records, records already at the current schema, and per-record failures. A malformed or unsupported record does not prevent independent records from migrating. The scan is protected by the store lock; each migration then reacquires the lock and evaluates the latest record state.


## Journal maintenance operations

The adapter exposes non-mutating inspection through `inspect_all` and `verify_all`, plus `preview_migrations` for validating and reporting proposed schema transitions without creating backups or changing records. `list_backups` enumerates versioned migration backups with schema, size, and modification metadata.

`restore_backup` validates backup identity and schema, preserves the current active bytes in a separate pre-restore safety copy, and atomically restores the selected backup. A restored legacy record remains in its original schema until explicitly migrated.

`prune_backups` is deliberately conservative: it requires at least one retained backup per operation, applies a minimum-age grace period, and removes backups only when the active journal validates against the current schema. Backups for missing, corrupt, or unsupported active records are retained and reported as skipped. Successful deletion is followed by directory synchronization.


## Host-facing maintenance contract

`FilesystemMoveJournalStore` implements execution's optional `MoveJournalMaintenance` capability. Hosts should call it through `MoveJournalMaintenanceService` and consume execution-owned reports. Filesystem paths are exposed only as opaque adapter locators; host code must not parse or construct them. This keeps maintenance workflows replaceable when the host changes from local files to a database, object store, or remote journal service.


The filesystem adapter maps its explicit `migrate_pending` and `migrate_all` operations into the storage-neutral maintenance capability. Hosts can therefore preview first, then request one-record or batch migration through the same facade used for inspection, backup restore, and retention. Per-record failures remain isolated in batch results.


The filesystem adapter advertises all seven maintenance operations through the versioned capability declaration. `migrate(operation_id)` is idempotent for already-current records and returns an empty transition list without creating an unnecessary backup. A missing operation remains an explicit error. Hosts can discover support before dispatch instead of inferring it from attempted calls.


Host-facing backup restoration accepts the exact opaque backup identifier returned by inventory. The filesystem adapter resolves that identifier and publishes the selected snapshot while holding one store lock, preventing a concurrent retention/prune operation from changing the selected backup between lookup and restore. The lower-level schema-version helper remains available for adapter-local compatibility, but hosts should use the identity-based maintenance facade.
