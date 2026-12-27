# language

Owns source text lexing and parsing, the built in command language AST, source aware diagnostics, analysis, completion, hover, source positions, and the initial composition representation with its validation and compiler backend interfaces.

Does not own Clap or terminal parsing, filesystem operations, providers, resource execution engines, compiler toolchains, artifact loading, linking, deployment, or Xiron runtime types.

The public API exposes language services and the current composition model. Resource predicates consume the public `resource` descriptor. Source offsets are UTF 8 byte offsets. The current composition model is not a complete semantic IR. Typed operations, dialect registration, verification, and lowering passes remain planned work.

It may depend on `resource` and serialization libraries. It must not depend on the CLI, provider, execution, filesystem, configuration, or Xiron.

Verify with `cargo test -p language`.
