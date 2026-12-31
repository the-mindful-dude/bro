# SQLite provider

The `sqlite-provider` crate supplies a persistent implementation of Bro's provider contract. It is an optional backend; the provider-neutral core does not depend on SQLite.

## Guarantees

`SqliteProvider::open(path)` opens or creates a SQLite database. The provider enables WAL mode, full synchronous commits, foreign-key enforcement, and a bounded busy timeout.

Resource descriptors, opaque payload bytes, idempotency outcomes, and fencing generations are stored in the same database. Each mutating request uses an IMMEDIATE transaction. The mutation and its idempotency output are committed together; fencing generation advancement is in that same transaction. If a fenced mutation fails, its resource changes are rolled back while the accepted fencing generation is retained, preventing an older worker from acting after the failed newer attempt.

SQLite serializes writers across independently opened provider instances and processes. A duplicate idempotency key with the same logical request returns the original output. Reusing a key for a different request is rejected. Operation status is read-only and returns the original committed output.

The provider explicitly advertises restart-safe idempotency and fencing for Create, Copy, Move, Delete, and Write. These declarations are backed by SQLite transaction semantics rather than process-local caches.

## Supported operations

- Discover and Read resource descriptors.
- Create one or many opaque resource locators using the provider-neutral `targets` contract, or create a prebuilt descriptor for host integrations.
- Copy and Move to a new opaque destination locator, accepting both the generic CLI `destination` parameter and the direct-provider `new_id` parameter.
- Write UTF-8 CLI content or opaque payload bytes to existing resources.
- Delete resources permanently. The CLI host requires explicit `--permanent` because recoverable deletion is not yet configured for this backend.
- Store and retrieve opaque content payloads through Write and Read.
- Atomic batch Write and Delete validation within a transaction.
- Provider operation status reconciliation.

Search is not implemented and is not advertised.

## Use

```rust
use provider::{OperationKind, OperationRequest, PlannedOperation, ResourceProvider};
use sqlite_provider::SqliteProvider;

let provider = SqliteProvider::open("./state/resources.sqlite")?;
let operation = PlannedOperation {
    provider: "sqlite".to_owned(),
    request: OperationRequest::new(OperationKind::Discover),
};
let resources = provider.execute(&operation)?;
# Ok::<(), anyhow::Error>(())
```

For a ready-to-inject engine, use `SqliteProvider::open_engine`:

```rust
use execution::ExecutionEngine;
use provider::{ExecutionPlan, OperationKind, OperationRequest, PlannedOperation};
use sqlite_provider::SqliteProvider;

let engine = SqliteProvider::open_engine("./state/resources.sqlite")?;
let mut plan = ExecutionPlan::new();
plan.push(PlannedOperation {
    provider: "sqlite".to_owned(),
    request: OperationRequest::new(OperationKind::Discover),
});
let resources = engine.execute(&plan)?;
# Ok::<(), anyhow::Error>(())
```

A host can inject this engine into Bro's application or an Xiron executor host. It can also construct the provider directly and register it alongside other providers. The CLI's default provider remains the filesystem adapter; selecting SQLite from the CLI is a separate host-configuration feature, not an implicit behavior.

Callers remain free to select a different backend without changing language or execution contracts.

## Validation

The crate tests cover restart-boundary conformance using the shared provider harness, independent-connection concurrency, durable operation-status reconciliation, stale fencing rejection after a failed mutation, payload persistence, and transactional resource lifecycle behavior. A subprocess crash test aborts immediately before and after the SQLite commit boundary: pre-commit changes must be absent after reopening, while post-commit mutation and idempotency outcome must both be visible. The restart conformance harness mutates its database and must only be run against a disposable test database.
