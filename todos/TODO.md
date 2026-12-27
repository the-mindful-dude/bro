# Bro v1 — Engineering Roadmap

Bro v1 establishes Bro as a real, independently implemented language and program infrastructure platform. It is not a wrapper around LLVM, MLIR, Xiron, or another runtime. External compiler toolchains may be integrated through explicit backends, but Bro owns its language contracts, frontend APIs, IR model, verification, transformation pipeline, registries, lowering contracts, and tooling.

The governing design is [docs/architecture/README.md](../docs/architecture/README.md). Repository rules are in [AGENTS.md](../AGENTS.md).

## V1 foundation — Cargo workspace and boundaries

- [x] Replace the single root application source tree with a Cargo workspace.
- [x] Move reusable language services into bro-language.
- [x] Move provider-neutral resource and output contracts into bro-resource.
- [x] Move provider interfaces, registries, operation plans, and the memory provider into bro-provider.
- [x] Isolate the provider-operation execution interface in bro-execution.
- [x] Isolate reusable diagnostics in bro-diagnostics.
- [x] Isolate filesystem primitives in bro-filesystem.
- [x] Isolate global configuration in bro-config.
- [x] Preserve the public bro::... API through the bro-core facade crate.
- [x] Move the terminal application into apps/bro-cli.
- [x] Give every crate and application package an ownership README.
- [x] Establish AGENTS.md rules for branch discipline, boundaries, contracts, tests, and docs.
- [x] Move architecture docs under docs/architecture/ and add concept-specific animated diagrams.
- [ ] Verify the workspace using formatting, check, Clippy, unit, integration, and documentation tests.
- [ ] Verify CI against the first workspace commit and fix any integration failures.

## Phase 1 — One authoritative language pipeline

Related issues: [#3](https://github.com/the-mindful-dude/bro/issues/3), [#4](https://github.com/the-mindful-dude/bro/issues/4), [#6](https://github.com/the-mindful-dude/bro/issues/6)

- [ ] Finish command-specific AST nodes for every built-in command and pipeline stage.
- [ ] Move all grammar and semantic validation into bro-language.
- [ ] Make shell-token parsing a compatibility input adapter, not a second parser.
- [ ] Route CLI interpretation through the same parsed and semantically validated structures returned to editor clients.
- [ ] Define stable diagnostic codes, related locations, severity, and machine-readable fixes.
- [ ] Add valid, invalid, and incomplete golden fixtures for every command family.
- [ ] Prove CLI and editor analysis agree for the same source programs.
- [ ] Keep parsing and analysis side-effect-free.

## Phase 2 — Language packages and isolated profiles

Related issue: [#9](https://github.com/the-mindful-dude/bro/issues/9)

- [ ] Define a versioned LanguageDescriptor with identity, syntax version, semantic version, features, entry conventions, dependencies, and docs.
- [ ] Define a LanguageFrontend contract for lexing, parsing, AST construction, semantic analysis, completion, hover, and IR lowering.
- [ ] Implement a language registry with deterministic registration, selection, conflict detection, and explicit replacement policy.
- [ ] Build immutable language profiles so projects cannot mutate each other's grammar or semantic registries.
- [ ] Define extension points for lexical rules, grammar productions, AST builders, type rules, semantic passes, editor services, and lowering.
- [ ] Define deterministic extension ordering and diagnostics for ambiguous grammar contributions.
- [ ] Keep native Rust language implementations as the first extension mechanism; do not promise an unstable dynamic-library ABI.
- [ ] Add a second independently implemented language to prove the platform is not hard-coded to the built-in CLI grammar.

## Phase 3 — A real common IR and dialect/lowering system

Related issue: [#8](https://github.com/the-mindful-dude/bro/issues/8)

- [ ] Distinguish composition metadata from semantic program IR.
- [ ] Define the stable IR core: modules, symbols, values, typed operations, regions/blocks where needed, control flow, effects, and source provenance.
- [ ] Define a namespaced dialect registry and explicit dialect dependencies.
- [ ] Define dialect-owned operations, types, attributes, verifiers, and interfaces without allowing them to mutate core semantics.
- [ ] Implement deterministic verification and diagnostics for IR modules.
- [ ] Implement conversion/lowering passes with declared source and target dialect requirements.
- [ ] Reject unsupported semantics rather than silently dropping them.
- [ ] Define module/package imports, symbol visibility, dependency constraints, and stable identity.
- [ ] Define explicit interface schemas and versioned component contracts.
- [ ] Add canonical serialization and round-trip tests for supported IR versions.
- [ ] Add source-to-IR and IR-to-source provenance where possible.
- [ ] Do not claim the current composition IR is a complete universal semantic IR until implemented.

## Phase 4 — Compiler backends and reproducible artifacts

Related issues: [#8](https://github.com/the-mindful-dude/bro/issues/8), [#10](https://github.com/the-mindful-dude/bro/issues/10)

- [x] Define a compiler-backend contract that returns opaque artifacts and diagnostics without executing them.
- [x] Add language-specific backend registration, replacement, target checks, and cross-language boundary preflight.
- [ ] Allow multiple implementations of one language and resolve them by explicit policy rather than a single backend-per-language map.
- [ ] Require backend descriptors to declare semantic versions, features, dialects, targets, ABIs, and artifact formats.
- [ ] Implement real optional toolchain adapters; never present a fake backend as a production compiler.
- [ ] Define reproducible build inputs, compiler identity/version, target triple, flags, dependencies, and artifact digests.
- [ ] Add artifact caching keyed by complete, canonical build inputs.
- [ ] Define link/package contracts separately from compilation.
- [ ] Define backend-specific extension declarations and portability diagnostics.
- [ ] Add compiler conformance suites and differential tests.
- [ ] Define host-controlled canary, fallback, and rollback policies for backend replacement.

## Phase 5 — Engine and host contracts

Related issues: [#7](https://github.com/the-mindful-dude/bro/issues/7), [#5](https://github.com/the-mindful-dude/bro/issues/5)

- [x] Define a replaceable engine for provider-operation plans, separate from providers.
- [ ] Keep the provider-plan engine distinct from any future ProgramEngine that interprets common IR or executes compiled artifacts.
- [ ] Define engine descriptors and supported plan, IR, and artifact versions.
- [ ] Define host capability and permission contracts for filesystem, network, process, secrets, and environment access.
- [ ] Define typed execution failures, cancellation, deadlines, progress, and structured events.
- [ ] Define isolation and resource-limit requirements before claiming untrusted language or plugin execution.
- [ ] Keep scheduling, durable workflow lifecycle, deployment, and worker supervision host-owned unless separately justified.
- [ ] Complete provider semantics for mixed-provider selections and operations with single-provider constraints.
- [ ] Add real provider contract conformance tests.

## Phase 6 — Xiron Assembly language as an independent integration

See [Xiron integration boundary](../docs/architecture/xiron-integration.md).

- [ ] Implement the Xiron Assembly language package outside Bro core.
- [ ] Define the Assembly AST and validation against a versioned Xiron authoring contract.
- [ ] Lower Assembly declarations into the exact canonical manifest version Xiron accepts.
- [ ] Preserve parameters, results, nullable/required distinctions, structured value references, bindings, executor declarations, and runtime configuration.
- [ ] Implement an external compiler or adapter that emits a canonical JSON artifact; do not introduce Rust-Go FFI without a demonstrated need.
- [ ] Extend Xiron's builder/language registration through its public integration seam.
- [ ] Test a Bro-authored Assembly through Xiron's existing compiler, planner, and engine.
- [ ] Compare against an equivalent YAML- or TypeScript-authored Assembly.
- [ ] Keep Xiron manifests, runtime types, scheduler, executor resolution, and engine internals out of Bro core.

## Phase 7 — Professional language tooling

- [ ] Define formatting and syntax-preserving rewrite contracts.
- [ ] Add symbol resolution, go-to-definition, references, and workspace symbol search.
- [ ] Add code actions and structured quick fixes.
- [ ] Add optional LSP transport as an adapter over language services.
- [ ] Add language-package documentation generation and validation.
- [ ] Add project-level language profiles and lockfiles when package dependencies require reproducibility.

## Release gates

Bro v1 is not ready to call complete until the workspace has no circular/private cross-crate dependencies; every package has documented ownership and public contracts; CLI and editor share one authoritative grammar; the common IR has implemented verification and lowering rather than composition metadata alone; compiler and engine contracts remain separate and versioned; unsupported semantics fail explicitly; real end-to-end integrations exist; and formatting, compilation, Clippy, unit, integration, and documentation tests pass in CI.
