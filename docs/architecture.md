# Bro Core Architecture

This document describes the reusable Rust contracts and language front end. The current CLI remains filesystem-focused, but generic language and resource contracts must not assume that every resource is a path.

## Crate boundaries

The package builds a library and the existing `bro` executable.

- `src/lib.rs` is the embedding boundary.
- `bro::resource` exposes `ResourceKind`, `ResourceDescriptor`, `CommandOutput`, and the output schema version.
- `bro::language` exposes source lexing, source parsing, diagnostics, editor completion, and hover information.
- `bro::provider` exposes provider capabilities, operation requests, execution plans, and the provider execution contract.
- `bro::diagnostics` exposes actionable diagnostic formatting without terminal rendering.

The CLI's Clap types, process lifecycle, terminal UI, and filesystem command managers are not part of the public library surface. The CLI should progressively become a consumer of these shared core APIs rather than defining a second grammar or execution model.

## Resource contract

A resource descriptor has:

- `id`: provider-neutral resource identity.
- `kind`: an extensible provider-defined resource kind.
- `provider`: the provider identifier, when known.
- `location`: an opaque provider-owned locator.
- `attributes`: extensible JSON metadata.

Generic language code may compare a location as text when a location predicate is requested, but must not parse it as a path, URI, or provider-specific identifier. Filesystem path conversion belongs inside the filesystem adapter.

`CommandOutput` is versioned and retains compatibility with legacy version-one filesystem output during deserialization.

## Source language API

Editor and embedded clients should pass source text directly to `bro::language`; they should not synthesize shell arguments.

- `lex(source)` returns tokens with half-open UTF-8 byte ranges and lexical diagnostics.
- `parse(source)` returns pipeline stages with source ranges and recoverable parse diagnostics.
- `LanguageService::analyze(source)` returns the parsed document and diagnostics.
- `LanguageService::complete(source, byte_offset)` returns contextual completion candidates and replacement ranges.
- `LanguageService::hover(source, byte_offset)` returns documentation for a recognized token.

All offsets and ranges use UTF-8 byte positions. Consumers must not interpret them as UTF-16 code units. Convert offsets at the UI bridge boundary when an editor uses a different indexing convention.

The parser currently preserves command-stage tokens instead of building every command-specific semantic node. The next language work is to enrich the AST, validate command-specific grammar, and make diagnostics/completions semantic rather than keyword-only.

## Provider planning and execution

A provider advertises supported `OperationKind` values through `ProviderCapabilities`. An `OperationRequest` carries typed operation intent, provider-neutral resource inputs, and provider-owned parameters.

`plan_operation` rejects unsupported operations and resources owned by another provider. A serializable `ExecutionPlan` preserves the ordered provider operations. `execute_plan` performs a full provider/capability preflight before invoking any provider, then executes steps in order and returns typed resource outputs.

Providers own the interpretation of their parameters and locators, as well as transactional and safety guarantees. The core does not turn opaque locations into filesystem paths.

The current provider interface is an initial stable contract. The filesystem command managers have not yet been migrated behind it; that migration and a concrete in-memory provider are tracked separately.

## Desktop IDE direction

A future Tauri application should call these library APIs through a narrow Rust command/IPC bridge. The TypeScript editor should render diagnostics, completion candidates, hover content, and source ranges returned by Rust. It should not duplicate Bro's parser or provider semantics. No desktop UI or Tauri dependency belongs in this core crate.
