# resource

Owns provider neutral resource identity, extensible kinds, opaque provider owned locations, attributes, and the versioned output contract.

Does not own path or URI interpretation, provider capabilities or operations, language grammar, IR, compiler backends, execution engines, CLI presentation, or filesystem safety policy.

A resource has identity, kind, optional provider, optional opaque location, and attributes. Generic consumers must not infer filesystem semantics from a location. Content bytes are explicit provider payloads, not generic attributes. This package is the authoritative owner of resource types.

Dependencies are limited to serialization and general validation. It must not depend on language, provider, execution, filesystem, CLI, or runtime implementations.

Verify with `cargo test -p resource`.
