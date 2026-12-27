# bro — Public Core Facade

<p align="center"><img src="../../docs/architecture/assets/workspace.svg" alt="Bro workspace crates" width="100%"></p>

Owns: public facade documentation and intentional top-level re-exports.

Does not own: parser or IR implementation; resource, provider, or execution implementation; CLI, filesystem, configuration, terminal UI, compiler toolchains, or runtime lifecycle.

Public contract: re-exports language, resource, provider, execution, and diagnostics APIs. The owning crate remains the authoritative implementation.

Dependency boundary: depends on the public APIs of implementation crates. No implementation crate may depend on this facade. This crate must not grow private business logic.

Verification: cargo test -p bro and cargo test --workspace.
