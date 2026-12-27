# Language Packages and Frontends

<p align="center">
  <img src="assets/workspace.svg" alt="Independent language frontends converge on shared platform contracts" width="100%">
</p>

Bro should host independently defined languages without embedding every keyword, grammar rule, or semantic rule in the built-in CLI language.

## Frontend responsibilities

A language frontend owns lexical and syntactic rules, AST construction, semantic analysis, type rules, diagnostics, completion, hover, source mapping, and lowering into supported IR dialects.

The frontend does not own a compiler toolchain, artifact executor, resource provider, runtime scheduler, or terminal UI. It declares the semantic and IR contracts required by its output.

## Descriptor and registry direction

A versioned language descriptor should identify the language, syntax version, semantic version, supported features, entry conventions, required dialects, documentation, and dependencies.

A LanguageFrontend contract should provide source analysis and lowering. Registry resolution must be explicit and deterministic. Duplicate language IDs, incompatible dependencies, and ambiguous grammar contributions must produce diagnostics.

Language profiles should be immutable after resolution. Loading one project's extensions must not mutate another project's grammar or semantic environment in the same process.

## Extension model

The first supported extension mechanism should be native Rust implementations registered through explicit APIs. This supports independently owned language packages while keeping versions and code execution under host control.

A declarative package manifest may describe language metadata and dependencies, but it must not embed arbitrary executable code. Cross-process extensions and Wasm-hosted frontends require a separate protocol, security model, and compatibility policy.

Do not promise a stable Rust dynamic-library ABI in v1 until symbol stability, dependency isolation, versioning, and unload behavior have been designed.

## Existing implementation

The current bro-language crate contains Bro's source lexer, parser, semantic service, completion and hover APIs, and composition IR/compiler backend contracts. It is the first language implementation, not yet a general language package registry.

The next step is to define the frontend contract and move built-in CLI grammar ownership fully into this crate. The terminal shell parser should be a compatibility adapter that feeds the same grammar, not a parallel implementation.
