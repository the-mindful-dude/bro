# Xiron Assembly Integration Boundary

Xiron is an important integration target for Bro, but neither project should depend on the other's internal implementation.

Xiron repository: https://github.com/xiron-runtime/xiron

Xiron accepts multiple authoring frontends. Its YAML and TypeScript builders produce a canonical Assembly manifest. Xiron then applies common identity and canonicalization rules, compiles the manifest into its runtime Assembly model, resolves executors, builds the execution plan, and runs it through Xiron Engine.

Bro should add an independently maintained Assembly frontend to that authoring boundary.

## Ownership

Bro owns the language package, grammar, AST, diagnostics, semantic validation, and lowering code needed to emit a supported Xiron Assembly definition.

Xiron owns the canonical manifest contract, manifest validation and canonicalization, runtime Assembly types, executor resolution, planner, engine, providers, and runtime lifecycle.

The adapter owns translation between the Assembly language representation and the versioned Xiron manifest. It must not make Bro core import Xiron types or make Xiron runtime import Bro internals.

## Integration path

The preferred initial connection is a versioned JSON artifact:

~~~text
Assembly source
    |
    v
Assembly frontend
    |
    v
Bro owned Assembly AST and validation
    |
    v
Versioned Xiron manifest artifact
    |
    v
Xiron builder or adapter
    |
    v
Existing Xiron manifest and compiler pipeline
    |
    v
Existing Xiron Engine
~~~

An external compiler executable invoked by an Xiron Builder is a practical first adapter. It avoids introducing Rust and Go FFI without a demonstrated need. The adapter should pin the compiler version and validate the emitted manifest using Xiron's existing code.

## Semantic preservation

The frontend must preserve all declarations with execution meaning: assembly identity ownership, parameters, results, required and nullable port states, typed capability ports, structured value references, bindings, executor identity, runtime configuration, and supported validation rules.

A declaration that cannot be represented by the targeted Xiron manifest version must fail with a source aware diagnostic. It must never be silently omitted.

## Xiron changes that may be needed

Xiron's Builder registry is a useful extension point, but its current language resolver recognizes a fixed YAML and TypeScript set and hard codes entry conventions. A complete integration will need an injectable or open language registry and an adapter registration path.

These changes belong in Xiron. Bro should not duplicate its manifest compiler, runtime planner, executor registry, or runtime semantics.

## Independence test

A valid integration demonstrates that Bro can build the Assembly manifest without linking to Xiron runtime internals; Xiron can validate and compile the artifact without importing Bro implementation packages; the same Assembly authored in Bro and an existing Xiron frontend has equivalent declared contracts and observable runtime behavior; and Bro remains useful when Xiron is not installed.


## Durable execution ownership

Xiron Engine owns durable workflow orchestration. Its durable mode persists execution state and dispatch intents, uses owner leases and fencing, reconciles undispatched work, and manages retries, deadlines, timers, waits, and restart recovery. Xiron documents this delivery model as at-least-once; it does not make arbitrary external side effects exactly-once.

Bro must not implement a competing generic execution-attempt journal, workflow scheduler, retry coordinator, worker lease system, or startup recovery loop for Xiron-hosted work. Those responsibilities belong to Xiron.

Bro retains the resource-domain guarantees that Xiron cannot infer: provider capability validation, resource ownership, operation idempotency, read-only operation-status reconciliation, and cross-provider transfer/move semantics. In particular, Bro's `ResourceMoveJournal` records a domain-specific saga boundary (destination committed and verified; source deletion pending). It is not a second workflow execution history.

The optional integration adapter should:

1. Expose selected Bro resource operations through a versioned Xiron Executor contract without importing Xiron internals into Bro core.
2. Derive stable Bro operation identities and provider idempotency keys from Xiron's logical operation identity, optional resume delivery ID, and deterministic operation-step suffix. Retry attempts of one delivery reuse keys; separate resumed deliveries receive distinct keys.
3. Preserve Bro's preflight and provider ownership checks inside the Executor.
4. Use provider operation-status lookup when an outcome is uncertain; never interpret an absent/unknown status as proof that a mutation did not commit.
5. Return typed outcomes to Xiron and let Xiron own durable retries, scheduling, dispatch, and restart recovery.

Bro's resource-plan `ExecutionEngine` remains independently host-replaceable for standalone use. Xiron integration is optional; Bro must remain useful without Xiron installed.


## Optional Xiron resource Executor adapter

Bro provides an optional integrations/xiron-executor crate. It accepts a host-injected Arc<dyn ExecutionEngine>, validates a versioned request under params.bro, and exposes preview, execution, and read-only provider operation-status reconciliation. The crate does not select a provider, own a transport, or depend on the CLI. Hosts can replace the execution engine, transport, and OperationIdentityStrategy independently. Xiron is under active development; its evolving SDK/request conventions are confined to this integration crate, and the links to its dev branch are reference points rather than stable API promises.

The adapter delegates provider idempotency-key derivation to an injected OperationIdentityStrategy. Its default LogicalOperationIdentityV2 derives keys from Xiron's LogicalOperationID, optional Resume.DeliveryID, plan step index, provider identity, and operation kind. It excludes AttemptID, which changes on retries. Xiron keeps LogicalOperationID stable across suspend/resume but gives each resume delivery its own DeliveryID; including that delivery identity prevents an operation performed after a resume from colliding with an earlier operation at the same plan step. The same strategy is used for execution and status reconciliation. The same strategy is used for execution and status reconciliation. A host can replace the strategy when Xiron changes identity conventions without changing Bro's engine or provider contracts. Mutating operations are rejected if a supplied key conflicts with the selected strategy. Xiron timeout and cancellation can be forwarded as Bro's per-attempt cooperative controls. Xiron retains durable retries, workflow state, dispatch, and recovery.

**Transport constraint:** Xiron's gRPC Executor request carries both logical and attempt identities; its one-shot JSON/stdio envelope does not. Durable mutations must use a transport/SDK that supplies the full execution context. The adapter requires the logical identity and never falls back to attempt identity. A Go SDK wrapper or Rust gRPC host can map Xiron's native context into this transport-neutral API.

Reference implementation contracts: [Xiron repository](https://github.com/xiron-runtime/xiron), [Xiron dev branch](https://github.com/xiron-runtime/xiron/tree/dev), [Executor protocol on dev](https://github.com/xiron-runtime/xiron/blob/dev/shared/protocol/executor/v1/executor.proto), [Go Executor SDK on dev](https://github.com/xiron-runtime/xiron/tree/dev/packages/executor-sdks/golang), and [Xiron architecture on dev](https://github.com/xiron-runtime/xiron/blob/dev/docs/ARCHITECTURE.md).


## Change isolation and compatibility

Xiron is under active development and its protocol, SDK structures, and runtime implementation can change. Bro therefore treats Xiron as an optional external host, not a foundational dependency. Only `integrations/xiron-executor` may interpret Xiron-specific execution context or request envelopes. The adapter consumes Bro-owned `ExecutionPlan`, `ExecutionEngine`, and `OperationIdentityStrategy` contracts. Changes to Xiron's request shape should require changes in the integration layer and its host-side mapping, not in Bro's language, provider, resource, or execution crates. The `dev` links above are research references and must be rechecked when upgrading the integration.


### Delivery-aware idempotency

The Xiron Executor `ExecuteRequest` on the `dev` branch carries `logical_operation_id` and `attempt_id`; its `ResumeInput` additionally carries `delivery_id`. Xiron documents that a resumed invocation retains the logical operation ID, receives a new attempt ID, and may redeliver the same delivery. Therefore provider idempotency identity must be scoped to `(logical_operation_id, delivery_id, deterministic step identity)`, not merely `(logical_operation_id, step)` and never to `attempt_id`. The initial invocation has no delivery ID and uses a distinct initial-delivery namespace. A retry of the same resume delivery reuses the same key; a later signal/timer delivery does not. The host mapping must populate `XironExecutionContext.delivery_id` from `req.Resume.DeliveryID` when `Resume` is present. This contract is validated by adapter tests.


### Native Executor context and response mapping

`integrations/xiron-executor` exposes `XironExecutorRequestContext` and `XironResumeRequest` as transport-neutral projections of Xiron's `ExecuteRequest` and `ResumeInput`. A host maps generated protocol fields into these DTOs and uses `TryFrom` to validate and create `XironExecutionContext`. This keeps protobuf and SDK dependencies out of Bro's adapter while preserving execution, correlation, attempt, logical-operation, timeout, and resume-delivery metadata. Xiron's protocol timeout `0` means no timeout; negative values are rejected. A resume must include a recognized cause and non-empty delivery ID; signal resumes also require a signal name. The complete resume payload map is preserved without interpreting application-specific fields.

The adapter response now follows Xiron's actual `ExecuteResponse` wire shape: `result`, `error`, and string-valued `metadata`. Bro's typed `ExecutionFailure` is encoded in `metadata[\"bro.execution_failure.v1\"]`, rather than a non-protocol top-level field. This allows an Xiron executor host to preserve structured retry/reconciliation information without changing Xiron's protocol. The failure can be decoded through `failure_from_metadata()`.


The adapter also exposes a validated `XironSuspendOutcome` representation and `XironExecutorResponse::suspended` constructor. This preserves the native `ExecuteResponse.suspend` shape for a host that chooses to expose suspension. It does not create waits, timers, or durable workflow state; those remain Xiron responsibilities.


### Xiron Executor protocol negotiation

The adapter exposes transport-neutral Initialize request/response DTOs and an initialize handshake. It accepts only Xiron's native xiron/executor-v1 protocol and rejects xiron/executor-v1-json for resource mutations because that transport omits the logical-operation and resume-delivery identity fields Bro needs for deterministic idempotency. The handshake advertises the adapter's cancellation and suspend features and returns the selected engine and identity-strategy IDs in metadata. Hosts still own transport-specific cancellation bridging and must not advertise suspend unless their Xiron runtime negotiated it.

Resume validation checks that the top-level delivery identity matches the preserved resume metadata. It also rejects signal payloads on timer and deadline deliveries, matching the Xiron protocol contract. These validations remain inside the optional integration boundary; no Xiron protocol dependency is introduced into Bro core.


The adapter's execute_request entry point combines native request-context conversion, validation, optional cancellation forwarding, and execution dispatch. This prevents host adapters from duplicating context mapping rules or accidentally dispatching malformed resume metadata.


### Host capability negotiation and lifecycle

The adapter now defaults to advertising no optional transport features. A host must explicitly configure cancellation and suspend support through `XironHostCapabilities`; this prevents the Initialize handshake from claiming behavior the embedding host has not implemented. The native Xiron SDK supplies the complete execution context and request-scoped cancellation context through its outcome-aware handler. The host maps those values into the adapter DTOs and bridges cancellation to Bro's token.

`XironExecutorSession` provides process-lifetime protocol state without owning a transport: idempotent initialization, admission control, optional concurrency limits, readiness/active-count health projection, graceful admission shutdown, and deadline-bounded drain waiting. The actual Go SDK continues to own gRPC socket serving, readiness signaling, and process lifecycle. Bro's adapter remains transport-neutral and has no Xiron SDK dependency.


### Native Go SDK host bridge

A separate Go module now implements the Xiron SDK's outcome-aware Handler boundary at `integrations/xiron-go-host`. It maps the complete SDK execution context, including stable logical-operation identity, per-attempt identity, timeout, and resume delivery payload, into a transport-neutral Bro Bridge interface. The original request-scoped Go context is passed directly to the bridge for cancellation propagation. The host intersects adapter features with explicitly enabled host capabilities, validates suspend outcomes, and maps them back to the SDK response type.

The Go module pins both Xiron submodules to one immutable upstream commit. Its Bridge interface deliberately leaves cgo/IPC transport selection replaceable; this implementation does not claim that a concrete Rust FFI or IPC transport has been completed. The Xiron SDK retains ownership of gRPC, socket readiness, and worker lifecycle.


### Versioned Go/Rust IPC transport

The native Go host now has a concrete Unix-domain-socket Bridge paired with `XironIpcServer` in the optional Rust Xiron adapter. Both sides use protocol version 1 JSON-lines envelopes with request IDs and explicit initialize, execute, cancel, health, shutdown, and error message kinds. Execute connections remain bidirectional: the Go client sends a matching cancel control frame on request-context cancellation, and the Rust server maps it to Bro's CancellationToken when cancellation was negotiated. The server polls for completion while reading control frames, bounds frame size and drain timeout, and refuses to replace a non-socket path.

This closes the previously abstract Bridge seam for local native hosts. It remains optional, Unix-only, and isolated from Bro core. The Go SDK continues to own the external Xiron gRPC service; the local socket is only the adapter transport from its callbacks to the Rust session.


## Production host composition

The optional Unix host exposes `host::XironHostBuilder`. A host can register one or more `ResourceProvider` implementations and let the adapter compose Bro's default `ProviderExecutionEngine`, or inject an arbitrary `ExecutionEngine`. These modes are mutually exclusive and provider IDs are validated before the IPC listener starts. The builder does not install a filesystem provider, select storage, or add persistence. Provider registration and deployment policy remain owned by the embedding application.

CI exercises this production composition path across two processes: the Go Xiron SDK handler sends a create plan to a Rust host built with the real MemoryProvider, then reconciles the provider's committed operation status using the same logical operation identity. This verifies actual provider mutation and idempotency reconciliation across the host boundary rather than a synthetic test engine.
