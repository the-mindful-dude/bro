# bro-config

<p align="center"><img src="../../docs/architecture/assets/configuration.svg" alt="configuration architecture" width="100%"></p>

Owns: global Bro configuration representation and JSON persistence, platform path resolution, typed setting/environment values, and validation.

Does not own: CLI command parsing/policy, language/resource/provider/filesystem/engine semantics, terminal UI, or secret-management services.

Public contract: applications load and save ConfigFile, read and mutate typed settings, manage named values, and resolve the default config path. File permissions and atomic replacement behavior are part of the persistence contract.

Dependencies: general serialization and validation libraries only. Must not depend on CLI, language, resource, provider, execution, filesystem, or Xiron.

Verification: cargo test -p bro-config.
