# provider

Owns operation kinds and requests, provider capabilities, validation contracts, serializable operation plans and previews, typed results, opaque payloads, provider registry and preflight, and the reference in memory provider.

Does not own language syntax or semantic IR, compiler backend selection, scheduling or host lifecycle policy, filesystem path handling, terminal presentation, or Xiron runtime provider mechanisms.

A provider advertises capabilities, validates provider owned parameters and inputs, and performs an operation. The registry rejects unavailable providers and unsupported or invalid steps before the first side effect.

Depends on the public contracts from `resource`. It must not depend on the CLI, filesystem, language, or execution packages.

Verify with `cargo test -p provider`.


## Provider conformance testing

Provider implementations can use `provider::testing::run_provider_conformance` from unit or integration tests. A suite supplies an isolated provider instance and ordered operation cases, declares the expected resource identities and kinds, and must cover every operation advertised by that provider. The harness executes each case through the same plan preflight and result validation path used by the provider registry. This catches missing capability implementations, invalid ownership, duplicate output identities, and incorrect output contracts without prescribing provider-specific storage or locator semantics.


## Cross-provider content transfer

The execution crate exposes `transfer_resource_content` for copying opaque bytes between existing resources owned by different providers. It preflights source Read and destination payload-Write capabilities before reading, preserves media type and raw bytes, and never deletes the source. A provider advertises payload writes with `ProviderCapabilities::with_payload_write()`; payloads are passed on `OperationRequest` separately from JSON parameters. Bro does not claim cross-provider atomicity: the destination provider owns the transaction guarantee for its individual write, while the source remains intact if the destination write fails.


Cross-provider move orchestration belongs to `execution`, not an individual provider. The execution layer preflights all required capabilities, verifies destination content before source deletion, and returns a serializable recovery journal if the final delete cannot be confirmed. Provider implementations remain responsible for their own operation-level transaction guarantees.


## Idempotent operation retries

`OperationRequest::with_idempotency_key` carries a caller-generated stable key independently from resource identity. A provider must explicitly advertise support per operation with `ProviderCapabilities::with_idempotency(operation)` before the registry accepts keyed requests. This declares process-local deduplication. Persistent implementations must instead use `with_durable_idempotency(operation)`, and may do so only when the mutation and idempotency result share one atomic durable commit boundary. Bro distinguishes these guarantees in `ProviderCapabilities::idempotency_durability`; it cannot manufacture deduplication for a provider that does not implement it.


## Idempotency implementation and conformance

The reference `MemoryProvider` implements keyed Create, Copy, Move, Delete, and Write operations. It serializes a keyed mutation with recording its completed result, replays that result for identical requests, rejects reuse with different request content, and does not cache failed operations. This guarantee is process-local because the provider itself is ephemeral; it is not a production durability claim. Persistent providers must commit their mutation and idempotency result atomically in their own transactional backend. `provider::testing::run_provider_idempotency_conformance` exercises sequential retries, concurrent retries, and conflicting-key rejection against disposable provider instances.


## Cooperative operation controls

The ResourceProvider::execute_with_control method exposes the provider-owned ProviderOperationControl contract. Providers with long-running operations should override it and poll control.check() during blocking loops, retries, streaming, and I/O. Cancellation tokens are cloneable across host and provider threads; deadlines use monotonic time. The default adapter checks before entering legacy provider code and intentionally does not reinterpret a completed legacy mutation as a cancellation failure. Providers must stop before reporting success when they observe cancellation themselves.


## Idempotent operation reconciliation

ResourceProvider::operation_status lets a host query the provider's recorded state for a previously submitted idempotency key without replaying the mutation. The result distinguishes Unsupported (no reconciliation API), Unknown (the provider has no record), InProgress, Committed (with the original execution output), and Failed (the provider confirms no commit and reports retryability). Unknown is not proof that a mutation did not happen. Providers should only return Committed when the mutation and idempotency record are atomically coupled. The memory provider implements this contract using its process-local idempotency cache; its status is lost on restart and is not a durable backend guarantee.


## Provider-enforced fencing

`OperationRequest::with_fencing(scope, token)` carries a monotonic ownership generation for a mutation scope. A provider must advertise each fenced operation with `ProviderCapabilities::with_fencing(operation)` and atomically reject tokens lower than the highest accepted token for that scope. A fencing token is not advisory metadata: the registry rejects fenced requests when the provider does not advertise enforcement, both during planning and complete-plan preflight. Providers must couple token comparison/advancement to their mutation boundary; merely checking the token in a host adapter is insufficient. `with_fencing(operation)` declares process-local enforcement; persistent implementations must use `with_durable_fencing(operation)` only when the highest accepted generation is atomically committed with the protected mutation. `ProviderCapabilities::fencing_durability` exposes the declared boundary. The reference MemoryProvider enforces monotonic tokens for Delete, Write, and Move within its process lifetime. Its state is ephemeral; durable providers must persist the highest accepted token alongside their mutation state. Idempotency keys remain independently required when retry result replay is needed.

The reusable `provider::testing::run_provider_fencing_conformance` suite exercises a real idempotent mutation under generation N, reconciles it under N+1, and verifies that a delayed N request is rejected after N+1 has been accepted. It requires both idempotency and fencing capabilities because safe takeover must preserve the logical operation result while rejecting stale ownership. Run it against a disposable provider instance; it performs mutations.


## Restart-boundary provider conformance

Persistent provider implementations should run `provider::restart_testing::run_provider_restart_conformance` in addition to the process-local idempotency and fencing suites. The factory must construct a fresh provider instance against the same durable backend on each call. The harness commits a real idempotent mutation under generation N, drops the provider instance, reopens it, requires operation-status reconciliation to return the original committed output, replays the logical operation under N+1, and verifies that a delayed N request is rejected after reconstruction. This catches providers that advertise durable guarantees while retaining idempotency or fencing state only in process memory. The suite performs mutations and requires a disposable namespace/backend.


The restart-boundary suite `provider::restart_testing::run_provider_restart_conformance` requires both idempotency and fencing to be explicitly declared `RestartSafe`. Process-local declarations are rejected before the harness performs a mutation. Legacy serialized capability records remain readable and default to process-local guarantees; deserialization never upgrades an old declaration into a durability claim.
