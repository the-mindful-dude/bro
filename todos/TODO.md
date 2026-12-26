# Bro Programming-Language Platform Roadmap

This roadmap tracks Bro as a reusable programming-language platform: language definitions, parsing, semantics, composition, intermediate representation, compiler backends, and editor tooling. Bro must not become a mandatory execution runtime. Runtime and execution facilities are optional host integrations, replaceable by consuming applications. Work is developed on `dev`; `main` is not modified.

## Phase 1 — Reusable Rust library boundary

**Tracking issue:** [#2 — Expose Bro as a reusable Rust library with stable core APIs](https://github.com/the-mindful-dude/bro/issues/2)

- [x] Add `src/lib.rs` and configure the package to expose a library while retaining the existing CLI binary.
- [x] Define deliberate public exports for language, diagnostics, resource contracts, provider interfaces, and execution planning.
- [x] Keep Clap, terminal rendering, interactive prompts, process exit handling, and CLI orchestration outside the public core API.
- [ ] Review visibility and public error types; document API stability expectations.
- [x] Preserve the current command-output schema and serialized resource compatibility.
- [x] Add external-consumer integration tests that import the crate through its public API.
- [x] Add crate-level documentation and a minimal embedding example.

## Phase 2 — Source-text language front end

**Tracking issue:** [#3 — Implement a source-text lexer, syntax tree, and span-aware parser](https://github.com/the-mindful-dude/bro/issues/3)

- [x] Implement a UTF-8 source lexer with byte-based token spans.
- [x] Define a span-aware pipeline-stage syntax tree and a structured predicate/boolean AST for `where`; command-specific AST nodes remain open.
- [x] Parse source buffers directly instead of requiring shell-tokenized `OsString` input (initial pipeline-stage parser).
- [x] Preserve quoting, escapes, parentheses, pipeline separators, and `where` boolean precedence in the source lexer/parser.
- [x] Add parser recovery and structured diagnostics for empty/incomplete input and malformed pipeline stages.
- [x] Define structured diagnostics with stable codes, severity, primary byte spans, and actionable help; related spans remain open.
- [x] Provide UTF-8-safe source-offset and line/column conversion helpers with clamping at invalid positions.
- [ ] Keep the existing CLI parser working as a compatibility adapter over shared grammar/semantics.
- [x] Add unit and integration tests for partial input, malformed input, Unicode offsets, quoting, escapes, boolean precedence, and parser recovery.

## Phase 3 — Editor-ready language service

**Tracking issue:** [#4 — Build an editor-ready Bro language service for analysis, completion, and hover](https://github.com/the-mindful-dude/bro/issues/4)

- [x] Implement a public `LanguageService` over the source parser and semantic model.
- [x] Implement source-aware lexical and syntax diagnostics with stable codes, severity, byte ranges, and help. Semantic validation rules remain open.
- [x] Implement contextual completion for command names, pipeline stages, flags, `where` fields, operators, and common known values.
- [ ] Expand completion to every command's subcommands, positional arguments, resource kinds, and provider-supplied values.
- [x] Return completion kinds, replacement ranges, and deterministic candidate ordering.
- [x] Accept optional provider-supplied resource kinds, attribute names, and attribute values for contextual completions.
- [x] Implement hover/quick-info for core commands, `where` predicates/fields, and comparison operators.
- [ ] Expand hover documentation to every command subcommand and positional argument.
- [x] Support incomplete source as a normal editor state.
- [x] Bounds-check cursor offsets and consistently use UTF-8 byte positions.
- [ ] Expand fixture/golden coverage for every command and semantic error; analysis now diagnoses unknown commands, invalid where fields/operators, and malformed numeric metadata, with focused regression coverage.
- [x] Keep transport and UI concerns out of the core service API.

## Phase 3B — Extensible language packages and isolated language profiles

**Tracking issue:** [#9 — Design language packages and extensible grammar/semantic registries](https://github.com/the-mindful-dude/bro/issues/9)

- [ ] Define versioned language-package metadata and dependency resolution.
- [ ] Define isolated language profiles; extensions must not mutate a process-global grammar.
- [ ] Define grammar, AST, semantic, type-system, diagnostics, completion, hover, and compiler-backend extension contracts.
- [ ] Define deterministic extension ordering, conflict detection, and ambiguity diagnostics.
- [ ] Support host-registered native language extensions through an explicit Rust API.
- [ ] Keep package manifests declarative; do not execute arbitrary package code.
- [ ] Add conformance tests with two independent language profiles active in one host.
- [ ] Add sample custom languages that reuse Bro's compiler IR without depending on Bro's CLI or execution interfaces.

## Phase 4 — Provider-neutral execution and planning

**Tracking issue:** [#5 — Introduce provider-neutral execution, capability discovery, and execution plans](https://github.com/the-mindful-dude/bro/issues/5)

- [x] Define provider identity, capability discovery, resource resolution, and operation contracts.
- [x] Model provider operation requests with opaque resource descriptors rather than filesystem paths (CLI pipeline migration remains open).
- [x] Introduce a structured execution plan that separates validation/planning from side effects.
- [x] Validate provider capabilities and resource compatibility before any mutation.
- [x] Produce structured, provider-resolved dry-run plan previews without invoking providers or performing mutations.
- [x] Move filesystem path conversion and filesystem-only semantics into the CLI filesystem adapter; generic resource descriptors remain opaque.
- [x] Add a duplicate-safe public provider registry for embedding consumers.
- [x] Validate provider execution results for descriptor integrity, provider ownership, and duplicate identities.
- [x] Adapt existing create/copy/move/delete/write managers behind the filesystem provider without duplicating or weakening their safety, rollback, dry-run, and recovery behavior.
- [x] Implement provider-level filesystem reads with opaque byte payloads, resource identity association, media-type hints, bounded reads, and symlink/directory rejection.
- [ ] Add a streaming/blob payload contract for large resources and transports that cannot efficiently carry in-memory byte arrays.
- [ ] Preserve resource identity, provider, kind, opaque location, and attributes through pipeline transformations.
- [ ] Define mixed-provider selection and operation semantics explicitly.
- [x] Add fake-provider tests for capability checks, preflight, typed execution results, registry collisions, and provider-output integrity.
- [x] Implement a concrete transactional in-memory provider for discover/read/create/copy/move/write/delete, with atomic batch validation.
- [x] Add public API integration coverage for registry-driven in-memory resource lifecycle.
- [ ] Add mixed-provider pipeline semantics and persistent provider state where required; the current filesystem adapter is live and filesystem-backed but intentionally has no separate persistence layer.

## Phase 4A — Optional host execution integration

**Tracking issue:** [#7 — Decouple language plans from replaceable execution engines](https://github.com/the-mindful-dude/bro/issues/7)

This is an optional host-integration seam, not a mandate for Bro to own a runtime. Bro's primary product direction remains language engineering. A host may supply its own runtime or omit execution entirely.

- [x] Define a public `ExecutionEngine` trait over serializable execution plans and typed results.
- [x] Provide `ProviderExecutionEngine` as an optional default adapter over `ProviderRegistry`.
- [x] Allow external Rust hosts to implement an engine without implementing `ResourceProvider`.
- [x] Allow the CLI application host to inject an engine.
- [x] Route provider-backed CLI pipeline stages through the engine interface.
- [x] Add external-consumer tests for custom engines and the built-in provider engine.
- [ ] Make language plan construction and compilation demonstrably independent from engine selection.
- [x] Thread one host-injected engine through the initial command and every provider-backed pipeline stage.
- [ ] Add typed execution context, cancellation, progress/events, and engine capability/version negotiation.
- [ ] Document engine API stability and external-host integration.

**Boundary rule:** language frontends produce plans; execution engines consume them; providers are optional backends used by a particular engine. No engine or provider implementation is mandatory for the language service.

## Phase 5 — CLI integration, compatibility, documentation, and end-to-end verification

**Tracking issue:** [#6 — Integrate the language and provider core with CLI compatibility, docs, and end-to-end tests](https://github.com/the-mindful-dude/bro/issues/6)

- [ ] Route CLI interpretation through the shared grammar and semantic rules.
- [x] Route provider-backed CLI pipeline mutations through shared execution plans and the provider registry; pure selection/transformation stages remain in the language execution layer.
- [x] Route top-level create, copy, move, delete, and write commands through the provider registry using the same filesystem adapter and operation contracts as pipelines.
- [x] Route top-level find through the filesystem provider's Search capability and shared execution plans, preserving name/content matches, case handling, exclusions, typed output, and match metadata.
- [x] Route top-level list through provider-backed discovery requests while preserving the CLI list response schema and recursive/exclusion behavior.
- [ ] Preserve command syntax, shorthand inference, explicit file/dir restrictions, `where`, configuration precedence, and output formats.
- [ ] Expand end-to-end parse → analyze → plan → execute coverage; filesystem provider lifecycle, pipeline mutation paths, and top-level create/copy/move/delete/write/find/list paths now have integration-style tests.
- [ ] Add compatibility tests for the current output schema and existing consumers.
- [x] Document the library API, grammar/spans, language-service API, provider capabilities, execution planning, and current filesystem adapter boundaries.
- [ ] Update README and architecture documentation for future Tauri/TypeScript integration without implementing the desktop UI here.
- [ ] Ensure CI checks all targets, integration tests, formatting, Clippy with warnings denied, and documentation tests.
- [ ] Verify the completed work remains on `dev`; do not merge or push changes to `main`.

---

## Delivery rules

- Complete meaningful implementation slices; do not mark a phase complete based only on scaffolding or tests.
- Keep each checklist item linked to its tracking issue above.
- Update this file as work lands, and close issue checklist items only when their acceptance criteria are met.
- Run the full relevant test and CI suite after substantive changes.
- Preserve existing CLI behavior unless a separately reviewed compatibility change is explicitly approved.

## Phase 4B — Language composition and compiler backends

**Tracking issue:** [#8 — Build a language composition IR and replaceable compiler backend contracts](https://github.com/the-mindful-dude/bro/issues/8)

- [x] Define a serializable, target-neutral composition unit for components implemented in independently selected languages.
- [x] Model typed component input/output ports and explicit cross-language boundary contracts.
- [x] Preserve source provenance on interface declarations and bindings for diagnostics and editor navigation.
- [x] Validate component identity, port identity, references, type compatibility, backend language support, and dependency cycles before code generation.
- [x] Define a replaceable compiler backend interface that produces opaque artifacts and diagnostics without executing them.
- [x] Add public API integration tests composing Rust, Go, and C components through a fake backend.
- [ ] Define generic module/package imports, version constraints, and symbol visibility.
- [ ] Add explicit ABI/layout and serialization schema evolution contracts.
- [ ] Add incremental compilation inputs, dependency fingerprints, and artifact caching contracts.
- [ ] Define compiler diagnostics with related source locations and generated-to-source mapping.
- [ ] Add language definition packages and grammar/semantic extension registries.
- [ ] Connect command-specific AST and semantic analysis to compilation-unit construction.
- [ ] Add real optional language toolchain adapters outside the language-core crate.

**Boundary rule:** compiler backends transform validated language IR into artifacts. They do not execute artifacts, schedule components, own runtime lifecycle, or require Bro's provider registry or execution engine. No Xiron-specific contracts belong in this layer.
