# bro-resource

<p align="center"><img src="../../docs/architecture/assets/resource-contract.svg" alt="resource contract architecture" width="100%"></p>

Owns: provider-neutral resource identity, extensible kinds, opaque provider-owned locations, attributes, and the versioned output contract.

Does not own: path/URI interpretation, provider capabilities or operations, language grammar, IR, compiler backends, execution engines, CLI presentation, or filesystem safety policy.

Public contract: a resource has identity, kind, optional provider, optional opaque location, and attributes. Generic consumers must not infer filesystem semantics from a location. Content bytes are explicit provider payloads, not generic attributes. This is the authoritative owner of resource types.

Dependencies: serialization and general validation only. Must not depend on language, provider, execution, filesystem, CLI, or runtime implementations.

Verification: cargo test -p bro-resource.
