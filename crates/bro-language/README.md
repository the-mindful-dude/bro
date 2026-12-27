# bro-language

<p align="center"><img src="../../docs/architecture/assets/common-ir.svg" alt="Language frontend and common IR pipeline" width="100%"></p>

Owns: source-text lexer/parser, built-in Bro command language AST, source-aware diagnostics, analysis/completion/hover, source positions, initial composition IR, validation, boundary contracts, and compiler-backend interfaces.

Does not own: Clap or terminal parsing, filesystem operations, providers, resource execution engines, compiler toolchains, artifact loading, linking, deployment, or Xiron runtime types.

Public contract: exports language service and IR APIs. Resource predicates consume only the public bro-resource descriptor. Source offsets are UTF-8 byte offsets. The current composition IR is not a complete universal semantic IR; typed operations, dialect registry, verifier, and lowering passes remain v1 work.

Dependencies: may depend on bro-resource and serialization libraries. Must not depend on CLI, provider, execution, filesystem, config, or Xiron.

Verification: cargo test -p bro-language.
