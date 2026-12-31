# cli

Owns the `bro` terminal executable, command declarations, shell argument compatibility, CLI orchestration, filesystem provider adapter, terminal presentation, reports, and process exit behavior.

Does not own reusable language services, semantic representation, resource or provider contracts, execution engine implementation, filesystem primitives, configuration persistence, or generic diagnostics.

The binary remains named `bro`. The Cargo package and application directory are named `cli`. Existing command syntax, shorthand, pipeline behavior, safety policy, and JSON response compatibility are public behavior and require regression coverage.

The application consumes the `platform`, `config`, `diagnostics`, and `filesystem` public APIs. No reusable package may depend on this application.

Primary create/copy/move/delete/find/list/write execution consumes the validated language `CommandInvocation` and constructs provider-neutral operation requests from its normalized values. Clap remains responsible for process-level options and the remaining unmigrated nested command families; it is not the semantic source for the migrated execution path.

Verify with `cargo build -p cli --bin bro` and `cargo test -p cli`.


## Configured resource providers

The CLI host defaults to the filesystem provider. A persistent SQLite provider can be selected explicitly through the existing configuration command:

```sh
bro config set provider.backend sqlite
bro config set provider.sqlite.path .bro/resources.sqlite
bro create file records/one.json
bro list records/
```

The database path is resolved relative to the selected working directory unless it is absolute. The default SQLite path is `.bro/resources.sqlite`. Set `provider.backend` to `filesystem` to restore the default behavior.

This setting selects the execution provider at the host boundary; it does not change Bro language syntax or provider-neutral operation contracts. The SQLite backend currently implements resource discovery, read, multi-target create, copy, move, text write, and permanent delete with transactional persistence, idempotency, and fencing. Because the SQLite host does not yet have a configured recovery journal, a default recoverable `delete` is rejected; pass `--permanent` to request permanent deletion. Filesystem-specific recovery commands (`recover` and `restore`) remain tied to the filesystem recovery store and should not be treated as SQLite recovery commands. Provider capabilities are checked before execution, so unsupported operations fail rather than silently falling back to the filesystem.
