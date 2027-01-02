# Bro v1 — Engineering Roadmap

## Current verification status — 1 January 2027

The full CI workflow for the remote BCEP client adapter at commit `96b932a957ac2141bafc230989d539e199645118` passed (run [#52974058979](https://github.com/the-mindful-dude/bro/actions/runs/52974058979)): `cargo check --workspace --all-targets --locked`, Clippy with warnings denied, all workspace tests (including the live gRPC remote-provider registry roundtrip and structured rejection case), documentation tests, Xiron Go host build/race tests/vet, and shell syntax checks. The Cargo.lock includes the generated tonic/prost/protoc dependency graph, and CI enforces locked resolution. The earlier full workflow also passed on development head `8519eac523d69fa8412afff92dd2d1ef5852c252` (run [#53020676096](https://github.com/the-mindful-dude/bro/actions/runs/53020676096)). The most recent completed full workflow passed on `dev` head `88057ea529d489a46766e528d18fc8ab947a4af3` (run [#53182158725](https://github.com/the-mindful-dude/bro/actions/runs/53182158725)), including workspace check, Clippy with warnings denied, workspace tests, documentation tests, Xiron Go build/race tests/vet, and shell syntax checks. Subsequent documentation-only changes are awaiting their own completed CI run. These are development CI results, not release certification.

Bro v1 establishes Bro as a real, independently implemented language and program infrastructure platform. It is not a wrapper around LLVM, MLIR, Xiron, or another runtime. External compiler toolchains may be integrated through explicit backends, but Bro owns its language contracts, frontend APIs, semantic IR, verification, transformation pipeline, registries, lowering contracts, and tooling.

The governing product direction is [Bro Vision](../docs/VISION.md). The [architecture overview](../docs/architecture/README.md) defines subsystem ownership. The [Bro Compiler Engine Protocol](../docs/architecture/compiler-engine-protocol.md) defines the language-neutral compiler-provider contract; the initial host contract and shipped default provider now exist. The [language specification](../docs/language-specification.md) is authoritative for source semantics; [language design](../docs/language-design.md) summarizes readability and source conventions. [Stable language portability](../docs/architecture/language-portability.md), [common IR](../docs/architecture/common-ir.md), [compiler backend architecture](../docs/architecture/compiler-backends.md), and [execution engines](../docs/architecture/execution-engines.md) define implementation boundaries. Package layout is defined in [workspace architecture](../docs/architecture/workspace.md). Contributor rules are in [AGENTS.md](../AGENTS.md).

## Project direction and authoritative design documents

Start with [Bro Vision](../docs/VISION.md). Use [BCEP](../docs/architecture/compiler-engine-protocol.md) for compiler-provider work, [language specification](../docs/language-specification.md) for source semantics, [common IR](../docs/architecture/common-ir.md) for typed program meaning, [compiler backend architecture](../docs/architecture/compiler-backends.md) for artifact production, [language portability](../docs/architecture/language-portability.md) for replacement guarantees, and [execution engines](../docs/architecture/execution-engines.md) for runtime responsibilities. Contributor rules are in [AGENTS.md](../AGENTS.md).

## V1 foundation — Cargo workspace and boundaries

- [x] Replace the single root application source tree with a Cargo workspace.
- [x] Move reusable language services into language.
- [x] Move provider-neutral resource and output contracts into resource.
- [x] Move provider interfaces, registries, operation plans, and the memory provider into provider.
- [x] Isolate the provider-operation execution interface in execution.
- [x] Isolate reusable diagnostics in diagnostics.
- [x] Isolate filesystem primitives in filesystem.
- [x] Isolate global configuration in config.
- [x] Preserve the public platform::... API through the platform facade crate.
- [x] Move the terminal application into apps/cli.
- [x] Give every crate and application package an ownership README.
- [x] Establish AGENTS.md rules for branch discipline, boundaries, contracts, tests, and docs.
- [x] Move architecture documentation under docs/architecture/.
- [ ] Verify the workspace using formatting, check, Clippy, unit, integration, and documentation tests.
- [ ] Verify CI against the first workspace commit and fix any integration failures.
- [ ] Define the Bro v1 public API, semantic-versioning, serialized-contract, and deprecation policy.
- [ ] Enforce crate ownership with dependency-graph checks and architecture tests; reject cycles and private cross-crate access.
- [ ] Keep the current workspace honest about transitional ownership; do not create empty placeholder crates.

## Phase 1 — One authoritative language pipeline

The command parser/schema items in this phase maintain the existing CLI command surface. They are not the grammar for the general-purpose language; see [Command-language separation and CLI boundary](#command-language-separation-and-cli-boundary) and [issue #15](https://github.com/the-mindful-dude/bro/issues/15).

Related issues: [#3](https://github.com/the-mindful-dude/bro/issues/3), [#4](https://github.com/the-mindful-dude/bro/issues/4), [#6](https://github.com/the-mindful-dude/bro/issues/6)

- [ ] Finish command-specific AST nodes for every primary command and pipeline stage; generic AST and command invocation models now validate primary positional and option contracts, including option-dependent positional layouts.
- [ ] Move all remaining command-specific grammar and semantic validation into language; `where` and composable pipeline stage validation now use language-owned contracts.
- [x] Make shell-token `where` parsing a compatibility input adapter over the shared language grammar.
- [x] Add language-owned command schemas and semantic validation for composable pipeline stages; route the CLI pipeline adapter through those schemas.
- [x] Keep resource-kind constraints provider-neutral; validate presence in the language and defer supported-kind decisions to providers.
- [x] Converge source-text AST construction and shell-token compatibility parsing on the same typed command invocation model through `analyze_commands` and `parse_command_tokens`.
- [x] Route primary CLI command segments through shared language semantic validation after Clap decoding; preserve original OS strings for execution and keep Clap as the terminal argument decoder.
- [x] Validate pipeline producers through the same primary command schema and invocation registry as standalone commands; reject missing adapters instead of falling back to Clap execution.
- [x] Remove the Clap compatibility argument from application invocation dispatch; validated invocations are the sole dispatch contract.
- [x] Move config/env persistence services out of the pipeline execution module into the application configuration service.
- [x] Allow language frontends to contribute command catalogs; compose selected catalogs in immutable language profiles, reject ambiguous command ownership, and support explicit host overrides.
- [x] Normalize omitted command options through schema-validated defaults in the shared `CommandInvocation` model.
- [ ] Define stable diagnostic codes, related locations, severity, and machine-readable fixes.
- [ ] Add valid, invalid, and incomplete golden fixtures for every command family.
- [x] Route primary create, copy, move, delete, find, list, and write execution through the validated `CommandInvocation`; provider requests are constructed from canonical command identity, normalized options, and validated positional values.
- [x] Add option-dependent positional layouts to command schemas so copy/move distinguish positional source/destination syntax from multi-source `--to` syntax; adapters consume the assigned `source` and `destination` roles.
- [x] Add provider-defined `--kind KIND` syntax to create/copy/move/delete/find/list schemas and forward the validated value to provider operation requests; retain legacy `file`/`dir` forms as compatibility syntax.
- [x] Migrate restore execution to consume the validated `recovery-path` and optional `destination` invocation roles instead of reinterpreting the Clap command struct.
- [x] Migrate recover/config/env action execution to validated invocation adapters; recover consumes action/path/options and config/env consume action/key-or-name/value roles. Add persistence and recovery integration tests. Completion remains CLI-owned; remove the remaining Clap-typed execution fallback only after all command families have explicit adapters.
- [x] Add a host-extensible command adapter registry keyed by canonical command identity; host handlers consume validated invocations and can replace built-in command behavior without changing language syntax or provider execution.
- [x] Extract primary resource and recovery command implementations into independently registered built-in handlers; preserve host override precedence and retain the legacy Clap fallback only for command families without invocation adapters.
- [x] Register config and env as built-in invocation adapters over a shared synchronized configuration store; remove their special-case dispatch from the CLI runner and preserve host override precedence.
- [x] Move resource and recovery invocation handlers plus built-in adapter registration out of the application coordinator into a dedicated adapter module; keep the coordinator focused on lifecycle, host extension, and provider execution.
- [x] Introduce a host-owned resource binding contract for opaque locator resolution and provider ownership; route execution plans to the provider selected by that binding or their input resources instead of hard-coding the filesystem provider in command dispatch.
- [x] Route provider-backed pipeline stages to the owner of their typed input resources; preflight all stages against the discovered owner and reject mixed-provider mutation selections explicitly.
- [x] Support explicit cross-provider content copy with provider capability preflight and source retention on destination failure.
- [x] Implement cross-provider content move as a recoverable saga: preflight Read/Write/Delete, verify destination bytes before source deletion, and return a serializable journal when source deletion remains pending. Host-owned durable journal storage and operational recovery policy remain host responsibilities.
- [x] Replace CLI-only resource-kind prefix interpretation with language-owned normalization: leading `file` and `dir`/`directory` selectors become the canonical `kind` option, preserve provider-defined `--kind KIND`, reject ambiguous combined syntax, and leave command adapters with only semantic positional roles.
- [ ] Prove CLI and editor analysis agree for the same source programs; nested action schemas now have source-analysis/token-parser parity coverage.
- [ ] Keep parsing and analysis side-effect-free.

## Command-language separation and CLI boundary

Bro's general-purpose language is the product direction. The existing resource-oriented command language is a CLI application surface, not the core language grammar. Its implementation currently shares the `language` crate with general language-service and frontend contracts; this placement is transitional and must be assessed from actual dependency usage before extraction. Keep the existing CLI working during migration. Do not delete resource providers, provider-neutral operation plans, resource execution, persistence, or optional Xiron adapters merely because command syntax is being separated.

The migration is tracked in [issue #15](https://github.com/the-mindful-dude/bro/issues/15). The command-parser and CLI parity tasks in Phase 1 below remain scoped to maintaining the current CLI surface; they do not define the future general-purpose grammar.

- [x] Record the distinction between the CLI command language and the general-purpose language in the architecture and language design documents.
- [ ] Inventory command-specific AST, schema, catalog, invocation, completion, and validation dependencies across the language crate, CLI, profiles, and tests.
- [ ] Define a package/API boundary for command-language compatibility without moving generic frontend and source-service contracts unnecessarily.
- [ ] Extract command-specific parsing and semantic dispatch from the general-purpose language-facing API when the dependency inventory supports a safe migration.
- [ ] Preserve current CLI behavior, including native OS path handling, with regression and differential tests throughout extraction.
- [ ] Implement the general-purpose frontend independently from the command AST/catalog and lower its supported subset into verified ProgramIR.
- [ ] Decide the long-term packaging of the resource CLI only after the general-purpose build/run workflow is usable; do not assume destructive removal or permanent inclusion in core.

## User-facing language direction

- [x] Record the Rust-inspired, fully statically typed direction and single-spelling declaration policy in the canonical [language specification](../docs/language-specification.md).
- [x] Reserve `@` exclusively for namespaced declaration attributes; ordinary values, functions, methods, fields, and collection elements use plain identifiers and paths.
- [x] Specify typed declaration attributes, target validation, package-provided metadata, provider/version provenance, and the optional `@xiron::durable` example without claiming durability is built into Bro.
- [x] Define ordinary collection access, safe optional indexed reads, checked writes, and explicit `&` / `&mut` borrowing without a special sequence-reference sigil.
- [x] Specify explicit public/internal/private visibility, Option/Result error model, no-null rule, and deterministic .bro module/import mapping.
- [x] Settle one function/method form, inline generic bounds, receiver forms, match-only destructuring, postfix .await, checked integer/Decimal operators, and explicit !{effect} signatures.
- [x] Define ownership/borrowing, deterministic drop, Send/Sync cross-thread rules, structured task groups, bounded typed channels, and select tie/cancellation behavior as design contracts.
- [x] Simplify package management to one bro.toml, an automatically maintained bro.lock, and one dependency command surface. Extensions use ordinary package dependencies; no user-managed profile, extension registry, or second lockfile.
- [ ] Finalize the package metadata contract for attributes, compiler adapters, host integrations, trust, signing, and build-time execution restrictions.
- [ ] Resolve remaining Edition 1 grammar details through prototypes and conformance fixtures; the contract, task-failure, and compiler-provider direction is recorded in the Vision and architecture contracts.
- [ ] Define a complete formal grammar, precedence table, semantic rules, and valid/invalid/incomplete golden fixtures for every accepted declaration, attribute, and expression.
- [ ] Extend ProgramIR with verified aggregate, generic, ownership, borrow, drop, Option/Result, effect, async-state-machine, concurrency, and typed attribute-provenance contracts before frontend lowering.
- [ ] Implement the first general-purpose frontend with source maps, diagnostics, formatter, completion, and hover.
- [ ] Lower the supported subset into verified ProgramIR and prove its behavior through one real compiler backend and a separate ProgramEngine.
- [ ] Demonstrate compatible compiler, scheduler, allocator, and engine replacement without source changes; compare results, errors, cancellation, effects, and concurrency behavior.

Related issues: [#9](https://github.com/the-mindful-dude/bro/issues/9), [#12](https://github.com/the-mindful-dude/bro/issues/12).

## Reliability, lifecycle, and failure-semantics design

The intended direction is defined in [Bro Vision](../docs/VISION.md). These items are design and implementation work, not claims that the general-purpose language currently provides these capabilities.

- [ ] Implement optional requires/ensures clauses and type invariants with a pure expression subset, opt-in runtime checking, and diagnostics distinguishing runtime-checked, statically established, and unproven properties.
- [ ] Define distinct assurance evidence for declared, runtime-checked, statically established, and unproven contracts; never label runtime assertions as proofs.
- [ ] Specify owned-resource cleanup across scope exit, early return, typed failure, partial initialization, and cancellation; define destruction order and the limits of external cleanup.
- [ ] Encode resource-protocol transitions through ordinary types, traits, ownership, and consuming methods; do not add dedicated state-machine keywords to Edition 1 without a demonstrated expressiveness gap.
- [ ] Implement the standard OperationOutcome abstraction for completed, definitely-not-committed, and indeterminate external outcomes, plus OperationReconciler by stable operation identity.
- [ ] Implement explicit retry policy values/helpers for attempt limits, deadlines, backoff, and jitter; never retry arbitrary mutations implicitly and keep durable delivery scheduling host-owned.
- [ ] Implement fail-fast child-task cancellation, join-all scope exit, deterministic spawn-order aggregation of actual child failures, and cleanup semantics across scheduler/provider boundaries.
- [ ] Specify monotonic deadline propagation and its interaction with nested tasks, timeouts, retries, and blocking foreign calls.
- [ ] Extend ProgramIR contracts and conformance fixtures for resource lifecycle, cancellation, deadlines, operation uncertainty, and retry safety.
- [ ] Define optional instrumentation metadata and stable source/task/operation provenance; require safe handling of secrets and sensitive payloads.
- [ ] Define injectable clocks, random sources, schedulers, and external-service adapters for deterministic tests; keep production determinism claims bounded.
- [ ] Prototype cost diagnostics for allocations, copies, task creation, blocking, locking, and foreign calls without making zero-cost guarantees.
- [ ] Add compiler/backend/engine conformance tests proving that replacement implementations preserve the selected reliability semantics.

## Phase 2 — Language packages and isolated profiles

Related issue: [#9](https://github.com/the-mindful-dude/bro/issues/9)

- [x] Define a versioned LanguageDescriptor with identity, syntax version, semantic version, features, entry conventions, exact language dependencies, required dialect versions, and documentation.
- [x] Add host-owned dialect registration to LanguageRegistry; resolve each frontend's exact required dialect versions and carry the selected registry in immutable language profiles.
- [x] Extend LanguageFrontend with independent lexing, parsing, AST construction, and optional ProgramIR lowering hooks; LanguageProfile verifies lowered IR before exposing it. Explicit source-map interfaces remain open.
- [x] Implement deterministic language registration, selection, duplicate conflict detection, explicit replacement, exact dependency compatibility checks, and cycle detection.
- [x] Build immutable language profile snapshots so resolving one project's languages cannot mutate another project's selected frontend set.
- [ ] Define composable extension points for independently implemented language frontends (separate languages), not keyword injection into Bro Edition 1; cover AST builders, type rules, semantic passes, editor services, and lowering.
- [ ] Define deterministic extension ordering and diagnostics for independent language packages; Bro Edition 1 itself uses declaration attributes rather than arbitrary grammar contributions.
- [ ] Keep native Rust language implementations as the first extension mechanism; do not promise an unstable dynamic-library ABI.
- [ ] Place the built-in Bro language implementation in its own language package when the frontend contract is stable.
- [ ] Add a second independently implemented general-purpose language/frontend only after the proposed core grammar and ProgramIR lowering contract are coherent.

## Phase 3 — Real common IR, composition, dialects, and lowering

Related issue: [#8](https://github.com/the-mindful-dude/bro/issues/8)

- [ ] Extract the existing composition-level CompilationUnit into a dedicated composition crate without conflating it with semantic ProgramIR.
- [x] Create ir with a real, serializable, typed semantic ProgramIR owned by Bro (schema v1).
- [x] Define and implement the initial typed SSA subset: functions, primitive/named types, constants, addition, equality, direct calls, block parameters, branches, conditional branches, returns, and source spans.
- [x] Define modules, function symbols, typed SSA values and operations, explicit control-flow edges, and source provenance in the schema-1 subset.
- [x] Define function effect sets as upper bounds and verify direct-call and dialect-operation effect requirements.
- [x] Add a versioned dialect operation registry with exact operand/result contracts and typed required attributes.
- [ ] Add effect inference/polymorphism, richer dataflow semantics, and source-map preservation through transformations.
- [x] Implement a deterministic pass manager with versioned pass descriptors, dialect preflight, and verification before and after every pass.
- [x] Implement and test same-block integer/floating constant folding with schema-defined arithmetic semantics.
- [ ] Implement dialect conversion interfaces, target lowering passes, and cross-dialect compatibility checks.
- [x] Define a namespaced, versioned dialect registry with explicit dependencies and exact contract-version matching.
- [x] Define dialect-owned operation descriptors with exact operand/result types, typed required attributes, and declared effect requirements; reject unknown dialects, operations, versions, and attributes.
- [ ] Add custom dialect types, verifier hooks, and operation interfaces without allowing extensions to mutate core semantics.
- [x] Implement deterministic verification and diagnostics for IR modules, including function/block/function-wide SSA value identity, SSA use-before-definition, call signatures, branch argument types, terminators, return types, source spans, and explicit primitive equality rules.
- [ ] Implement compiler-owned target lowering and dialect conversion passes with declared source and target dialect requirements. The existing verified IR pass manager is a transformation pipeline, not this compiler stage.
- [ ] Reject unsupported semantics rather than silently dropping them.
- [ ] Define module/package imports, symbol visibility, dependency constraints, and stable identity.
- [ ] Define explicit interface schemas and versioned component contracts.
- [ ] Add canonical serialization and round-trip tests for supported IR versions.
- [ ] Preserve source provenance through parsing, IR, lowering, and generated artifacts.
- [ ] Do not claim the current composition IR is a complete universal semantic IR until implemented.

## Compiler engine interchangeability and BCEP

The intended requirement is that compiler implementations are independently installable providers. The source language and verified semantic IR remain stable while provider implementations and implementation languages may vary. See [BCEP](../docs/architecture/compiler-engine-protocol.md) and [Bro Vision](../docs/VISION.md).

- [x] Decide that compiler selection is external to .bro source and may be configured through the existing bro.toml, build/CLI override, or trusted host policy.
- [x] Decide that compiler providers are normal package dependencies pinned by the single bro.lock, not a separate plugin registry or lockfile.
- [x] Define BCEP as the standard, versioned provider contract; use Protocol Buffers/gRPC as the first normative wire binding rather than a native Rust ABI.
- [ ] Finalize and publish the BCEP .proto schema, generated bindings, protocol versioning rules, and compatibility tests.
- [ ] Implement provider descriptor discovery and exact capability negotiation for Bro editions, semantics, ProgramIR schemas, dialects, attributes, targets, ABIs, artifacts, and runtime requirements.
- [ ] Implement the host-side provider manager: install/resolve, trust decisions, launch, handshake, selection, isolation, cancellation, shutdown, and process reaping.
- [ ] Implement artifact streaming/content validation, diagnostic mapping, source provenance, and provider output validation.
- [ ] Implement at least one production BCEP compiler provider that consumes verified ProgramIR and generates real artifacts.
- [ ] Implement a second independent provider in a different implementation language and run the same protocol/semantic conformance suite against both.
- [ ] Add a project preference and explicit CLI/build override for provider selection without changing .bro source.
- [ ] Include provider version, digest, BCEP version, toolchain identity, target, IR/dialect versions, and compile options in artifact provenance and cache identity.
- [ ] Add conformance, differential, failure-injection, cancellation, and replacement tests; reject semantic loss before artifact execution.

## Phase 4 — Independent compiler infrastructure and reproducible artifacts

Related issues: [#8](https://github.com/the-mindful-dude/bro/issues/8), [#10](https://github.com/the-mindful-dude/bro/issues/10)

- [x] Define the initial compiler-backend contract that returns opaque artifacts and diagnostics without executing them.
- [ ] Extract compiler-backend contracts and registry from language into compiler without coupling it to a specific toolchain.
- [ ] Define and implement a verified-`ProgramModule` input contract between `ir` and `compiler`. The current composition backend contract still consumes `CompilationUnit` source components and is not this bridge.
- [ ] Implement deterministic compiler target-lowering stages and backend capability negotiation. Do not duplicate the verified IR transformation manager already owned by `ir`.
- [ ] Allow multiple compiler providers for one Bro edition and resolve them by explicit project/build/host policy rather than a single backend-per-language map.
- [ ] Require compiler-provider descriptors to declare BCEP/protocol versions, semantic versions, features, dialects, targets, ABIs, artifact formats, runtime requirements, and trust requirements.
- [ ] Implement real optional toolchain adapters; never present a fake backend as a production compiler.
- [ ] Define reproducible build inputs, compiler identity/version, target triple, flags, dependencies, and artifact digests.
- [ ] Add artifact caching keyed by complete, canonical build inputs.
- [ ] Define link/package contracts separately from compilation.
- [ ] Define backend-specific extension declarations and portability diagnostics.
- [ ] Add compiler conformance suites and differential tests.
- [ ] Define host-controlled canary, fallback, and rollback policies for backend replacement.

## Phase 5 — Distinct engine and host contracts

Related issues: [#7](https://github.com/the-mindful-dude/bro/issues/7), [#5](https://github.com/the-mindful-dude/bro/issues/5)

- [x] Define a replaceable engine for provider-operation plans, separate from providers.
- [ ] Keep the provider-plan engine distinct from any future ProgramEngine that interprets common IR or executes compiled artifacts.
- [ ] Create program-engine only when a complete public contract and a real implementation are ready.
- [ ] Define engine descriptors and supported plan, IR, and artifact versions.
- [ ] Define host capability and permission contracts for filesystem, network, process, secrets, and environment access.
- [x] Define cooperative per-attempt cancellation tokens, monotonic deadlines, and structured plan/step lifecycle events; the provider engine checks controls between steps after complete-plan preflight. In-flight provider calls receive a provider-owned control contract; long-running providers override execute_with_control and poll cancellation/deadlines. Legacy providers remain source-compatible, and custom engines can override the default controlled-execution adapter.
- [x] Define a host-owned move-journal persistence contract, managed move orchestration, startup recovery enumeration, and safe journal cleanup after verified source deletion.
- [x] Add an optional filesystem-journal host adapter with atomic JSON publication, cross-process locking, restart recovery, collision detection, corruption reporting, and durable removal. Database, object-store, encryption, replication, and retention policies remain host-owned.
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
- [x] Add an optional host-embeddable Xiron Executor adapter with a replaceable ExecutionEngine, versioned request envelope, stable logical-operation idempotency keys, timeout/cancellation propagation, preview/execute/status actions, and typed response failures.
- [x] Add a concrete Xiron Go SDK transport host that forwards the full gRPC execution context into the Rust adapter without losing LogicalOperationID. The host implements Handler.Initialize from adapter negotiation, uses ExecuteWithRequest, bridges request-context cancellation into CancellationToken, and rejects one-shot JSON mode for durable mutations.
- [ ] Validate the adapter against a live Xiron Executor process and durable runtime, including retry/restart behavior with a provider that persists idempotency records.
- [ ] Verify restart recovery through Xiron's durable runtime without adding a generic execution journal, scheduler, retry loop, or worker lifecycle to Bro.
- [ ] Compare against an equivalent YAML- or TypeScript-authored Assembly.
- [ ] Keep Xiron manifests, runtime types, scheduler, executor resolution, and engine internals out of Bro core.

## Phase 7 — Professional language tooling

- [ ] Define formatting and syntax-preserving rewrite contracts.
- [ ] Add symbol resolution, go-to-definition, references, and workspace symbol search.
- [ ] Add code actions and structured quick fixes.
- [ ] Add optional LSP transport as an adapter over language services.
- [ ] Add language-package documentation generation and validation.
- [ ] Document the package manager's generated bro.lock workflow and frozen CI mode; do not introduce a separate user-managed language profile or extension lockfile.

## Release gates

Bro v1 is not ready to call complete until the workspace has no circular/private cross-crate dependencies; every package has documented ownership and public contracts; CLI and editor share one authoritative grammar; composition and semantic IR are separate real implementations; verified ProgramIR transformations and a real source-to-IR lowering path exist; a real compiler consumes the verified IR; compiler and engine contracts remain separate and versioned; unsupported semantics fail explicitly; real end-to-end integrations exist; and formatting, compilation, Clippy, unit, integration, and documentation tests pass in CI.

## Xiron native Go host bridge
- [x] Add a standalone Go module pinned to the same immutable Xiron upstream commit for the Go Executor SDK and shared contracts.
- [x] Implement the SDK Handler adapter: Initialize negotiation, full ExecuteWithRequest context/resume mapping, request-scoped cancellation forwarding, suspend response conversion, Health, and graceful in-flight drain on Shutdown.
- [x] Add host-capability feature intersection, request/suspend validation, nested request-value isolation, and race-enabled Go CI.
- [ ] Implement a concrete Bridge transport between this Go host and the Rust XironExecutorSession (cgo or versioned IPC). Keep the Bridge interface stable and transport replaceable.

## Xiron Go/Rust local host transport
- [x] Add a versioned JSON-lines IPC envelope for initialize, execute, cancel, health, shutdown, and error responses.
- [x] Implement the Unix-only Rust XironIpcServer with session admission, request validation, per-request connections, cooperative cancellation control frames, and bounded graceful shutdown.
- [x] Implement Go SocketBridge for the native SDK host, including protocol/request correlation, context cancellation frames, health, shutdown, and suspend/result mapping.
- [x] Add Rust and Go transport contract tests; run Go race tests and Rust workspace checks in CI.

## Xiron host runtime bootstrap
- [x] Add a Rust process-lifetime bootstrap that composes the injected ExecutionEngine, replaceable identity strategy, capability policy, Xiron session, and Unix IPC server.
- [x] Add readiness probing, bounded graceful shutdown, serving-thread ownership, and safe handling of active/stale socket paths.
- [x] Add a Go SDK handler factory that constructs the Unix SocketBridge with matching cancellation configuration.
- [x] Add end-to-end Go SDK to Rust host process tests in CI (separate host processes, real Unix socket, initialize/execute/health/shutdown).

## Xiron IPC operational hardening
- [x] Bound JSON-lines frame reads before allocation and reject oversized Go requests before writing.
- [x] Bound Go response decoding and honor request deadlines/cancellation even when cancellation is not negotiated.
- [x] Refuse to unlink an active Unix socket; only remove stale socket nodes and preserve non-socket paths.
- [x] Add real Unix-socket runtime bootstrap, readiness, shutdown, active-socket protection, and frame-limit tests.

## Xiron cross-language process integration
- [x] Add a standalone Rust IPC host fixture using an injected test ExecutionEngine.
- [x] Exercise the Go SDK host factory against the Rust fixture as a separate process over a real Unix socket.
- [x] Verify initialize/feature negotiation, health, mutating execution/idempotency-key propagation, graceful shutdown, and process exit.

## Supervised Go/Rust production process lifecycle
- [x] Add a Go process supervisor that starts the configured Rust IPC host and waits for its Unix socket readiness.
- [x] Compose the supervisor with the native Xiron SDK handler so graceful SDK shutdown drains the bridge and waits for the Rust process to exit.
- [x] Expose explicit child termination for abnormal SDK-host exits; keep provider/engine configuration in the supplied Rust command.
- [x] Test socket readiness, early process exit, startup cancellation, bounded waits, and child reaping.

## Production Xiron host composition
- [x] Add an injectable host builder that composes registered resource providers into ProviderExecutionEngine or accepts a custom ExecutionEngine.
- [x] Reject missing/ambiguous engine configuration and duplicate provider identities before opening the IPC socket.
- [x] Keep provider selection host-owned; do not install a filesystem backend or persistence by default.
- [x] Upgrade cross-language process test to execute a real MemoryProvider mutation and reconcile its committed idempotency status.
- [x] Harden the native Go host lifecycle with single-flight initialization/shutdown, retryable timed-out drains, and configurable execution admission limits; verify overload rejection occurs before bridge dispatch.

## Runnable Xiron SDK worker composition
- [x] Add a deployable Go executable that serves the pinned native Xiron SDK contract and supervises the Rust Bro IPC host.
- [x] Separate Xiron's SDK gRPC socket/readiness environment from Bro's Go-to-Rust IPC socket.
- [x] Expose deployment configuration for Rust arguments, startup timeout, concurrency admission, cancellation, and suspend negotiation.
- [x] Validate deployment configuration and build the executable in CI.
- [x] Add a full process-level SDK gRPC client test covering initialize, execute, health, provider operation-status reconciliation, and graceful shutdown against the composed worker. CI also verifies the worker and supervised Rust process exit.

### Native Xiron gRPC worker process verification

- [x] Start the production `bro-xiron-host` executable as a separate process with its supervised Rust host.
- [x] Drive Initialize, feature negotiation, Health, real provider Create, committed operation-status reconciliation, and Shutdown through the pinned Xiron protobuf gRPC client.
- [x] Verify graceful exit of both the SDK worker and supervised Rust child in CI.

### Xiron worker signal lifecycle

- [x] Handle SIGTERM and interrupt in the production Go worker without bypassing the SDK lifecycle.
- [x] Route operating-system termination through the SDK gRPC Shutdown RPC so active executions drain, the Rust IPC session shuts down, and the SDK gRPC server stops gracefully.
- [x] Add a configurable bounded shutdown timeout and forceful child termination/reaping fallback when graceful shutdown fails.
- [x] Add process-level SIGTERM integration coverage and verify graceful exit of both worker and Rust child in CI.

- [x] Exercise SIGTERM against the production Go worker after native gRPC initialization; assert clean worker exit and removal of the Rust IPC socket.

- [x] Corrected the process fixture launch contract: pass its required Rust IPC socket positional argument through `BRO_XIRON_RUST_ARGS`, matching the fixture's production-style host invocation.

### Xiron worker readiness lifecycle

- [x] Remove stale SDK readiness markers before Rust/Go startup so supervisors cannot mistake a previous worker generation for a ready process.
- [x] Remove the readiness marker on every worker exit path.
- [x] Extend deployment configuration tests and the native process test to seed a stale marker and assert the SDK publishes a fresh empty marker.

- [x] Normalize nil Xiron Initialize metadata to an empty object at the Go/Rust IPC boundary; protobuf permits omitted metadata while the Rust typed request requires a map. Add transport regression coverage.

### Xiron operational observability

- [x] Add a replaceable host-owned lifecycle event sink for initialization, execution outcomes, durations, health checks, and shutdown.
- [x] Propagate Xiron execution, correlation, logical-operation, and attempt identifiers without recording request payloads.
- [x] Add a lock-consistent runtime snapshot for readiness, draining/stopped state, active capacity, accepted/completed/failed/rejected counters, and last error.
- [x] Isolate observer panics so telemetry cannot break execution or shutdown.
- [x] Add snapshot/event, observer isolation, and admission counter tests; document the host API.

- [x] Move lifecycle telemetry to a bounded asynchronous dispatcher so slow observability sinks cannot block execution; count dropped events under backpressure and drain within shutdown context.
- [x] Test queue saturation, non-blocking execution, shutdown draining, and invalid telemetry buffer configuration.

- [x] Add a concurrency-safe JSON-lines event sink and wire it into the production Go worker on stderr; make event buffer capacity configurable with `BRO_XIRON_EVENT_BUFFER` and validate its value.
- [x] Test structured event serialization, correlation fields, duration units, and writer error reporting.

### Xiron execution diagnostics

- [x] Decode and validate Bro's versioned typed execution-failure metadata at the Go host boundary.
- [x] Retain failure kind, retry disposition, provider/step identity, completed-step count, message, and cause in execution lifecycle events.
- [x] Add bounded, configurable in-memory event history with defensive-copy inspection by execution ID and recent-event limit.
- [x] Test failure metadata validation, inspection isolation, history eviction, and configuration bounds.
- [x] Add read-only recovery inspection over persisted move journals and provider operation status; distinguish safe retry, provider-confirmed commit, in-progress, blocked, invalid, and destination-mismatch states. Gate recovery replay on destination verification and the original idempotency contract; never replay in-progress/blocked work, and remove committed journals without repeating deletion. Process-local event history remains diagnostic only.

- [x] Expose `Handler.InspectOperation` for read-only provider status reconciliation using the original Xiron logical-operation and resume-delivery identity; validate status envelopes and preserve `unknown` semantics without replaying mutations.
- [x] Test status inspection dispatch, resume identity preservation, unknown status, malformed status, and invalid step indices.

- [x] Test read-only inspection, in-progress suppression, provider-confirmed committed deletion without replay, and destination mismatch blocking recovery.

- [x] Add host-facing MoveRecoveryService with read-only single/all inspection, explicitly scoped single-operation recovery, and aggregate batch recovery reports while retaining the compatibility recovery function.
- [x] Verify that targeted recovery leaves unrelated journals untouched and that aggregate counts match per-operation outcomes.

- [x] Add monotonic revisions and atomic compare-and-swap replacement/removal to the host-owned move journal contract; reject stale cleanup and immutable identity changes.
- [x] Implement revision-aware compare-and-swap in the in-memory and filesystem journal stores, including cross-process single-winner tests.
- [x] Verify filesystem journal compare-and-swap exclusion across independent operating-system processes, not only concurrent threads.
- [x] Make recovery cleanup conditional on the exact journal revision inspected, preventing stale recovery decisions from deleting newer journal state.

- [x] Preserve source compatibility for third-party MoveJournalStore implementations with a fail-closed default CAS method; stores without atomic CAS cannot silently use a racy fallback.
- [x] Enforce revision-zero initialization for new journal records in the in-memory and filesystem stores.

- [x] Add a concurrent recovery test proving two hosts using the same inspected journal snapshot cannot both remove the record; verify only one completion is reported and the journal is removed once.

- [x] Publish a reusable MoveJournalStore conformance harness covering persistence lifecycle, idempotent creation, collision rejection, revision CAS, immutable identity, and conditional removal; execute it against both built-in stores.

- [x] Add an explicit filesystem journal schema gate and typed diagnostics for malformed JSON, unsupported versions, identity mismatch, and invalid records; preserve unrecognized records for forward compatibility.

- [x] Add subprocess crash injection at temporary-file synchronization and post-rename publication boundaries; verify restart visibility and that uncommitted temporary records are not enumerated.

- [x] Add an explicit consecutive schema migration registry, migrate legacy unversioned journal records from schema zero to one, preserve and synchronize exact original bytes before atomic publication, and reject future-version downgrade attempts.

- [x] Exercise migration interruption after backup durability and after migrated-record rename; verify restart selects the original or migrated record while preserving the original backup.

- [x] Add a store-wide batch migration operation with per-record success/current/failure reporting; continue migrating independent records when one record is corrupt or unsupported.

### Filesystem journal maintenance

- [x] Add read-only record inspection and verification with explicit current, migratable, unsupported, malformed, and invalid classifications.
- [x] Add migration previews that dry-run registered transformations and report blocked records without writing.
- [x] Enumerate versioned backups with operation identity, schema, size, and modification metadata.
- [x] Restore a selected backup atomically while preserving the previous active bytes as a separate safety copy.
- [x] Add conservative backup retention with minimum-age grace, a mandatory retained backup, active-record verification, and directory synchronization.
- [x] Test read-only inspection, preview behavior, backup enumeration, restore-and-remigrate roundtrip, and retention refusal for unverified active records.

### Storage-neutral journal maintenance integration

- [x] Define execution-owned inspection, migration preview, backup inventory, restore, and retention result contracts with opaque adapter locators.
- [x] Add optional `MoveJournalMaintenance` capability with fail-closed defaults for stores that do not implement maintenance.
- [x] Add `MoveJournalMaintenanceService` host facade over an injected maintenance-capable store.
- [x] Implement the capability for `FilesystemMoveJournalStore` without leaking `PathBuf` into execution contracts.
- [x] Test facade dispatch across inspect, verify, migration preview, backup inventory, restore, and retention; verify unsupported stores fail closed.

- [x] Expose single-record and batch schema migration through the host maintenance facade with storage-neutral reports.
- [x] Test facade migration outcomes for migrated, already-current, and corrupt records while confirming corrupt input is preserved.

- [x] Add versioned maintenance capability discovery and advertise supported filesystem-journal operations.
- [x] Make single-record migration idempotent for already-current journals while preserving missing/invalid-record errors.
- [x] Test full capability advertisement, no-op migration, and empty capabilities for stores without maintenance support.

- [x] Add operation-scoped journal inspection, current-schema verification, and migration preview methods to the host maintenance service.
- [x] Test valid lookup, missing operation, non-current verification rejection, and targeted migration preview.

- [x] Add a host-injected, storage-neutral journal maintenance event sink with per-operation success/failure details, elapsed time, and batch migration/backup-retention counters; isolate observer panics and test observer failure cannot alter maintenance results.

- [x] Classify batch maintenance events as partial when records are blocked or fail; distinguish completed, unchanged, failed, and blocked counters.

- [x] Add bounded process-local operation audit history to the maintenance facade, queryable by operation ID without requiring an external sink; retain the injected sink as the host's durable audit integration point.
- [x] Integrate the existing move recovery service into the maintenance facade with read-only single/all inspection and targeted/batch recovery, reusing provider reconciliation and journal cleanup semantics.

## Maintenance contract hardening

- [x] Restore journal backups by the exact opaque backup identifier returned from backup inventory, scoped to the operation ID; do not select a snapshot by schema version alone.

### Multi-host recovery coordination

- [x] Define a storage-neutral recovery lease contract with operation-scoped ownership, expiry, renewal, release, and monotonically increasing fencing tokens.
- [x] Add an in-memory lease implementation for deterministic tests and ephemeral hosts.
- [x] Implement durable filesystem lease records using cross-process locking, atomic publication, and directory synchronization.
- [x] Integrate claimed recovery into MoveRecoveryService with explicit Missing/Busy/Recovered outcomes and release handling.
- [x] Test lease expiry, renewal, stale-owner rejection, token monotonicity after release, and concurrent acquisition across independent filesystem store instances.
- [x] Add provider capability negotiation and validated fencing-token propagation to claimed source deletion; reject unsupported providers before mutation and enforce monotonic generations in the reference MemoryProvider. Persistent providers must implement atomic durable fencing at their own mutation boundary before relying on multi-host recovery.

- [x] Add reusable provider fencing conformance checks covering initial execution, successor-generation replay, and stale-generation rejection; execute them against MemoryProvider.
- [ ] Add a durable production provider that atomically persists fencing generations with resource mutations; the current MemoryProvider reference implementation is process-local.

### Provider restart-boundary conformance

- [x] Add a reusable provider restart conformance harness that reconstructs the provider against the same backend between initial mutation and reconciliation.
- [x] Require committed operation status and original output to survive reconstruction; require successor-generation replay and stale-generation rejection after restart.
- [x] Add a regression test proving the process-local MemoryProvider correctly fails this durability gate rather than being mistaken for a persistent implementation.
- [ ] Implement and run the suite against a production provider whose resource mutation, idempotency result, and fencing generation are committed atomically.

### Explicit provider guarantee durability

- [x] Distinguish process-local from restart-safe idempotency and fencing declarations in ProviderCapabilities.
- [x] Add explicit durable builders that require atomic coupling between provider mutation and persisted idempotency/fencing state.
- [x] Keep older serialized capability records backward-compatible and classify omitted durability metadata as process-local.
- [x] Require restart-boundary conformance to see explicit restart-safe declarations before performing mutations.
- [x] Test process-local vs restart-safe classification and legacy serialization behavior.

### Persistent SQLite provider

- [x] Add an optional SQLite provider implementation without introducing a SQLite dependency into provider-neutral core crates.
- [x] Persist resource descriptors and opaque payload bytes.
- [x] Commit resource mutations, idempotency results, and fencing generations within one SQLite transaction.
- [x] Configure WAL mode and full synchronous commits; serialize writers across independent provider connections.
- [x] Implement Discover, Read, Create, Copy, Move, Delete, Write, and operation-status reconciliation.
- [x] Pass the restart-boundary conformance harness against a reopened database.
- [x] Add integration coverage for concurrent duplicate requests, stale fencing after failed mutation, payload persistence, and full resource lifecycle.
- [x] Add crash-process injection at SQLite transaction commit boundaries and verify recovery behavior under forced process termination.

### SQLite provider crash and host integration

- [x] Add subprocess crash injection immediately before and after the SQLite commit boundary.
- [x] Verify pre-commit abort leaves no resource, idempotency outcome, or fencing update visible after reopening.
- [x] Verify post-commit abort preserves both the mutation and its idempotency outcome after reopening.
- [x] Expose `SqliteProvider::open_engine` for direct injection into Bro hosts and Xiron executor hosts.
- [x] Document programmatic usage and clarify that CLI provider selection is not implicitly enabled.
- [ ] Add an explicit CLI host configuration mechanism for selecting persistent providers without hard-coding backend behavior into language semantics.

### Configuration-driven CLI provider selection

- [x] Add an application host factory that selects the filesystem or SQLite provider from typed Bro configuration.
- [x] Keep filesystem as the default and reject unknown backend identifiers.
- [x] Configure the SQLite database path independently of the current working directory, resolving relative paths against the selected CLI working directory.
- [x] Route standalone commands and pipeline execution through the configured host factory.
- [x] Add CLI-level integration tests that create resources through the configured SQLite backend using the validated language invocation path, reopen the database, and discover the persisted resource.
- [x] Align SQLite copy/move destination and text-write payload handling with generic CLI requests; reject non-permanent CLI deletion until a non-filesystem recovery journal is configured.
- [x] Canonicalize SQLite resource identity in its host-owned binding so relative Create, Read, Write, Copy, Move, and Delete locators resolve to the same persistent identity.
- [x] Exercise the SQLite CLI create/write/copy/move/read/permanent-delete lifecycle end to end, including payload preservation and no implicit filesystem fallback.
- [x] Align SQLite Create with the provider-neutral CLI contract: accept multiple opaque `targets` and optional provider-defined `kind`, while retaining the host-level descriptor form.
- [x] Document the configuration commands and current SQLite operation boundary.
- [ ] Add host-level journal and recovery configuration for non-filesystem providers; filesystem `recover`/`restore` must not be presented as generic provider recovery.


## Phase 3A — BCEP host contracts and shipped default compiler

Related architecture: [Bro Compiler Engine Protocol](../docs/architecture/compiler-engine-protocol.md). The default compiler is a first-party provider, not a special compiler path. It must pass through the same host contract and conformance requirements as external providers.

- [x] Add `compiler-engine` with versioned protocol models, provider descriptors, explicit target/ABI/artifact contracts, compile request/response types, structured diagnostics, deterministic registration, and preflight for IR schema, target, and required capabilities.
- [x] Validate ProgramIR before provider invocation; validate provider response identity, artifact target, and SHA-256 content digest at the host boundary.
- [x] Add `compiler-default` as a separately owned first-party provider implementing the same `CompilerEngine` adapter contract as third-party native providers.
- [x] Lower the supported verified ProgramIR core operations and control-flow terminators into the versioned `bro-bytecode-v1` portable artifact; reject unsupported dialect operations explicitly.
- [x] Add the initial normative BCEP protobuf service schema for Describe, streaming Compile, Cancel, and Health.
- [x] Expose both compiler crates through the platform facade and include them in workspace/default builds.
- [x] Add provider contract, selection, capability rejection, invalid IR, artifact digest, and default-provider conformance tests.
- [x] Generate Rust protobuf bindings from the normative schema at build time with vendored protoc and pinned tonic-build/prost dependencies; no generated source is committed.
- [ ] Generate and check in Go and other cross-language bindings; pin generator/tool versions and add schema compatibility checks.
- [x] Implement the BCEP v1 gRPC service adapter over the deterministic provider registry, including descriptor negotiation, verified ProgramIR decoding, capability preflight, diagnostic/artifact streaming, and terminal compile status.
- [x] Add a standalone compiler-host process for the shipped default provider; restrict unauthenticated listeners to loopback and provide graceful signal shutdown with a bounded deadline.
- [x] Add a real gRPC roundtrip integration test covering Describe, Health, Compile artifact streaming, terminal status, and explicit unsupported cancellation.
- [x] Add `RemoteCompilerEngine`, a registry-compatible gRPC client adapter with descriptor handshake, protocol compatibility checks, Health readiness checks, absolute request deadlines, bounded artifact/event transfer, terminal-event and identity validation, and structured diagnostic preservation.
- [x] Exercise the remote adapter against a live TCP service for both successful artifact compilation and structured target-preflight failure.
- [x] Implement the supervised external-provider process manager library: executable launch with explicit args/environment, Describe+Health startup handshake, startup deadlines, child ownership/reaping, kill-on-drop safety, health monitoring, bounded exponential restart policy, and a stable registry-facing provider handle that is rebound after restart. Health RPC failures, timeouts, and not-ready responses now trigger the same bounded recovery path as process exit.
- [x] Add a real child-process integration test covering launch, descriptor/Health readiness, ordinary registry registration, restart without re-registration, monitor-driven recovery of a stopped process, and bounded shutdown.
- [x] Make the standalone host fail immediately when its gRPC server task exits unexpectedly instead of waiting indefinitely for an OS signal; strengthen the transport test to require Finished as the final event, and add a real child-process test proving the standalone host exits promptly when its listener cannot bind.
- [x] Implement authenticated remote transport and provider identity trust policy for non-loopback BCEP endpoints.
- [ ] Enforce OS/container sandboxing and resource isolation for untrusted compiler providers.
- [x] Propagate cooperative cancellation through registry, remote client, gRPC service, and supervised provider handles.
- [ ] Implement package-based provider installation, integrity pinning, explicit selection and lockfile integration.
- [ ] Add a second compiler provider implemented in a different language and run the same cross-language conformance suite.
- [ ] Implement a ProgramEngine for `bro-bytecode-v1`; keep execution separate from compiler-provider selection.
- [ ] Connect a general-purpose Bro frontend to verified ProgramIR and prove source-to-artifact-to-execution behavior.
- [ ] Add differential tests comparing the default provider with an independent provider/reference implementation across the supported IR subset.


- [x] Enforce HTTPS certificate verification for remote BCEP clients; support custom trust anchors, server-name verification, optional mutual-TLS client identity, and loopback-only plaintext policy.
- [x] Require mutual TLS before the standalone compiler host binds a non-loopback address; carry remote trust configuration through supervised provider restarts.
- [x] Require an explicit provider-ID allowlist for remote endpoints; support exact provider-version and negotiated-descriptor SHA-256 pins.
- [x] Add end-to-end TLS interoperability tests with runtime-generated CA/server/client certificates; verify real mTLS BCEP negotiation and compilation, and reject wrong CA, hostname mismatch, and missing client identity.
- [ ] Add certificate rotation/revocation policy and workload-identity integration for production provider fleets.

## BCEP cooperative cancellation

- [x] Add a request-scoped, monotonic cancellation context to the compiler-engine contract.
- [x] Add a backward-compatible provider hook for cooperative cancellation checkpoints.
- [x] Track active BCEP compile requests and bounded completion history; implement accepted/already-completed/unknown outcomes and reject recent request-ID reuse.
- [x] Propagate caller cancellation through the remote client and exercise it against a live BCEP service.
- [ ] Add independent-provider cancellation conformance tests and transport disconnect/deadline failure coverage.


## Supervised compiler health-failure recovery — 31 December 2026

- [x] Treat provider Health RPC transport failures, Health timeouts, and explicit not-ready responses as recoverable failures handled by the existing bounded restart/backoff policy.
- [x] Keep host-internal, trust, and configuration failures non-recoverable so invalid policy does not create futile process restart loops.
- [x] Add classification tests for recoverable provider/process failures and representative non-recoverable errors.
- [x] Add a real child-process integration test where the provider's gRPC listener becomes unavailable while the child remains alive; verify the supervisor replaces it, restores Health readiness, and increments the restart count.
- [x] Align compiler-host and BCEP architecture documentation with the implemented mTLS, cancellation, full-descriptor restart invariants, and health-recovery behavior.

Full CI passed on implementation head `11ce358e327de2ea9b06922bb0e3e8b7a7a5b0fb`: [run #53025462188](https://github.com/the-mindful-dude/bro/actions/runs/53025462188). Workspace check, Clippy with warnings denied, all workspace tests (including live unhealthy-process recovery), documentation tests, Xiron Go host build/race tests/vet, and shell syntax checks passed.


## Compiler provider process containment — 31 December 2026

- [x] Add an explicit, reusable `ProcessResourceLimits` policy to `ProviderProcessSpec` for CPU time, virtual address space, per-file size, open descriptors, and Linux process count.
- [x] Apply hard and soft kernel rlimits in the child pre-exec phase; reject zero limits and fail startup if the host cannot apply a requested limit.
- [x] Place Unix providers in a dedicated session/process group and terminate the complete group on restart/shutdown or unexpected parent exit so provider-spawned descendants are not orphaned.
- [x] Clear inherited host environment by default; pass only explicitly configured variables unless a host deliberately opts into inheritance.
- [x] Add regression coverage for resource ceilings observed inside the launched provider and for descendant termination.
- [x] Add opt-in Linux Landlock filesystem confinement with a dedicated provider workspace, an explicit runtime read allowlist, and write access restricted to the workspace.
- [x] Fail provider startup when the requested Landlock policy is unsupported, the workspace is invalid, or the kernel rejects ruleset installation.
- [x] Add process-level integration coverage proving workspace writes succeed, writes outside the workspace are denied, and unlisted host files cannot be read.
- [x] Add opt-in delegated Linux cgroup v2 budgets for aggregate memory, CPU quota, and process/thread count; attach before exec, disable swap under memory caps, enable group OOM handling, and kill the cgroup during restart/shutdown.
- [x] Add opt-in Linux network namespace isolation with fail-closed startup; the current mode is network-deny only and does not provide endpoint allowlisting.
- [x] Add opt-in Linux UID/GID dropping and supplementary-group clearing before provider execution; capability bounding and a user-namespace boundary remain outstanding.
- [ ] Add syscall filtering, mount/user/PID namespace isolation or a supported sandbox-runtime adapter, and end-to-end escape tests before treating third-party providers as fully sandboxed.
- [ ] Add certificate rotation/revocation and workload identity integration.

Landlock is opt-in and enforces filesystem access only. Network-namespace isolation and UID/GID dropping are now separate opt-in provider policies; neither turns the current controls into a complete sandbox. Syscall filtering, mount/user/PID namespaces or an equivalent supported runtime, endpoint policy, capability bounding, and broader escape/cleanup validation remain outstanding for untrusted provider execution; see [issue #16](https://github.com/the-mindful-dude/bro/issues/16).

CI passed on the implementation tree at commit `1d1350d8d31fdd8e39e27988ddc7df18047599dd`: [run #53027392655](https://github.com/the-mindful-dude/bro/actions/runs/53027392655). Workspace check, Clippy with warnings denied, all workspace tests (including process-group termination and kernel-limit/environment isolation), documentation tests, Xiron Go build/race tests/vet, and shell checks passed.


Landlock implementation validation passed on code head `c483766fe1c5538d6ae53acfdabe69426d8d9d83`: [GitHub Actions run #53172713871](https://github.com/the-mindful-dude/bro/actions/runs/53172713871). Workspace check, Clippy with warnings denied, all workspace tests (including Landlock filesystem denial and supervised provider restart coverage), documentation tests, Xiron Go build/race tests/vet, and shell checks passed.


The runtime read-allowlist extension passed full CI on code head `c8cd187b44a0df51838b59759ff758d4bff05950`: [GitHub Actions run #53173191537](https://github.com/the-mindful-dude/bro/actions/runs/53173191537). Workspace check, Clippy with warnings denied, all workspace tests (including allowlisted runtime access, denied host-secret reads, denied writes outside the workspace, and supervised provider restart), documentation tests, Xiron Go build/race tests/vet, and shell checks passed.


## Provider aggregate resource enforcement — 1 January 2027

- [x] Add `CgroupV2Limits` as a host-owned, optional Linux resource policy, separate from compiler-provider implementation details.
- [x] Probe the delegated cgroup v2 parent and require every requested controller to be both available and enabled before creating a provider cgroup.
- [x] Configure aggregate `memory.max`, disable swap with `memory.swap.max=0`, enable group OOM behavior, configure `cpu.max`, and configure `pids.max` before launch.
- [x] Attach the child to its cgroup in the pre-exec phase, before provider code runs; descendants inherit the same limits.
- [x] Kill provider cgroups on restart, shutdown, unexpected parent exit, and supervisor drop; normal async lifecycle paths wait for `cgroup.events` to report `populated 0` before removing the cgroup directory.
- [x] Add validation tests, non-cgroup-parent rejection, a pre-exec membership test, and an optional live kernel test gated by `BRO_TEST_CGROUP_V2_PARENT`.
- [ ] Run the live kernel-backed resource-exhaustion test on a CI runner with delegated cgroup v2 controllers; ordinary GitHub-hosted CI validates policy construction and pre-exec membership but does not claim kernel budget enforcement.

Full CI passed on code head `0318700d6ef7c820a8c79710d4df8fc0cf078ad0`: [run #53174865494](https://github.com/the-mindful-dude/bro/actions/runs/53174865494). Workspace check, Clippy with warnings denied, all workspace tests, documentation tests, Xiron Go build/race tests/vet, and shell checks passed.


## Provider execution identity isolation (1 January 2027)

- [x] Add an opt-in host-owned Linux execution identity policy for supervised BCEP providers; reject root UID/GID and fail closed when the supervisor lacks the privileges required for the requested transition.
- [x] Clear supplementary groups before applying the configured primary GID/UID; perform the transition in the child pre-exec hook before provider code executes.
- [x] Validate Landlock workspace ownership against the selected provider UID when both policies are enabled.
- [x] Add tests for root-identity rejection and a real child UID transition on privileged Linux CI runners.
- [x] Add network-namespace isolation as a separate opt-in policy; see the Linux provider network isolation section below.
- [ ] Add mount/user/PID namespaces or a supported sandbox-runtime adapter, syscall filtering, capability bounding, and end-to-end privilege-boundary escape tests; identity dropping alone is not a complete sandbox.


## Linux provider workspace quotas (1 January 2027)

- [x] Add `ProviderIsolationPolicy::landlock_tmpfs(workspace, max_bytes, max_files)`.
- [x] Require the configured workspace to be the exact root of a dedicated tmpfs mount with `rw,nosuid,nodev,noexec`.
- [x] Verify tmpfs filesystem type, total byte capacity, inode ceiling, owner, and private directory permissions before provider launch.
- [x] Fail closed for missing mounts, ordinary directories, zero limits, oversized capacity, or excessive inode ceilings.
- [x] Reuse Landlock to confine provider writes to the quota-enforced workspace.
- [ ] Provision tmpfs mounts automatically through a privileged, separately configured host adapter; current policy validates host-provisioned mounts.
- [ ] Add per-invocation workspace lifecycle and cleanup.
- [ ] Exercise byte and inode exhaustion on a privileged CI runner with dedicated tmpfs mounts.

## Linux provider syscall and capability containment (1 January 2027)

- [x] Add an opt-in Linux seccomp denylist profile for x86_64 and aarch64 provider processes.
- [x] Deny selected high-risk mount/namespace, tracing, module, keyring, BPF/perf, userfaultfd, and io_uring syscalls with EPERM; kill on syscall-architecture mismatch.
- [x] Inspect clone(2) flags and reject namespace-creating clones while retaining ordinary thread creation; return ENOSYS for clone3 so runtimes can use the checked fallback.
- [x] Add process-level tests proving ptrace and namespace-creating clone flags are denied, clone3 receives the ENOSYS fallback response, and ordinary thread creation remains available.
- [x] Add an opt-in capability bounding-set reduction policy that clears ambient capabilities and drops every supported capability before optional UID/GID dropping.
- [x] Preflight CAP_SETPCAP and kernel capability range; fail before provider launch when the supervisor cannot enforce the requested policy.
- [x] Add a process-level test verifying an empty child capability bounding set on privileged Linux runners.
- [ ] Add an architecture-specific, auditable syscall allowlist profile for minimal provider workloads; the current denylist is defense in depth and does not constrain every syscall.
- [ ] Add capability tests for already-effective and permitted sets after exec under each supported identity transition.
- [ ] Validate policies against representative compiler providers and document required syscall/capability exceptions without weakening defaults.

## Linux provider network isolation (1 January 2027)

- [x] Add an opt-in host-owned Linux network namespace policy for supervised BCEP compiler providers.
- [x] Enter the fresh network namespace in child pre-exec before provider code and before optional UID/GID dropping.
- [x] Fail closed when network namespace creation is unavailable or denied; never launch the provider with host networking when strict isolation is requested.
- [x] Add policy validation and a process-level namespace identity test that verifies a distinct network namespace when the runner permits it.
- [x] Add Landlock ABI v4+ TCP bind/connect port allowlists as a separate policy, with deny-by-default behavior for unlisted TCP ports.
- [x] Reject port zero and reject startup when the required Landlock ABI is unavailable.
- [x] Add a process-level test proving explicitly allowed TCP connect and bind ports work while unlisted connect and bind ports are denied.
- [ ] Add destination-IP-aware policy and controlled network attachment for providers requiring a narrow endpoint set; current Landlock rules constrain TCP ports only, not destination IPs, UDP, or raw sockets.
- [ ] Add tests for outbound network denial under namespace isolation and configured endpoint connectivity once an IP-aware adapter is implemented.

## General-purpose isolated execution — design and implementation

This work is separate from compiler-provider process containment tracked in [issue #16](https://github.com/the-mindful-dude/bro/issues/16). Bro's current compiler-host sandbox policies do not execute or isolate arbitrary general-purpose functions. The new contract belongs to the future ProgramEngine and must not be retrofitted into the resource-plan ExecutionEngine.

- [x] Define and implement the v1 host-owned isolation-provider contract in the standalone `isolation` crate: versioned descriptors, platform/profile/guarantee negotiation, serialized payload envelopes, input/output budget enforcement, session lifecycle with idempotent termination and drop cleanup, fail-closed preflight, and weaker-attestation cleanup. Concrete provider implementations and full conformance remain open.
- [ ] Define the reserved core attribute candidate `@bro::isolate(profile = "...")` as a minimum host-configured isolation requirement; settle target kinds and exact syntax through frontend prototypes before freezing the grammar.
- [ ] Keep isolation profiles, language effects/capabilities, quantitative resource budgets, and backend/provider selection as independent contracts.
- [x] Implement host-configured, versioned profile resolution in `HostIsolationPolicy`: source profile requests are minimums, the host default cannot be weakened, selected guarantees must preserve both default and requested guarantees, provider selection remains host-owned, and resource budgets are sourced exclusively from host policy. Unknown or unsatisfiable profiles fail closed.
- [ ] Define the first execution boundary for explicit asynchronous functions/task units; require versioned serializable inputs/outputs and reject borrowed references, stack addresses, implicit shared state, and unsupported captures across the boundary.
- [ ] Define capability transfer/attenuation, typed failure mapping, cancellation/deadline propagation, child-task joining, resource-budget inheritance, cleanup, and nested isolation semantics.
- [ ] Implement the isolation contract in the separate ProgramEngine after verified general-purpose ProgramIR and artifact execution exist; do not extend provider-plan ExecutionEngine to run programs.
- [x] Add a first-party Linux native process provider with Landlock filesystem confinement, bounded stdio, CPU/address-space/wall-clock limits, process-group cleanup, and a narrow seccomp guard against process-group escape.
- [x] Add opt-in dedicated non-root UID/GID execution with capability preflight, supplementary-group clearing, ambient/bounding/effective/permitted/inheritable capability reduction, private workspace ownership, and conditional `NonRootIdentity` guarantee negotiation.
- [ ] Add user/mount/PID namespaces or a supported sandbox-runtime adapter, per-invocation tmpfs byte/inode workspace quotas, network isolation, and adversarial escape tests before treating this as a hostile-code boundary; cgroup v2 aggregate memory, task, and optional CPU-bandwidth controls are now implemented.
- [ ] Add optional WASM and OCI-runtime adapters; keep Docker/Podman and other runtime integrations replaceable and do not embed a mandatory container daemon or implement an OCI engine in Bro core.
- [ ] Define a microVM/remote isolation provider seam for deployments requiring stronger boundaries than local process/container isolation.
- [ ] Add adversarial boundary, resource-exhaustion, cancellation, cleanup, serialization, and cross-provider conformance tests.
- [ ] Define the Xiron adapter seam so Xiron can orchestrate isolated workloads without owning Bro isolation semantics or becoming a mandatory runtime dependency.

See [Execution Engines and Host Capabilities](../docs/architecture/execution-engines.md), [language specification §8.4](../docs/language-specification.md#84-isolated-execution-boundaries), and [issue #17](https://github.com/the-mindful-dude/bro/issues/17).


## Native provider aggregate resource enforcement

- [x] Add an optional host-configured delegated cgroup v2 parent to the native provider; validate the cgroup v2 filesystem and required controller availability without changing host delegation.
- [x] Create a dedicated cgroup per invocation and configure aggregate `memory.max`, `memory.swap.max=0`, and `memory.oom.group=1`.
- [x] Apply request process/thread ceilings through aggregate `pids.max` when the pids controller is delegated; reject unsupported controller requests before worker launch.
- [x] Join the cgroup through a pre-opened `cgroup.procs` descriptor in the child pre-exec phase, before executing the worker.
- [x] Kill the complete invocation cgroup and wait for `cgroup.events` to report `populated 0` before removing it; fail closed if cgroup controls or cleanup are unavailable.
- [x] Add ordinary-directory rejection, pre-exec membership tests, and an opt-in live delegated-cgroup integration test using `BRO_TEST_NATIVE_CGROUP_V2_PARENT`.
- [ ] Run the live native-provider cgroup integration test on a CI runner with delegated memory and pids controllers; standard CI validates cgroup setup and membership primitives but may not expose a delegated parent.
- [x] Add an optional host-configured cgroup v2 `cpu.max` quota/period ceiling for the complete invocation process tree; retain CPU-time rlimits as a separate cumulative per-process limit and fail closed when the CPU controller is not delegated.
- [x] Add per-invocation tmpfs workspaces with kernel-enforced `size` and `nr_inodes` ceilings inside private mount namespaces; apply Landlock to the mounted filesystem and preserve worker UID/GID ownership.
- [x] Reject zero quotas and configurations that request tmpfs without a private mount namespace.
- [x] Add opt-in kernel-backed byte/inode exhaustion coverage (`BRO_TEST_TMPFS=1`) and namespace identity coverage (`BRO_TEST_MOUNT_NAMESPACE=1`).
- [ ] Run mount namespace and tmpfs exhaustion integration tests on a privileged CI runner with `CAP_SYS_ADMIN`.


## Native provider network-deny isolation

- [x] Add an opt-in per-worker Linux network namespace policy to the native provider.
- [x] Enter the namespace in the child pre-exec phase before worker code; fail closed if the kernel or supervisor denies namespace creation.
- [x] Advertise isolated versus inherited network mode in the provider feature descriptor.
- [x] Document that this mode provides network denial only, without veth attachment, endpoint allowlisting, DNS, or controlled egress.
- [x] Add an opt-in kernel integration test that compares worker and supervisor network namespace identities (`BRO_TEST_NETWORK_NAMESPACE=1`).
- [ ] Add a host-managed network attachment/endpoint policy adapter for workloads that require narrowly scoped network access; do not weaken network-deny mode to emulate allowlisting.
- [ ] Run namespace integration tests on a privileged CI runner that permits `CLONE_NEWNET`.


## Native provider PID namespace isolation

- [x] Add opt-in per-worker Linux PID namespace creation before exec, including the required post-unshare fork so the exec'd worker actually enters the new PID namespace as PID 1.
- [x] Preserve host-side process supervision and process-group termination using the host PID.
- [x] Advertise isolated versus inherited PID namespace mode in provider metadata.
- [x] Add an opt-in kernel integration test verifying the worker observes PID 1 (`BRO_TEST_PID_NAMESPACE=1`).
- [ ] Add host-managed mount namespace/procfs setup before claiming a complete container-style namespace boundary.
- [ ] Run PID namespace integration tests on a CI runner permitting `CLONE_NEWPID`.


## Native provider mount namespace and bounded tmpfs

- [x] Add opt-in private mount namespaces with recursive private mount propagation.
- [x] Add a per-invocation tmpfs workspace with kernel-enforced byte and inode quotas.
- [x] Mount tmpfs with `nosuid,nodev,noexec`, mode 0700, and worker/supervisor ownership.
- [x] Re-open the mounted workspace before applying Landlock and switch the worker cwd onto the mount.
- [x] Fail closed on namespace, mount, quota, and ownership setup failures.
- [x] Add opt-in kernel tests for mount namespace identity and byte/inode exhaustion.
- [ ] Add a private procfs mount tied to the PID namespace and validate mount ordering.
- [ ] Run privileged mount namespace/tmpfs integration tests in dedicated CI.
