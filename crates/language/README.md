# language

Owns source text lexing and parsing, the built in command language AST, source aware diagnostics, analysis, completion, hover, source positions, and the initial composition representation with its validation and compiler backend interfaces.

Does not own Clap or terminal parsing, filesystem operations, providers, resource execution engines, compiler toolchains, artifact loading, linking, deployment, or Xiron runtime types.

The public API exposes source language services, versioned `LanguageDescriptor` metadata, the `LanguageFrontend` contract, deterministic `LanguageRegistry` registration and dependency resolution, immutable `LanguageProfile` snapshots, and a serializable source-preserving AST. Frontends expose independent lexing, parsing, AST construction, semantic analysis, completion, and hover hooks. The built-in Bro service is available through `BuiltinLanguageFrontend`. The AST retains original source and UTF 8 byte ranges, distinguishes positional arguments, options, inline option values, and the end-of-options marker, and preserves `where` expressions. Option arity and command-specific meaning remain semantic concerns rather than assumptions in the generic syntax tree. The CLI's `where` compatibility parser now delegates to the shared language grammar and converts its result into execution-facing types. The current composition model is not a complete semantic IR. Typed operations, dialect registration, verification, and lowering passes remain planned work.

It may depend on `resource` and serialization libraries. It must not depend on the CLI, provider, execution, filesystem, configuration, or Xiron.

Verify with `cargo test -p language`.
