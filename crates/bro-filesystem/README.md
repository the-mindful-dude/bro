# bro-filesystem

<p align="center"><img src="../../docs/architecture/assets/filesystem-adapter.svg" alt="filesystem adapter architecture" width="100%"></p>

Owns: low-level filesystem copy/create/delete primitives, path safety, staging, rollback, and reusable filesystem helpers independent of CLI state.

Does not own: generic resource identity or output contracts, language syntax, IR, provider registration, engine policy, global configuration, CLI flags, progress presentation, or terminal rendering.

Public contract: functions operate on filesystem paths and expose explicit errors/progress hooks. They are not generic resource APIs. The CLI filesystem provider adapter owns conversion from opaque resource locations to absolute filesystem paths.

Dependencies: filesystem-specific libraries only. Must not depend on language, provider, execution, config, or CLI.

Verification: cargo test -p bro-filesystem.
