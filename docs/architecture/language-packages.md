# Language Packages and Frontends

Bro should host independently defined languages without embedding every keyword, grammar rule, or semantic rule in the built-in CLI language.

## Frontend responsibilities

A language frontend owns lexical and syntactic rules, AST construction, semantic analysis, type rules, diagnostics, completion, hover, source mapping, and lowering into supported IR dialects.

The frontend does not own a compiler toolchain, artifact executor, resource provider, runtime scheduler, or terminal UI. It declares the semantic and IR contracts required by its output.

## Descriptor, frontend contract, and registry

The `language` crate now defines a serializable `LanguageDescriptor` with a stable identifier, display name, syntax and semantic versions, feature set, entry conventions, required dialect versions, exact language dependencies, and optional documentation reference. Descriptor validation rejects malformed identifiers, duplicate or self dependencies, and empty contract values.

`LanguageFrontend` is the host-facing native Rust contract for lexing, parsing, AST construction, semantic analysis, context-aware completion, and hover. The built-in Bro service is exposed through `BuiltinLanguageFrontend`, so hosts select it through the same interface as independently authored frontends rather than depending on its concrete service type.

The language package now exposes a serializable `AstDocument` with the original source, source ranges, command stages, positional arguments, options, inline option values, and an explicit end-of-options marker. It preserves lexical categories and the existing structured `where` expression tree. Generic AST construction deliberately does not infer option arity or assign filesystem-specific meaning to arguments.

The language package also owns a serializable `CommandSchema` and deterministic `CommandCatalog`. Command schemas declare long and short options, aliases, value-taking behavior, requiredness, repeatability, value constraints, and conflicts. Schemas declare positional argument roles, requiredness, value constraints, aliases, and variadic behavior. They can also select alternate positional layouts based on validated option presence. For example, top-level copy/move distinguish `source destination` from `source... --to destination` in the language validator, so the host adapter receives semantic roles instead of guessing from positional indexes. Validation produces a `CommandInvocation` with canonical command identity, validated argument roles, validated options in source order, and source ranges. `analyze_commands` and `parse_command_tokens` share the same semantic validation path, so editor/source consumers and CLI compatibility adapters do not need separate option rules. Registration rejects conflicting identifiers and aliases; replacement is an explicit operation. The built-in composable pipeline stages have schemas for copy, move, delete, create, write, take, skip, reverse, and sort. Resource-kind values are intentionally provider-defined; language validation requires a non-empty kind but does not hard-code filesystem-specific kinds.

`LanguageRegistry` rejects duplicate registrations by default and exposes replacement as a separate explicit operation. Resolving requested languages checks exact syntax and semantic dependency versions, detects missing dependencies and dependency cycles, and produces a deterministic `LanguageProfile`. A profile is an immutable snapshot of selected frontend references; resolving another project's profile does not mutate it or the registry.

The frontend contract now exposes lexer, parser, and AST hooks independently of the built-in service implementation. Semantic analysis, completion, and hover remain available through the same interface. IR lowering is still a planned extension and must be added without forcing all languages to use the built-in Bro parser.

## Extension model

The first supported extension mechanism should be native Rust implementations registered through explicit APIs. This supports independently owned language packages while keeping versions and code execution under host control.

A declarative package manifest may describe language metadata and dependencies, but it must not embed arbitrary executable code. Cross-process extensions and Wasm-hosted frontends require a separate protocol, security model, and compatibility policy.

Do not promise a stable Rust dynamic-library ABI in v1 until symbol stability, dependency isolation, versioning, and unload behavior have been designed.

## Existing implementation

The current bro-language crate contains Bro's source lexer, parser, semantic service, completion and hover APIs, and composition IR/compiler backend contracts. It is the first language implementation, not yet a general language package registry.

The primary execution path now passes the language-produced `CommandInvocation` into the application adapter. Create, copy, move, delete, find, list, and write build provider-neutral `OperationRequest` values from that invocation; they no longer derive execution arguments from Clap's command structs. Clap remains the terminal compatibility decoder for global process options and currently unmigrated nested commands such as restore/recover/config/env. Batch copy, explicit resource-kind intent, discovery, and search are covered by invocation-driven integration tests. This is a staged migration: command-specific AST variants and complete removal of the legacy Clap execution fallback remain open. See [Command language and execution flow](command-flow.md) for the complete current command path and supported terminal forms.

The CLI's composable pipeline stage parser validates command arity and argument constraints through the language-owned catalog. The primary CLI path also validates decoded command segments against the language-owned primary catalog after Clap has performed terminal argument decoding; native OS path arguments remain intact for execution. A primary-command catalog now covers create, copy, move, delete, find, list, write, restore, recover, config, env, and completions, including their primary option contracts. The `where` predicate parser uses the same language-owned grammar. The CLI adapter retains original operating-system strings for path values so non-UTF-8 paths are not lost. Source-text AST construction and shell-token compatibility inputs now converge on the same command invocation model, including option schemas. Primary resource command execution consumes the resulting invocation; remaining work is command-specific AST variants and migration of the nested command families still using Clap adapters.


### Command contracts are contributed by language packages

A `LanguageFrontend` may contribute a `CommandCatalog`; the default contribution is empty, so independently implemented languages do not inherit Bro's CLI grammar. A resolved `LanguageProfile` composes the selected catalogs in deterministic language-ID order. Duplicate command names or aliases fail with `LANG_COMMAND_CONFLICT` rather than silently selecting whichever package registered last. Hosts that intentionally adapt a command can apply a separate override catalog through `command_catalog_with_overrides`, making replacement policy explicit.

Command options may declare validated default values. An omitted option with a default is materialized in `CommandInvocation` using the canonical option name. Explicitly supplied values take precedence. Defaults are checked against the option's value constraint when the schema is registered, and flags cannot declare value defaults. Synthetic default values use the invocation's stage range because no source token exists.


## Invocation-driven host execution

The primary execution path passes the language-produced `CommandInvocation` into the application adapter. Create, copy, move, delete, find, list, and write build provider-neutral `OperationRequest` values from that invocation; they no longer derive execution arguments from Clap's command structs. Clap remains the terminal compatibility decoder for global process options and currently unmigrated nested commands such as restore, recover, config, and env. Batch copy, explicit resource-kind intent, discovery, and search are covered by invocation-driven integration tests. This is a staged migration: command-specific AST variants and complete removal of the legacy Clap execution fallback remain open.
