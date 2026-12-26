# Bro Core Architecture

This document describes the reusable Rust contracts and language front end. The current CLI remains filesystem-focused, but generic language and resource contracts must not assume that every resource is a path.

## Crate boundaries

The package builds a library and the existing `bro` executable.

- `src/lib.rs` is the embedding boundary.
- `bro::resource` exposes `ResourceKind`, `ResourceDescriptor`, `CommandOutput`, and the output schema version.
- `bro::language` exposes source lexing, source parsing, diagnostics, editor completion, and hover information.
- `bro::provider` exposes provider capabilities, operation requests, execution plans, a duplicate-safe `ProviderRegistry`, and the provider execution contract. The registry resolves all providers and capabilities before execution; returned resources are checked for valid descriptors, provider ownership, and duplicate identities.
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
- `LanguageService::analyze(source)` returns the parsed document plus semantic diagnostics for unknown commands, invalid `where` fields/operators, and malformed size/age values. `parse(source)` remains the syntax-only entry point.
- `LanguageService::complete(source, byte_offset)` returns built-in contextual completion candidates and replacement ranges; `complete_with_context` augments them with provider-supplied resource kinds, attribute names, and attribute values.
- `LanguageService::hover(source, byte_offset)` returns documentation for a recognized token.

All offsets and ranges use UTF-8 byte positions. `line_column` and `offset_at_line_column` provide clamped, UTF-8-boundary-safe conversion. Consumers must not interpret these positions as UTF-16 code units; convert offsets at the UI bridge boundary when an editor uses a different indexing convention.

The parser currently preserves command-stage tokens and builds a structured predicate/boolean AST for `where`; AND binds more tightly than OR, and parenthesized groups are retained. `WhereExpression::matches` evaluates against the public provider-neutral `ResourceDescriptor`, including provider-defined `attribute.KEY` values. Filesystem-only metadata predicates return no match when the provider omits that metadata. The existing CLI shell-token parser remains as a compatibility front end, but its predicate matching now delegates to the same core evaluator. The next language work is to enrich command-specific AST nodes, validate command grammar, and make diagnostics/completions semantic rather than keyword-only.

## Replaceable execution engines

The language frontend and execution machinery are separate public concerns. The language service analyses source and produces language structures; it does not construct a provider registry, select a runtime, or perform side effects. Hosts choose an implementation of the public `bro::execution::ExecutionEngine` trait and pass it an `ExecutionPlan`.

An engine owns plan validation and execution policy. It may execute locally, delegate to a remote service, run in a sandbox, or integrate with a host runtime. The trait returns typed `ExecutionPlanPreview` and `ExecutionStepResult` values and has no dependency on Clap, terminal UI, filesystem paths, or a particular resource provider.

`ProviderExecutionEngine` is Bro's optional default implementation. It delegates plan steps to a `ProviderRegistry`; each `ResourceProvider` implements operations against a resource system. A provider is not an execution engine, and an engine is not required to use Bro's provider registry. External hosts can implement `ExecutionEngine` directly without implementing `ResourceProvider`.

The CLI application accepts a host-supplied engine and otherwise constructs the default provider-backed filesystem engine. A host-supplied engine instance is shared by the initial pipeline command and all provider-backed pipeline stages. CLI pipeline provider operations use the same engine interface. This is a Rust trait-based extension boundary; it does not imply dynamic library loading or a stable third-party binary plugin ABI.

## Provider planning and execution

A provider advertises supported `OperationKind` values through `ProviderCapabilities`. An `OperationRequest` carries typed operation intent, provider-neutral resource inputs, and provider-owned parameters.

`plan_operation` rejects unsupported operations and resources owned by another provider. A serializable `ExecutionPlan` preserves the ordered provider operations. `execute_plan` performs a full provider/capability preflight before invoking any provider, then executes steps in order and returns typed resource outputs.

Providers own the interpretation of their parameters and locators, as well as transactional and safety guarantees. The core does not turn opaque locations into filesystem paths.

The provider contract includes an optional side-effect-free `validate` hook. `plan_operation` and registry preflight invoke it before execution, allowing adapters to reject provider-specific parameters before any pipeline command mutates resources. The registry validates every planned provider, capability, and request before executing the first step.

Provider results separate resource descriptors, opaque content, and structured execution metadata. `ResourcePayload` associates raw bytes and an optional media type with a resource identity; content is not stored in generic descriptor attributes. The additive `execute_with_data` hook preserves compatibility with descriptor-only providers, while the registry verifies that every payload refers to a resource returned by the same operation and rejects duplicate or orphan payloads. Optional provider metadata is carried on both `ProviderExecutionOutput` and `ExecutionStepResult`; it is distinct from resource attributes and byte payloads, so adapters can return operation reports without process-local side channels. Hosts should choose an appropriate transport encoding for byte payloads rather than treating them as ordinary metadata.

## Desktop IDE direction

A future Tauri application should call these library APIs through a narrow Rust command/IPC bridge. The TypeScript editor should render diagnostics, completion candidates, hover content, and source ranges returned by Rust. It should not duplicate Bro's parser or provider semantics. No desktop UI or Tauri dependency belongs in this core crate.


## In-memory provider reference implementation

`bro::provider::memory::MemoryProvider` is a concrete, process-local backend for
examples, tests, and embedded applications. It implements discover, read,
create, copy, move, delete, and write using provider-neutral descriptors.
State is held in a synchronized ordered map and is lost when the provider is
dropped or the process exits.

Each individual batch operation validates its complete input set before
committing changes. A failed multi-resource delete or write therefore does not
partially apply. The provider is deliberately not presented as persistent
storage and does not replace the filesystem adapter. Provider-specific
parameters are documented by the implementation: create accepts a serialized
`resource`, copy/move accept `new_id` and optional `new_location`, and write
accepts optional `attributes` and `location`.


## Semantic diagnostics and editor positions

`LanguageService::analyze` layers semantic checks over the recoverable source parser. It reports unknown command names, unknown `where` fields, field/operator category mismatches, and invalid size or age literals using stable diagnostic codes, primary byte ranges, and actionable help. It intentionally leaves incomplete expressions to parser diagnostics rather than reporting cascading semantic errors. `parse` remains available when a caller needs syntax-only parsing. Source position conversion helpers clamp out-of-range coordinates and never return offsets inside UTF-8 code points.


`CompletionContext` is an optional, provider-neutral input to editor completion. A provider or host application can supply known resource kinds, attribute names, and values for selected attributes. These are suggestions only: they do not register provider schemas, validate execution requests, or change the language grammar. The default completion method remains useful without any provider connection.


## Filesystem provider and CLI pipeline

The CLI registers a concrete `FilesystemProvider` for provider-backed pipeline mutations and top-level create, copy, move, delete, write, and list commands. Those top-level commands now translate their parsed arguments into provider-neutral operation requests, construct execution plans, run registry preflight, and execute through the same adapter used by pipelines. Create requests carry absolute target locations and an optional explicit resource kind; delete requests preserve explicit permanent-delete intent. This makes the provider registry the execution boundary for all primary filesystem mutation commands in both entry paths. The adapter converts filesystem resource locations to absolute paths only inside the adapter and delegates create, copy, move, delete, and write operations to the existing command managers. The adapter also implements provider-level discovery with deterministic ordering, optional recursion and kind filtering, configured exclusions, and no symlink traversal. This preserves their batch preflight, rollback, symlink protections, dry-run behavior, and reversible-delete semantics rather than maintaining a second filesystem implementation.

Before the first pipeline command runs, the CLI constructs a provider plan for all provider-backed stages and asks the registry to preview it. The adapter's side-effect-free validation hook checks operation parameters and resource ownership during this preflight. At execution time, each stage is planned again with its actual preceding-stage output and executed through the registry. The adapter serializes the original command report into provider execution metadata so per-item statuses, byte counts, recovery metadata, and diagnostics remain part of the CLI response without a mutex-backed side channel. The CLI reconstructs its presentation report from the registry's typed execution result.

Pure language transformations (`where`, `take`, `skip`, `reverse`, and `sort`) remain provider-neutral and operate directly on resource descriptors. The filesystem adapter supports `discover`, `read`, create, copy, move, delete, and write. Read accepts regular file resources and returns opaque bytes with a best-effort media type. It refuses directories and symbolic links, and applies a configurable `max_bytes` limit (16 MiB by default) across the complete batch to bound aggregate memory use. The read result preserves the original resource descriptors and returns content separately as provider payloads. Top-level `list` now uses the provider's typed discovery operation; the CLI adapts returned resources into its established list data shape and keeps terminal tree rendering in the presentation layer. Top-level `find` now issues a provider `Search` operation through the same execution engine. The filesystem adapter implements name and content matching, type filtering, case-insensitive matching, exclusions, and the existing CLI match-data contract. Search remains an optional provider capability; providers that do not support it reject the request during preflight. Recovery/restore commands remain migration work.

The current read implementation buffers each requested file in memory. A future streaming/blob interface is required for very large resources and high-throughput providers; hosts should not assume that the current payload API is a streaming contract.


Filesystem discovery requests require an absolute `root` parameter and accept optional `recursive` (boolean) and `kind` (`file` or `directory`) parameters. If `recursive` is omitted, the provider uses the CLI context's recursive setting. Configured exclusions are applied relative to the discovery root; symbolic links and non-file/non-directory entries are skipped rather than followed.


## Product boundary: programming-language platform, not mandatory runtime

Bro's primary responsibility is language engineering: language definitions, source parsing, syntax trees, semantic analysis, diagnostics, composition, intermediate representations, compiler interfaces, and editor services. The CLI and filesystem adapter are one application of those capabilities, not the definition of the language platform.

The `bro::execution::ExecutionEngine` API is an optional host-integration contract retained for applications that want Bro plans executed through a host-selected engine. It is not a required stage of language compilation and does not make Bro responsible for process supervision, scheduling, deployment, workers, runtime lifecycle, or durable execution. A consuming application may replace it entirely or never use it. Providers are likewise optional resource adapters and are not compiler backends.

## Language composition IR and compiler backends

`bro::language::ir` defines a serializable, target-neutral composition model. A `CompilationUnit` contains components, each with an opaque language identifier, source text/provenance, declared typed inputs and outputs, explicit build dependencies, and backend-owned options. Bindings connect declared output ports to input ports and must state how values cross a language boundary: a direct boundary, a named serialization format, or a backend-defined foreign-function ABI.

The boundary type system intentionally starts small and conservative. It supports common scalar types, bytes, JSON, lists, optionals, and opaque named types. Integer values may flow into number inputs; incompatible types are rejected. The IR validator checks duplicate identities, missing components and ports, invalid boundary declarations, and dependency cycles. Diagnostics retain source origins where supplied.

A `CompilerBackend` is independently replaceable. It declares language/target support and explicit support for each cross-language boundary contract, then consumes a validated compilation unit plus options. The conservative default permits direct calls only between components using the same language; serialized formats and foreign-function ABIs require backend opt-in. It returns opaque `CompilationArtifact` values and diagnostics. Bro does not interpret artifact bytes, invoke them, or require that a backend use a particular toolchain. A backend can wrap Rust, Go, C, another compiler, a transpiler, or a host-specific code generator. The compiler API does not require `ExecutionEngine`, `ProviderRegistry`, or any runtime.

This is an initial composition contract, not a claim that arbitrary languages can safely call one another without an ABI. Direct calls require a backend/host guarantee; serialized boundaries require an explicit format; foreign-function boundaries require an explicit ABI. Memory ownership, error translation, async behavior, calling conventions, and schema evolution need further contracts before broad interoperability is promised.

No downstream runtime is privileged by this model. A runtime project may consume generated artifacts or define an adapter/backend of its own, but the language core must not import that runtime's manifest, scheduler, executor, or lifecycle types.


## Stable language, replaceable implementation

A language definition and its implementation are separate compatibility surfaces. The language contract describes syntax, typing, observable semantics, standard capabilities, and versioned interfaces. A compiler backend or execution host is an implementation choice. Replacing an implementation is safe only when the replacement satisfies the same declared language contract and component interface contracts.

The initial `CompilerRegistry` selects a backend independently for each component language. Hosts can register distinct Rust, Go, C, or custom backends, and replace one language's backend without changing source components or unrelated backend registrations. The registry preflights backend availability, target support, and both sides of every declared cross-language boundary before invoking any compiler. It compiles each component independently and returns the selected backend identity with its artifacts. The host remains responsible for linking, packaging, deployment, and execution; this registry does not claim to solve those runtime concerns.

This is the first step toward implementation portability, not a guarantee of behavioral equivalence. A new compiler/runtime may differ in bugs, undefined behavior, floating-point details, concurrency scheduling, resource limits, ABI, or standard-library behavior. Bro must eventually define versioned semantic contracts and conformance suites, plus explicit interface compatibility and migration policies. A backend should declare which language semantic versions and features it implements; a host should be able to reject an implementation that does not satisfy the program's required contract. Differential tests and conformance suites can provide strong evidence, but cannot prove equivalence for arbitrary programs.

Stable source syntax alone is insufficient. The source language's observable semantics and public component interfaces must remain stable, while implementation details remain replaceable. When a program relies on backend-specific extensions, those dependencies must be explicit and detectable rather than silently changing the language's meaning.
