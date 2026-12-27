# language

Owns source text lexing and parsing, the built in command language AST, source aware diagnostics, analysis, completion, hover, source positions, and the initial composition representation with its validation and compiler backend interfaces.

Does not own Clap or terminal parsing, filesystem operations, providers, resource execution engines, compiler toolchains, artifact loading, linking, deployment, or Xiron runtime types.

The public API exposes source language services, versioned `LanguageDescriptor` metadata, the `LanguageFrontend` contract, deterministic `LanguageRegistry` registration and dependency resolution, immutable `LanguageProfile` snapshots, a serializable source-preserving AST, and reusable command schemas. Frontends expose independent lexing, parsing, AST construction, semantic analysis, completion, and hover hooks. The built-in Bro service is available through `BuiltinLanguageFrontend`. The AST retains original source and UTF 8 byte ranges, distinguishes positional arguments, options, inline option values, and the end-of-options marker, and preserves `where` expressions. `CommandCatalog` provides deterministic schema registration, aliases, explicit replacement, positional arity validation, value constraints, and source-ranged diagnostics. The CLI's `where` parser and composable pipeline stage parser now delegate grammar and argument validation to the language package. Filesystem paths remain in their original `OsString` representation at the CLI boundary, including non-UTF-8 paths. Resource kinds remain provider-defined: the language checks that a kind is present but does not restrict it to filesystem types such as file or directory. The current composition model is not a complete semantic IR. Typed operations, dialect registration, verification, and lowering passes remain planned work.

It may depend on `resource` and serialization libraries. It must not depend on the CLI, provider, execution, filesystem, configuration, or Xiron.

Verify with `cargo test -p language`.
