# Language Packages and Frontends

Bro should host independently defined languages without embedding every keyword, grammar rule, or semantic rule in the built-in CLI language.

## Frontend responsibilities

A language frontend owns lexical and syntactic rules, AST construction, semantic analysis, type rules, diagnostics, completion, hover, source mapping, and lowering into supported IR dialects.

The frontend does not own a compiler toolchain, artifact executor, resource provider, runtime scheduler, or terminal UI. It declares the semantic and IR contracts required by its output.

## Descriptor, frontend contract, and registry

The `language` crate now defines a serializable `LanguageDescriptor` with a stable identifier, display name, syntax and semantic versions, feature set, entry conventions, required dialect versions, exact language dependencies, and optional documentation reference. Descriptor validation rejects malformed identifiers, duplicate or self dependencies, and empty contract values.

`LanguageFrontend` is the host-facing native Rust contract for source analysis, context-aware completion, and hover. The built-in Bro service is exposed through `BuiltinLanguageFrontend`, so hosts select it through the same interface as independently authored frontends rather than depending on its concrete service type.

`LanguageRegistry` rejects duplicate registrations by default and exposes replacement as a separate explicit operation. Resolving requested languages checks exact syntax and semantic dependency versions, detects missing dependencies and dependency cycles, and produces a deterministic `LanguageProfile`. A profile is an immutable snapshot of selected frontend references; resolving another project's profile does not mutate it or the registry.

The current frontend contract does not yet expose independent lexer, parser, AST, or IR-lowering hooks. Those remain explicit extension work and must be added without forcing all languages to use the built-in Bro parser.

## Extension model

The first supported extension mechanism should be native Rust implementations registered through explicit APIs. This supports independently owned language packages while keeping versions and code execution under host control.

A declarative package manifest may describe language metadata and dependencies, but it must not embed arbitrary executable code. Cross-process extensions and Wasm-hosted frontends require a separate protocol, security model, and compatibility policy.

Do not promise a stable Rust dynamic-library ABI in v1 until symbol stability, dependency isolation, versioning, and unload behavior have been designed.

## Existing implementation

The current bro-language crate contains Bro's source lexer, parser, semantic service, completion and hover APIs, and composition IR/compiler backend contracts. It is the first language implementation, not yet a general language package registry.

The next step is to define the frontend contract and move built-in CLI grammar ownership fully into this crate. The terminal shell parser should be a compatibility adapter that feeds the same grammar, not a parallel implementation.
