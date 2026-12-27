# filesystem

Owns low level filesystem copy, create, and delete primitives, path safety, staging, rollback, and reusable filesystem helpers independent of CLI state.

Does not own generic resource identity or output contracts, language syntax, IR, provider registration, engine policy, global configuration, CLI flags, progress presentation, or terminal rendering.

Functions operate on filesystem paths and expose explicit errors and progress hooks. They are not generic resource APIs. The CLI filesystem adapter owns conversion from opaque resource locations to absolute filesystem paths.

Dependencies are limited to filesystem specific libraries. It must not depend on language, provider, execution, configuration, or CLI packages.

Verify with `cargo test -p filesystem`.
