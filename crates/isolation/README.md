# Bro Isolation Contract

This crate defines Bro's host-owned, versioned contract for replaceable isolation providers. It is separate from the resource-operation execution engine and from BCEP compiler-provider supervision.

## Scope

- Versioned provider descriptors with supported platforms, host-defined profile identifiers, and guarantee declarations.
- Explicit host-side provider selection, host-platform compatibility checks, and profile/guarantee negotiation.
- Validated serialized inputs and outputs with schema/media identifiers.
- Host-defined CPU, wall-time, memory, process/thread, workspace, input, and output budgets.
- `HostIsolationPolicy` resolves source-level minimum profile requests against a host default, chooses a profile at least as strong as both, selects the provider from trusted host configuration, and supplies all resource budgets.
- Session wrappers enforce input/output byte limits, reject reuse after cancellation/termination, make termination idempotent, and attempt termination when dropped.
- Session lifecycle operations for execute, cooperative cancel, explicit terminate, and best-effort cleanup on drop.
- Fail-closed negotiation before provider preparation, plus cleanup if actual provider guarantees are weaker than required.
- A host-owned session wrapper that enforces payload budgets on every execution and terminates sessions that violate output limits.

## Security ownership

Isolation profiles and concrete provider selection are host policy. A source-level requirement can request a minimum profile but cannot choose a trusted runtime, image, or backend, grant capabilities, supply resource budgets, or weaken the host default. The policy resolver chooses the least-strength configured profile that satisfies both the host default and requested minimum, including a superset of both profiles' required guarantees. Capabilities/effects and resource budgets remain independent contracts; this crate does not grant host permissions.

Provider descriptors are claims used for negotiation, not cryptographic proof. A provider implementation is part of the host trust boundary. Hosts must install and authorize providers explicitly; production providers need independent conformance and adversarial testing.

## Implementations

This crate contains no sandbox implementation. Native OS, WASM, OCI, microVM, and remote providers can implement the contract without Bro core depending on their runtime. The first-party implementation and general-purpose ProgramEngine integration remain separate work.
