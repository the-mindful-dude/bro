# Bro Isolation Contract

This crate defines Bro's host-owned, versioned contract for replaceable isolation providers. It is separate from the resource-operation execution engine and from BCEP compiler-provider supervision.

## Scope

- Versioned provider descriptors with supported platforms, host-defined profile identifiers, and guarantee declarations.
- Explicit host-side provider selection, host-platform compatibility checks, and profile/guarantee negotiation.
- Validated serialized inputs and outputs with schema/media identifiers.
- Host-defined CPU, wall-time, memory, process/thread, workspace, and output budgets.
- Session lifecycle operations for execute, cooperative cancel, explicit terminate, and best-effort cleanup on drop.
- Fail-closed negotiation before provider preparation, plus cleanup if actual provider guarantees are weaker than required.
- A host-owned session wrapper that enforces output budgets on every execution result and terminates sessions that violate them.

## Security ownership

Isolation profiles and concrete provider selection are host policy. A source-level requirement can request a minimum profile but cannot choose a trusted runtime, image, or backend, grant capabilities, or weaken policy. Capabilities/effects and resource budgets remain independent contracts; this crate does not grant host permissions.

Provider descriptors are claims used for negotiation, not cryptographic proof. A provider implementation is part of the host trust boundary. Hosts must install and authorize providers explicitly; production providers need independent conformance and adversarial testing.

## Implementations

This crate contains no sandbox implementation. Native OS, WASM, OCI, microVM, and remote providers can implement the contract without Bro core depending on their runtime. The first-party implementation and general-purpose ProgramEngine integration remain separate work.
