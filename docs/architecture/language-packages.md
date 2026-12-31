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

The frontend contract exposes lexer, parser, AST, semantic analysis, completion, hover, and an optional lowering hook independently of the built-in service implementation. A frontend that implements lowering returns a Bro `ProgramModule`; `LanguageProfile::lower` verifies it before exposing it. The built-in command frontend intentionally does not claim general-purpose lowering.

## Extension model

## Declaration-attribute extension contract

For the first general-purpose Bro edition, the user-facing extension mechanism is a namespaced declaration attribute, not a custom variable/function reference sigil and not an arbitrary grammar plug-in.

An attribute has the form `@namespace::name` or `@namespace::name(typed_arguments)` and may precede only the declaration kinds listed by its provider contract. It cannot appear as an expression. The lexer/parser creates a generic attribute node; a package-provided descriptor validates the namespace, name, targets, typed arguments, Bro edition, and IR/lowering contribution.

Ordinary dependencies and compiler/host extensions use one package dependency graph. When a package is added, the resolver discovers its declared attributes. The developer does not edit a separate extension registry, syntax-extension list, language-profile manifest, or second lockfile. The lockfile is generated and updated by Bro.

Bro core does not provide persistence/durability annotations by default. An optional integration may provide `@xiron::durable`; without that package dependency it is an unknown-attribute diagnostic. The reserved `bro` attribute namespace is for attributes intentionally shipped by the Bro toolchain.

Attributes may choose an implementation for one function, type, field, or binding, but cannot silently redefine the global meaning of core declarations. Every expansion/lowering result must pass the normal static type, ownership, effect, capability, and safety verification. The compiler records the provider package and version in build provenance.

A declarative package manifest describes package identity and dependencies. It must not embed arbitrary executable code. Any executable compiler extension is a trusted build-time component, isolated behind a versioned interface with restricted host capabilities. Cross-process or Wasm extension hosting requires a separate protocol and sandbox policy.

Do not promise a stable Rust dynamic-library ABI in v1 until symbol stability, dependency isolation, versioning, and unload behavior have been designed.

## Compiler engine provider packages

Compiler engines are ordinary installable packages that implement the [Bro Compiler Engine Protocol](compiler-engine-protocol.md). They are not language frontends and do not add keywords to the language. A provider consumes verified ProgramIR and emits artifacts/diagnostics for the capabilities it declares.

A project may depend on one or more compiler-provider packages in the same dependency graph as libraries and declaration-attribute providers. The preferred provider may be recorded in bro.toml; a build command or trusted host may override it. bro.lock pins provider package version and integrity digest. There is no separate compiler-plugin manifest or compiler lockfile.

The provider is selected outside .bro source. Changing providers must not require changing function syntax, imports, declarations, or application logic. The source remains stable; target, ABI, artifact format, and ProgramEngine compatibility are still checked.

Compiler packages execute build-time code. The package manager/host must apply trust policy and isolation; provider packages must declare build-time requirements and must not inherit application runtime capabilities automatically.

## General-purpose Bro language extension contract

The proposed first general-purpose Bro language is specified in [the language specification](../language-specification.md). Existing LanguageProfile snapshots remain an internal host/compiler resolution object; ordinary projects do not configure or manage user-facing language profiles.

One normal dependency resolution pins exact package versions and integrity digests. Before parsing, the compiler builds an immutable internal resolution snapshot containing the Bro edition, dependency attributes, dialect contracts, and compiler capabilities. IDE analysis, formatting, diagnostics, lowering, compiler selection, and execution all consume that same snapshot; users do not author a second profile file.

The first edition does not support arbitrary user-defined keywords that rewrite the grammar. Prefer declaration attributes and ordinary functions/traits; they provide extension points without fragmenting parser behavior or editor tooling. A future grammar-extension API would require a separate design and explicit collision rules. Core declaration keywords cannot be claimed or redefined by dependencies.

A company may replace a selected implementation policy for one binding, struct, class, field, or function by applying a package-provided attribute or implementing a public trait. The adapter must preserve the core verifier's static typing, ownership/borrowing, effect, and safety invariants. A dependency cannot globally change the meaning of core syntax; an incompatible language fork is outside the normal package workflow.

Compiler engines, ProgramEngines, schedulers, allocators, and host services are independent implementation choices. Compatible replacements preserve the selected Bro edition's observable contract. Compiler providers may be selected in bro.toml, by an explicit build override, or by trusted host configuration; they are never selected through vendor-specific keywords in .bro source. ProgramEngine selection remains separate.

The initial extension implementation may compile native Rust packages into the host. Any later Wasm or out-of-process protocol must specify sandboxing, capability grants, memory/resource quotas, cancellation, version negotiation, and error transport. No extension may grant itself runtime authority by being imported or parsed.

## Existing implementation

The current `language` crate contains Bro's source lexer, parser, semantic service, completion and hover APIs, versioned frontend registry, immutable profiles, optional ProgramIR lowering contract, dialect dependency resolution, and the transitional composition/compiler backend contracts. It is the first built-in command-language frontend, not yet an independently packaged general-purpose language.

The primary execution path now passes the language-produced `CommandInvocation` into the application adapter. Create, copy, move, delete, find, list, and write build provider-neutral `OperationRequest` values from that invocation; they no longer derive execution arguments from Clap's command structs. Clap remains the terminal compatibility decoder for global process options and currently unmigrated nested commands such as restore/recover/config/env. Batch copy, explicit resource-kind intent, discovery, and search are covered by invocation-driven integration tests. This is a staged migration: command-specific AST variants and complete removal of the legacy Clap execution fallback remain open. See [Command language and execution flow](command-flow.md) for the complete current command path and supported terminal forms.

The CLI's composable pipeline stage parser validates command arity and argument constraints through the language-owned catalog. The primary CLI path also validates decoded command segments against the language-owned primary catalog after Clap has performed terminal argument decoding; native OS path arguments remain intact for execution. A primary-command catalog now covers create, copy, move, delete, find, list, write, restore, recover, config, env, and completions, including their primary option contracts. The `where` predicate parser uses the same language-owned grammar. The CLI adapter retains original operating-system strings for path values so non-UTF-8 paths are not lost. Source-text AST construction and shell-token compatibility inputs now converge on the same command invocation model, including option schemas. Primary resource command execution consumes the resulting invocation; remaining work is command-specific AST variants and migration of the nested command families still using Clap adapters.


### Command contracts are contributed by language packages

A `LanguageFrontend` may contribute a `CommandCatalog`; the default contribution is empty, so independently implemented languages do not inherit Bro's CLI grammar. A resolved `LanguageProfile` composes the selected catalogs in deterministic language-ID order. Duplicate command names or aliases fail with `LANG_COMMAND_CONFLICT` rather than silently selecting whichever package registered last. Hosts that intentionally adapt a command can apply a separate override catalog through `command_catalog_with_overrides`, making replacement policy explicit.

Command options may declare validated default values. An omitted option with a default is materialized in `CommandInvocation` using the canonical option name. Explicitly supplied values take precedence. Defaults are checked against the option's value constraint when the schema is registered, and flags cannot declare value defaults. Synthetic default values use the invocation's stage range because no source token exists.


## Invocation-driven host execution

The primary execution path passes the language-produced `CommandInvocation` into the application adapter. Create, copy, move, delete, find, list, and write build provider-neutral `OperationRequest` values from that invocation; they no longer derive execution arguments from Clap's command structs. Clap remains the terminal compatibility decoder for global process options and currently unmigrated nested commands such as restore, recover, config, and env. Batch copy, explicit resource-kind intent, discovery, and search are covered by invocation-driven integration tests. This is a staged migration: command-specific AST variants and complete removal of the legacy Clap execution fallback remain open.

## Dialect dependency resolution and lowering

The `LanguageRegistry` owns a host-supplied `DialectRegistry`. Hosts register versioned dialect descriptors explicitly. Each language descriptor may require exact dialect contract versions; resolving a language profile fails on a missing or mismatched dialect rather than guessing compatibility. The immutable profile carries the selected dialect registry into `lower`, and the profile verifies the frontend's ProgramIR against those contracts.

This does not make every dialect operation portable automatically. A frontend must preserve its own semantics, a pass must declare the dialect versions it needs and produces, and a backend must eventually declare which verified dialects it can consume or lower. Custom dialect types, verifier callbacks, interfaces, conversion rules, and semantic effect inference remain future work.
