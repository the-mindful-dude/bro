# cli

Owns the `bro` terminal executable, command declarations, shell argument compatibility, CLI orchestration, filesystem provider adapter, terminal presentation, reports, and process exit behavior.

Does not own reusable language services, semantic representation, resource or provider contracts, execution engine implementation, filesystem primitives, configuration persistence, or generic diagnostics.

The binary remains named `bro`. The Cargo package and application directory are named `cli`. Existing command syntax, shorthand, pipeline behavior, safety policy, and JSON response compatibility are public behavior and require regression coverage.

The application consumes the `platform`, `config`, `diagnostics`, and `filesystem` public APIs. No reusable package may depend on this application.

Verify with `cargo build -p cli --bin bro` and `cargo test -p cli`.
