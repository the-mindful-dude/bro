# platform

Owns the public facade and intentional top level re exports.

Does not own parser or IR implementation, resource or provider implementation, execution logic, CLI, filesystem operations, configuration persistence, terminal presentation, compiler toolchains, or runtime lifecycle.

The facade re exports the public APIs of `language`, `ir`, `resource`, `provider`, `execution`, and `diagnostics`. Each implementation package remains the authoritative owner of its types and behavior.

The facade depends on implementation packages. No implementation package may depend on this facade. It must not accumulate private business logic.

Verify with `cargo test -p platform` and `cargo test --workspace`.
