# Xiron Go host bridge

This is a separate Go module implementing the native Xiron Go SDK executor.Handler boundary for Bro. It adds no Go dependency to Bro core or the Rust workspace.

## Boundary

Handler.SDKHandler returns native SDK callbacks. The Xiron SDK owns gRPC serving, Unix socket setup, readiness signaling, and process lifecycle. The handler maps the full ExecutionRequest into a transport-neutral Bro request, preserving execution, correlation, attempt, and logical-operation IDs, timeout, resume delivery ID, signal name, and payload.

Bridge is the replaceable connection to Bro's Rust adapter. A production implementation can use cgo, local IPC, or another host transport. It receives the original request-scoped Go context, so cancellation is forwarded without polling or detached goroutines. The implementation must honor that context when cancellation is negotiated.

## Capabilities and lifecycle

Cancellation and suspend are advertised only when both the Bro bridge reports support and the host enables the corresponding capability. Suspend responses are validated and converted to the SDK ExecutionResult.Suspend shape. Resume payloads are copied before crossing the bridge boundary.

Initialize is required before Execute; concurrent initialization calls share one negotiation. Health checks readiness and delegates to the bridge. Shutdown stops admission, waits for initialization and in-flight calls using the SDK-provided shutdown context, and closes the bridge once. A timed-out drain can be retried safely. `NewWithOptions` optionally bounds active executions and rejects excess requests before bridge dispatch; zero preserves unbounded admission.

## Dependency pin

Both Xiron Go submodules are pinned to the same immutable upstream commit. The shared module requirement in this main module supersedes the SDK's placeholder shared version through normal Go module version selection; no unpublished local replace path is relied upon.

## Test

    go mod tidy
    go test -race ./...
    go vet ./...


The bridge clones nested map/slice request values before dispatch so a backend cannot mutate SDK-owned request maps through shared references. Repeated identical initialization returns the original negotiated features and metadata.


## Concrete Rust transport

SocketBridge is the concrete Unix-domain-socket implementation of Bridge. Configure it with the socket path exported by XironIpcServer. Enable cancellation on the SocketBridge only when the Rust session was configured to advertise cancellation, and set the matching Handler capability. The transport uses one connection per request and a matching cancel control frame on active execute connections.


## Cross-language process verification

CI builds the Rust `xiron-ipc-test-host` example and starts it as a separate process from the Go test suite. The Go integration test uses `NewUnixHandler` against its real Unix socket, negotiates both features, checks health, submits a mutating Bro plan, verifies the Rust result and delivery-aware idempotency key, then exercises the SDK shutdown callback and waits for the Rust process to exit. The example engine is test-only; production hosts inject their own engine/provider registry. CI also starts the built production worker executable and drives Initialize, Execute, Health, operation-status reconciliation, and Shutdown over the actual Xiron protobuf gRPC service; the test verifies the supervised Rust child exits with the worker.


## Admission and lifecycle controls

Use `NewWithOptions(bridge, capabilities, Options{MaxConcurrentExecutions: n})` to apply a host-local concurrency ceiling. The limit is enforced before a request enters the bridge, so rejected work has no provider side effects. The default `New` constructor preserves the previous unbounded behavior. Initialization and shutdown are single-flight operations: concurrent callers share the in-progress lifecycle transition, and successful bridge shutdown is not repeated.


## Supervised production process composition

Use `NewSupervisedUnixHandler` when the Go SDK worker must own the lifetime
of a separately configured Rust Bro host process. Supply an `exec.Cmd`
whose arguments/environment configure the Rust host's engine and providers,
the IPC socket path, startup timeout, host capabilities, and optional Go
admission limit. The constructor starts the Rust process and waits for the
Unix socket to accept connections before returning the SDK handler.

The handler's Shutdown callback drains active Go executions, sends the IPC
shutdown request, and waits for the Rust child to exit. The returned
`ProcessSupervisor` remains available to the embedding application's
top-level lifecycle code. If `executor.Serve` exits abnormally without
invoking Shutdown, call `Terminate` to avoid leaving an orphan process.
Startup failure, early child exit, and startup cancellation are surfaced
rather than treated as readiness. Provider configuration and the Rust
engine remain external host policy; Bro does not silently select a provider.


## Runnable supervised worker

The module includes `cmd/bro-xiron-host`, a deployable process entry point
that runs the official Xiron Go SDK server and supervises a separately
configured Rust Bro host. Build it with:

```sh
cd integrations/xiron-go-host
go build -o bro-xiron-host ./cmd/bro-xiron-host
```

Required environment:
- `XIRON_EXECUTOR_SOCKET`: Xiron SDK gRPC worker socket (required; prevents accidental fallback to one-shot stdio mode).
- `BRO_XIRON_RUST_HOST`: Rust IPC host executable.
- `BRO_XIRON_IPC_SOCKET`: Unix socket served by that Rust host.

Optional environment:
- `BRO_XIRON_RUST_ARGS`: JSON array of Rust host arguments.
- `BRO_XIRON_STARTUP_TIMEOUT`: positive Go duration; defaults to `15s`.
- `BRO_XIRON_SHUTDOWN_TIMEOUT`: positive Go duration for signal-driven graceful shutdown; defaults to `20s`.
- `BRO_XIRON_MAX_CONCURRENT`: non-negative execution admission limit; `0` means unbounded.
- `BRO_XIRON_CANCELLATION` and `BRO_XIRON_SUSPEND`: capability booleans, both default false.

The Xiron SDK selects its external gRPC worker socket and readiness file using
its own `XIRON_EXECUTOR_SOCKET` and `XIRON_EXECUTOR_READY` environment
variables. The worker removes a stale readiness marker before starting and
removes the current marker on exit, preventing a prior process generation from
being mistaken for a ready worker. These are distinct from `BRO_XIRON_IPC_SOCKET`, which connects
the Go worker to the Rust host. The Rust executable receives provider and
engine configuration through its own arguments/environment; this entry point
does not silently install a provider.

The process starts Rust and verifies IPC readiness before calling
`executor.Serve`. On normal SDK shutdown, the handler drains executions,
shuts down the Rust IPC session, and waits for the Rust process. If SDK serving
fails, the entry point terminates and reaps the Rust child before exiting.


## Operational observability

Hosts can provide an optional `EventSink` through `NewWithOptions`. It receives lifecycle events for initialization, executions, health checks, and shutdown, including duration and Xiron execution/correlation/logical-operation/attempt identifiers. Request payloads and parameter values are excluded. Observer callbacks run on a bounded asynchronous queue (default capacity 256); slow sinks cannot block execution, and overflow is counted in the snapshot. Shutdown drains the queue within its supplied context deadline. Observer panics are isolated from worker execution. The handler also exposes `Snapshot()`, a lock-consistent view of readiness, draining/stopped state, active and configured concurrency, accepted/completed/failed/rejected counts, startup time, last event time, the most recent error, and dropped telemetry event count. Configure `EventBuffer` in `NewWithOptions` to tune bounded buffering. Snapshot is local process state; bridge health remains the dependency check.

The runnable worker installs a JSON-lines event sink on stderr. Set `BRO_XIRON_EVENT_BUFFER` to tune its bounded event queue (non-negative integer; default capacity is 256). Events use snake_case fields and include durations and correlation identities, never execution parameters or resource payloads. Embedders can supply any `EventSink` implementation instead.


## Execution diagnostics

The host decodes Bro's versioned `bro.execution_failure.v1` metadata into a typed `ExecutionFailure` (failure kind, retry disposition, step/provider, completed steps, message, and cause). Unknown enum values or malformed metadata are rejected rather than silently downgraded. Configure `Options.EventHistory` to retain a bounded in-memory event history (zero disables retention). `RecentEvents(limit)` returns a defensive copy, and `InspectExecution(executionID)` filters retained events for one Xiron execution. This history is process-local diagnostic data, not a durable journal; durable recovery remains the responsibility of the configured execution/provider stores and Xiron workflow runtime.

The host library also exposes `Handler.InspectOperation(ctx, request, operation, stepIndex)`. It routes a read-only `operation_status` action through the same configured engine and derives the provider idempotency identity from the supplied Xiron logical operation/resume delivery context. It returns `unsupported`, `unknown`, `in_progress`, `committed`, or `failed` without replaying the mutation. `unknown` is not treated as proof of non-commit. This API is an explicit reconciliation query, not a durable execution-history store.
