# execution

Owns the host replaceable `ExecutionEngine` contract for serializable resource operation plans and its optional provider registry backed implementation.

Does not own language semantics, parsing, common IR, compiler backends, compilation artifacts, general program interpretation, artifact execution, scheduling, retries, durability, deployment, process supervision, or worker lifecycle. It does not implement a generic durable execution journal or workflow recovery runtime; when hosted by Xiron, those lifecycle responsibilities belong to Xiron Engine.

The move journal described below is domain-specific saga state, not a generic execution-attempt journal. It records the resource move's irreversible boundary so a host can safely finish source deletion after destination commit. For Xiron-hosted work, Xiron persists and recovers the workflow; Bro supplies the resource operation semantics and provider reconciliation.

The execution crate also provides `move_resource_content` and `resume_resource_move` for cross-provider content moves. The move is an explicit saga: it preflights source Read, destination payload Write, and source Delete; it derives stable idempotency keys from the move operation ID for destination Write and source Delete, so both providers must explicitly advertise idempotency for those mutations; writes and reads back the destination; and only then deletes the source. If source deletion fails, the API returns `SourceRetained` with a serializable `ResourceMoveJournal` that the host can persist and resume. This is not a distributed transaction, and hosts own journal durability and operational recovery.

An engine previews and executes an operation plan defined by `provider`. Hosts may supply another engine without implementing `ResourceProvider`. This is not a general compiled program runtime. A future program engine must be a separate contract.

Dependencies are limited to the public plan and result APIs from `provider` and `resource`.

Verify with `cargo test -p execution`.


## Managed recovery journals

`MoveJournalStore` is the host-owned persistence boundary for incomplete cross-provider moves. Bro supplies `InMemoryMoveJournalStore` for tests and ephemeral hosts; production hosts must provide durable storage. `move_resource_content_managed` persists a journal whenever destination content is committed but source deletion remains pending. Persistence failure is returned as `PendingUnpersisted` with the full journal still available to the caller, rather than hiding a partially completed move behind an ordinary error. `inspect_pending_moves` and `inspect_resource_move_recovery` provide read-only recovery assessment. They validate the journal and provider ownership, preflight the destination read and idempotent source delete, verify destination bytes, and query the exact source-delete idempotency key through `ExecutionEngine::operation_status`. The result distinguishes safe-to-resume, provider-confirmed committed deletion, in-progress work, destination mismatch, blocked failures, and invalid journals. Inspection never replays a mutation. `recover_pending_moves` now uses that assessment: it does not replay in-progress or blocked work, removes a journal without another delete when the provider confirms deletion committed, and retries only when destination verification succeeds and the original idempotency contract passes preflight. Unknown or unsupported status is only eligible for replay under the same retained idempotency key and provider guarantee. Hosts remain responsible for durable storage, access control, retention, scheduling, and operator alerting.


Idempotency keys are only safe across restart boundaries when the selected provider advertises a guarantee backed by durable, atomic mutation/result storage. A process-local implementation such as the reference memory provider is suitable for tests and ephemeral work, not durable cross-provider recovery.


The optional `filesystem-journal` integration crate implements `MoveJournalStore` using versioned JSON records, atomic publication, synchronization, and cross-process locking. It is not a dependency of this crate; hosts select it explicitly when local filesystem persistence is appropriate.


## Per-attempt execution control

`ExecutionControl` supplies a cloneable cooperative `CancellationToken`, an optional monotonic deadline, and an optional `ExecutionEventSink`. Hosts can share the token with UI, shutdown, or orchestration code and observe typed plan/step lifecycle events with elapsed durations and provider identity. The built-in provider engine performs complete-plan preflight before side effects, then checks cancellation/deadlines between provider steps and emits start/completion/failure/stop events. A provider call already in progress cannot be forcibly interrupted: providers must implement their own cooperative cancellation or bounded I/O to stop internally. Existing custom engines remain source-compatible through the trait's default controlled-execution method, which checks before and after the engine call; engines needing between-step control should override it. These controls are per-attempt host state and are not serialized into the durable plan.


The execution engine passes its per-attempt controls into each provider operation through the provider-owned ProviderOperationControl contract. This keeps provider cancellation independent of the engine crate. Long-running providers must override ResourceProvider::execute_with_control and poll the control during their operation; legacy providers remain compatible but cannot be interrupted once entered. The built-in engine records a provider-observed cancellation as a failed step and an execution-stopped event.


## Typed failures and retry guidance

The built-in provider execution engine wraps failures in the public, serializable ExecutionFailure type while preserving anyhow compatibility for existing callers. Failure categories distinguish cancellation, deadline expiration, plan preflight rejection, provider execution failure, and reserved output/engine failure categories. Each failure carries the failed step and provider when known, the number of completed steps, the original cause, and a RetryDisposition. Provider execution failures default to ReconcileBeforeRetry because a remote mutation may have committed even when its response was lost. Cancellation, deadline, and preflight rejection are marked Never; hosts should start a new attempt or correct the plan rather than blindly replaying the same attempt. Callers can downcast anyhow errors to ExecutionFailure or serialize the value for workflow recovery.


## Operation reconciliation

ExecutionEngine::operation_status exposes provider-owned operation status lookup to hosts without replaying the operation. ProviderExecutionEngine delegates to ProviderRegistry, which requires an idempotency key, verifies provider registration and advertised idempotency, and calls the provider's read-only status method. Unsupported means the selected engine/provider cannot reconcile; Unknown means it can query but has no record. Neither result authorizes a blind retry. A Committed result includes the provider's original output so hosts can finish local orchestration from the actual committed result.


## Optional Xiron adapter

The separate integrations/xiron-executor crate bridges Xiron's stable logical operation identity to Bro provider idempotency and status reconciliation. It is not a dependency of this crate. The adapter accepts an injected ExecutionEngine, so Xiron integration does not lock a host to the built-in provider engine or filesystem provider. See [the Xiron integration boundary](../../docs/architecture/xiron-integration.md) and [Xiron](https://github.com/xiron-runtime/xiron).


Recovery inspection is deliberately conservative. A provider's `Unknown` status is not evidence that a mutation did not commit; retry is permitted only after the same idempotency key passes provider preflight. `InProgress`, non-retryable failures, invalid ownership, and destination content mismatches remain pending for later inspection or operator action. A provider-confirmed committed delete is reconciled by verifying the destination and removing the journal, without issuing another delete.


## Host-facing recovery service

`MoveRecoveryService` is the host-facing orchestration facade over an injected `ExecutionEngine` and `MoveJournalStore`. `inspect(operation_id)` and `inspect_all()` are read-only and do not replay mutations. `recover(operation_id)` targets exactly one journal, so an operator action cannot unintentionally recover unrelated moves. `recover_all()` returns `MoveRecoveryReport` with inspected, completed, still-pending, and journal-removal-failed counts alongside per-operation outcomes. The legacy `recover_pending_moves` function remains as a compatibility wrapper. The service does not own storage, scheduling, locking, or provider implementations; hosts choose those independently.


## Revision-aware journal updates

`ResourceMoveJournal` carries a monotonically increasing `revision` (legacy records deserialize with revision zero). `MoveJournalStore::compare_and_swap_pending` provides an atomic conditional replace/remove contract: callers must supply the revision they inspected; replacement records must increment it exactly once and preserve immutable move identity. Recovery now removes a journal only if the inspected revision is still current. A stale inspection therefore cannot delete a newer journal. Provider mutation retries continue to use the same durable idempotency key, while the journal CAS protects local recovery bookkeeping. Stores must implement this operation atomically across their advertised concurrency domain. The trait provides a fail-closed default so existing custom stores remain source-compatible, but recovery cleanup returns an explicit error until the host store implements atomic CAS; it never falls back to a racy read-then-write sequence. New records start at revision zero.


Concurrent recovery uses optimistic journal revisions for local bookkeeping. Multiple hosts may observe the same provider operation, but every retry retains the same provider idempotency key and cleanup is conditional on the exact revision inspected. If another writer updates or removes the record, a stale recovery attempt leaves the newer state intact and returns a pending outcome for fresh inspection. This is not a distributed lock or lease: provider-side idempotency remains mandatory for safe duplicate mutation delivery, and workflow scheduling/leases remain the orchestration engine's responsibility.


## Journal-store conformance

The public execution::testing::run_move_journal_store_conformance harness verifies the host-owned MoveJournalStore contract against an injected implementation. It checks revision-zero creation, read/list consistency, idempotent saves, operation-ID collision rejection, stale-revision rejection, immutable identity enforcement, revision advancement, and conditional removal. Supply a unique namespace for each run; the harness checks that its test identities are unused and removes successful fixtures. Adapter authors can run the same suite against database, object-store, or custom journal implementations without depending on Bro's filesystem adapter.


## Storage-neutral journal maintenance

The optional `MoveJournalMaintenance` capability extends the host-owned `MoveJournalStore` contract without prescribing a persistence format. It exposes record inspection, migration previews, backup inventory, backup restoration, and retention through execution-owned data types. Record and backup locators are opaque strings; hosts must not parse them or assume filesystem paths.

`MoveJournalMaintenanceService` is the host-facing facade. It accepts an injected maintenance-capable store and exposes inspect/verify, preview, list, restore, and prune operations. Existing stores remain source-compatible: maintenance methods have fail-closed defaults, so a store that only implements persistence does not accidentally advertise unsupported maintenance behavior. Filesystem, database, object-store, and remote adapters can implement the same contract independently.


The maintenance facade also exposes explicit single-record and batch schema migration. `migrate(operation_id)` targets one operation; `migrate_all()` returns migrated, already-current, and failed records independently. Migration remains an explicit operator action, while preview remains read-only. Stores without migration support fail closed through the optional capability defaults.


Maintenance capability discovery is explicit and versioned. `MoveJournalMaintenance::capabilities()` returns a contract version and the supported operations; unsupported stores return an empty capability set. Hosts should check this declaration before presenting or dispatching optional maintenance actions. Single-record migration is idempotent: an existing current-schema record returns a no-op result, while a missing or invalid record remains an error.


For operational tooling, the service also provides operation-scoped `inspect_operation`, `verify_operation`, and `preview_migration` methods. These return a single operation's state, reject verification unless the record is current and valid, and avoid requiring hosts to filter store-wide reports. Missing records are distinguishable from unsupported maintenance capabilities.


## Maintenance audit events

Hosts may attach a JournalMaintenanceEventSink to MoveJournalMaintenanceService with with_event_sink. The observer receives storage-neutral events for inspections, verification, previews, migrations, backup inventory, restore, and pruning. Events carry an explicit event contract version, identify the action and optional operation, classify success, partial completion, or failure, include elapsed time and error detail, and include aggregate counters for batch migration and backup pruning. The service isolates observer panics so telemetry cannot change the result of a maintenance operation. The sink is host-owned; the execution crate does not select a logging, telemetry, or persistence backend.


## Maintenance audit history and recovery integration

MoveJournalMaintenanceService can retain a bounded, process-local audit history with with_audit_history(capacity). audit_events(operation_id, limit) returns the newest matching events in chronological order, including events when no external sink is configured. This history is diagnostic and intentionally not durable; hosts that require restart-safe audit retention should persist events through their injected JournalMaintenanceEventSink.

The same facade can expose the existing move saga recovery service when supplied an ExecutionEngine through with_recovery_engine. inspect_recovery and inspect_all_recoveries are read-only assessments; recover_operation targets one operation; recover_all returns the existing aggregate MoveRecoveryReport. These operations reuse provider status reconciliation, destination verification, idempotency checks, and journal cleanup rules rather than introducing a second recovery implementation. Recovery is unavailable unless an engine is explicitly injected.


Backup restoration is addressed by the opaque `backup_id` returned from inventory, together with the operation ID. Hosts must not reconstruct adapter-specific backup paths or select snapshots by schema version; this keeps the maintenance contract unambiguous when multiple snapshots share a schema version.


## Recovery lease coordination

MoveRecoveryLeaseStore is an optional host-owned coordination contract for competing recovery workers. Claims are scoped to one operation, have an explicit expiry, and carry monotonically increasing fencing tokens. The in-memory implementation is process-local; FilesystemMoveJournalStore provides a cross-process durable implementation using the same advisory store lock and atomic, synchronized lease-record publication as journal writes. Lease release preserves the fencing counter, so tokens are never reused after normal release or expiry.

MoveRecoveryService::recover_claimed acquires a lease before inspection/recovery, reports Missing, Busy, or Recovered, and releases the claim after the attempt. The returned lease includes the fencing token for audit correlation and downstream enforcement. Hosts must use a consistent clock across their coordination domain and choose a TTL longer than the expected recovery attempt. For operations that can outlive a lease, hosts must renew before expiry; a stale worker must not be allowed to commit provider mutations after a newer fencing token has been issued. The lease contract alone does not magically fence arbitrary external providers: a provider or execution host that needs protection from paused/stale workers must validate the fencing token at its mutation boundary. This remains an explicit integration responsibility rather than an exactly-once claim by Bro.


## Multi-host recovery fencing

`MoveRecoveryLeaseStore` coordinates one active recovery owner per operation and issues a monotonically increasing fencing token. `MoveRecoveryService::recover_claimed` now propagates that token, scoped to the move operation ID, into the source Delete request. The provider registry fails closed unless the source provider advertises fencing for Delete; providers must atomically enforce the token at the mutation boundary. This prevents a delayed worker from mutating after a newer lease generation has been accepted by a fencing-capable provider. Lease coordination alone is not sufficient, and non-fencing providers cannot be made safe by the host. The filesystem lease store persists token generations; the MemoryProvider implementation is process-local and intended for conformance/testing, not cross-restart protection.
