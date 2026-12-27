# bro-cli

<p align="center"><img src="../../assets/bro-terminal.svg" alt="Bro resource-management CLI" width="100%"></p>

Owns: the bro terminal executable, Clap command declarations, shell-argument compatibility, CLI orchestration and command managers, filesystem provider adapter, terminal UI, human-readable reports, JSON presentation, and process exit codes.

Does not own: public language service or composition IR, generic resource/provider/execution contracts, low-level filesystem primitives, global configuration persistence, or generic diagnostics.

Public contract: the bro binary consumes workspace APIs. Existing command syntax, resource shorthand, pipeline behavior, safety policy, and JSON response compatibility must remain covered by regression tests. The shell parser is a compatibility adapter; language semantics belong in bro-language.

Dependencies: the bro facade, bro-config, bro-diagnostics, bro-filesystem, and terminal-specific libraries. No reusable crate may depend on this package.

Verification: cargo build -p bro-cli --bin bro and cargo test -p bro-cli.
