# config

Owns global configuration representation, JSON persistence, platform path resolution, typed setting and environment values, and validation.

Does not own CLI command policy, language or resource semantics, provider behavior, filesystem operation policy, execution engines, terminal presentation, or secret management.

Applications load and save `ConfigFile`, read and mutate typed settings, manage named values, and resolve the default configuration path. File permissions and atomic replacement behavior are part of the persistence contract.

Dependencies are limited to general serialization and validation libraries. It must not depend on the CLI or other application packages.

Verify with `cargo test -p config`.
