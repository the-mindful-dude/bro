# xiron-executor

Optional host-embeddable adapter between Xiron Executor invocations and Bro's replaceable resource-operation engine. Xiron is under active development; this crate isolates its evolving request/context conventions behind a versioned integration boundary.

This crate depends on Bro's public ExecutionEngine and provider-neutral plan contracts. It does not depend on the CLI, filesystem provider, Xiron runtime internals, Go, gRPC, or any particular provider. A host injects an Arc<dyn ExecutionEngine>; it may use ProviderExecutionEngine, a remote engine, or a custom implementation.

## Responsibilities

- Validate a versioned Bro request nested under params.bro.
- Translate Xiron's stable logical_operation_id and optional resume delivery_id into deterministic provider idempotency keys for Create, Copy, Move, Delete, and Write steps.
- Keep attempt_id out of idempotency identity so retries of one delivery reuse the same provider key; use delivery_id to separate later resumed deliveries.
- Route preview, execute, and read-only operation-status reconciliation through the injected engine.
- Propagate Xiron timeout and optional cancellation into Bro's cooperative execution controls.
- Return Xiron's result/error response shape, with typed Bro failure metadata when available.

It deliberately does not persist workflow state, schedule retries, own worker leases, or recover executions. Xiron Engine owns those concerns.

## Transport requirement

Use an Xiron Executor transport/SDK that supplies the full execution context. Xiron's gRPC Executor request carries execution_id, correlation_id, attempt_id, logical_operation_id, timeout_ms, and optional ResumeInput (cause, signal_name, delivery_id). The one-shot JSON/stdio request carries only params and resume, so it cannot safely derive idempotency keys for durable mutations. Map the native ExecuteRequest fields through `XironExecutorRequestContext` and `TryFrom`: execution ID, correlation ID, attempt ID, logical operation ID, timeout, and optional resume cause/signal/delivery ID are preserved. Xiron's timeout value of zero maps to no deadline; negative values and malformed resume metadata are rejected. The adapter requires a non-empty logical operation ID for resource execution. Never substitute AttemptID for LogicalOperationID.

This crate is transport-neutral by design. A Go Executor built with Xiron's SDK, a Rust gRPC host, or another adapter can map its native request into this API without importing Xiron internals into Bro.

## Request envelope

Place this object at params.bro:

~~~json
{
  "schema_version": 1,
  "action": "execute",
  "plan": {
    "version": 1,
    "steps": [
      {
        "provider": "objects",
        "request": {
          "kind": "write",
          "inputs": [
            {
              "id": "reports/q4",
              "kind": "object",
              "provider": "objects",
              "location": "s3://reports/q4",
              "attributes": {}
            }
          ],
          "parameters": {},
          "payloads": [],
          "idempotency_key": null
        }
      }
    ]
  }
}
~~~

Actions: preview (no side effects), execute (full-plan preflight before side effects), and operation_status (read-only reconciliation; never replays the operation).

Mutating keys are derived by an injected `OperationIdentityStrategy`. The default `LogicalOperationIdentityV2` derives a versioned key from logical operation ID, optional resume delivery ID, zero-based step index, provider identity, and operation kind. It excludes attempt ID: retries of the same delivery reuse a key, while a later signal/timer delivery receives a distinct key even though Xiron preserves the logical operation ID. Hosts can replace this strategy without changing Bro's engine or provider contracts. The same strategy is used for execution and status reconciliation. A supplied key must exactly match the selected strategy.

## Embedding

A host creates `XironExecutorAdapter` with an `Arc<dyn ExecutionEngine>`, optionally injects an `Arc<dyn OperationIdentityStrategy>`, maps the Xiron SDK request into `XironExecutionContext`, and calls `execute` with the decoded params map. Xiron SDK field names and transport-specific conversion remain outside Bro's core crates. The response serializes to the Executor result/error/metadata envelope. Bro's typed execution failure is encoded under `metadata["bro.execution_failure.v1"]`, because Xiron's protocol metadata is a string map and does not define a top-level failure field. A host can supply CancellationToken when its transport exposes cancellation. `XironExecutorResponse::suspended` also validates and serializes the protocol's additive suspend outcome (`signal` or `timer`) for hosts that deliberately expose Xiron wait semantics; Bro does not schedule or persist those waits.

## Verification

Run cargo test -p xiron-executor.

Xiron is actively developed and its public and internal contracts may change. Treat the `dev` links below as implementation references, not immutable dependencies; update only this integration crate when adapting to protocol changes. Bro core contracts must remain independent.

Reference: [Xiron repository](https://github.com/xiron-runtime/xiron), [Xiron dev branch](https://github.com/xiron-runtime/xiron/tree/dev), [Executor protocol on dev](https://github.com/xiron-runtime/xiron/blob/dev/shared/protocol/executor/v1/executor.proto), [Go Executor SDK on dev](https://github.com/xiron-runtime/xiron/tree/dev/packages/executor-sdks/golang), [durable execution architecture on dev](https://github.com/xiron-runtime/xiron/blob/dev/docs/ARCHITECTURE.md).


## Protocol negotiation and feature contract

The native gRPC host must call the adapter's initialize method during Xiron's Initialize handshake before serving Execute requests. The adapter accepts only the native xiron/executor-v1 protocol; it deliberately rejects xiron/executor-v1-json because the one-shot transport does not carry the logical-operation and resume-delivery identities required for safe mutation idempotency.

The response advertises cancellation and suspend. Cancellation is exposed through execute_with_cancellation; the host must bridge its request-scoped transport cancellation context into a Bro CancellationToken. The adapter does not create a polling thread or own transport cancellation. Suspend is a validated response projection only: Xiron Engine remains responsible for wait registration, delivery, and resumption. The handshake preserves host metadata and adds the adapter schema version, selected engine ID, and identity-strategy ID.

Resume validation also enforces Xiron protocol constraints: delivery identity must match the preserved resume record, and timer/deadline resumes must not carry signal payloads. These checks occur before an engine call.


Prefer execute_request at the transport edge. It converts XironExecutorRequestContext through the validated native mapping and dispatches with an optional cancellation token in one call. Invalid native context is returned as a controlled Xiron error response and never reaches the engine.


## Host capability and process lifecycle

The adapter does not assume that every embedding host implements transport cancellation or suspend delivery. Configure `XironHostCapabilities` explicitly before constructing a session. The default advertises neither feature. Set `cancellation` only when the host maps its request-scoped cancellation signal to a Bro `CancellationToken`; set `suspend` only when the host maps the adapter's suspend response to Xiron's negotiated `ExecuteResponse.suspend`. The optional concurrency limit is enforced before dispatch (zero means unlimited).

Use `XironExecutorSession` as the process-lifetime boundary in a native host:

- `initialize` performs protocol negotiation and permits only an identical repeated handshake.
- `execute_request` rejects requests before initialization, during shutdown, over the configured concurrency limit, or when cancellation is supplied without negotiated cancellation support.
- `health` reports readiness and active/max execution counts.
- `shutdown` stops admission without interrupting accepted operations; `wait_for_drain` lets the host honor its own shutdown deadline.
- `suspended` refuses suspend responses unless the host negotiated that feature.

The Go SDK's `Handler.ExecuteWithRequest` receives the complete execution context and a request-scoped `context.Context`; its host adapter should map these into `XironExecutorRequestContext` and the optional cancellation token. The SDK remains responsible for gRPC serving, socket readiness, and process lifecycle. The Go SDK currently has an unpublished local replacement for its shared Xiron contracts module, so this repository deliberately does not add an unbuildable direct Go SDK dependency.


## Native Go host transport

The optional Go SDK host module is in ../xiron-go-host. Its SocketBridge is paired with this crate's Unix-only ipc::XironIpcServer. The transport uses a versioned JSON-lines envelope over Unix domain sockets; it does not change the execution engine or provider contracts. The server validates protocol/request identities, routes initialize/execute/health/shutdown, enforces session admission, and accepts a matching cancel frame on an active execute connection. The Go client sends the request-scoped cancellation signal and waits for the execution response, with a bounded cancellation grace period.

Start XironIpcServer with the same socket path configured in the Go host's SocketBridge. Enable cancellation on both the Rust XironHostCapabilities and Go SocketBridge/Handler only when cancellation should be negotiated. The Go SDK still owns its own gRPC listener and lifecycle; this Unix socket is the local bridge between the Go SDK callback and the Rust Bro session.


## Production bootstrap

For a native host, construct the Rust `XironHostRuntime` with the host-selected `Arc<dyn ExecutionEngine>`, explicit `XironHostCapabilities`, socket path, and startup timeout. It composes the adapter, session, IPC server, and serving thread, waits for the Unix socket to become connectable, and provides bounded graceful shutdown. A custom `OperationIdentityStrategy` can be injected through `start_with_identity`.

On the Go side, `NewUnixHandler(socketPath, Capabilities)` constructs the SDK callback handler and its SocketBridge together. The cancellation capability configures both the handler and the transport; the same flag must be set on the Rust runtime. The host still chooses and constructs the execution engine/provider registry. No filesystem provider or CLI dependency is introduced by this bootstrap.


The Unix host runtime refuses to replace an active socket and only removes stale socket nodes; regular files, symlinks, and live listener paths are preserved. IPC frames are bounded to 8 MiB before parsing on both sides. Context cancellation closes a non-cancellable request connection promptly; when cancellation is negotiated, the bridge sends a correlated cancel frame and allows a bounded grace period for the engine to stop.


## Production host composition

Unix hosts can use `host::XironHostBuilder`. Register one or more `Arc<dyn ResourceProvider>` values to compose Bro's provider-backed `ProviderExecutionEngine`, or inject a host-owned `Arc<dyn ExecutionEngine>` when using a custom/remote execution implementation. The two modes are mutually exclusive. Missing execution configuration and duplicate provider identities fail before the socket is started. No filesystem provider or persistence backend is installed implicitly.

```rust
use std::{sync::Arc, time::Duration};
use xiron_executor::{host::XironHostBuilder, XironHostCapabilities};

let runtime = XironHostBuilder::new("/run/bro/xiron.sock")
    .with_provider(Arc::new(my_provider))
    .with_capabilities(XironHostCapabilities {
        cancellation: true,
        suspend: true,
        max_concurrent_executions: 32,
    })
    .with_startup_timeout(Duration::from_secs(10))
    .start()?;
runtime.wait()?;
```

The cross-language CI fixture now uses this builder with a real MemoryProvider. It creates a resource through the Go SDK -> Unix IPC -> Rust adapter -> ProviderExecutionEngine path, then queries provider operation status with the same logical operation identity and verifies the committed idempotency record. MemoryProvider is process-local and test-only; production storage and durability remain provider/host decisions.
