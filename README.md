# Bro

<p align="center"><strong>A language and program infrastructure platform designed to keep languages independent from the systems that implement them.</strong></p>
<p align="center"><img src="assets/bro-terminal.svg" alt="The Bro command line application" width="100%"></p>

## Why Bro exists

A programming language should not be permanently tied to the compiler, runtime, or implementation that happens to execute it today. When a better implementation becomes available, teams should be able to change that implementation without rewriting a program whose language and meaning have not changed.

Bro exists to make that separation practical. It should own the language-facing contracts and semantic representation that preserve program meaning, while compiler implementations and execution hosts remain replaceable.

Bro's intended language-level concern is reliability without compulsory ceremony. Safe code should have strong type, ownership, lifecycle, and concurrency rules. Developers should be able to opt into stronger contracts, resource-protocol checks, deterministic test controls, instrumentation, and recovery integrations where the risk justifies them. Failure and cancellation should have explicit semantics; remote operations with unknown outcomes must not be treated as definite failures or retried blindly.

Read [the Bro Vision](docs/VISION.md) for the intended product, language, and platform direction. A central Bro feature is compiler-engine interchangeability: an implementation supplied by another team and written in another language should be installable through the standard Bro Compiler Engine Protocol, selected by project/build/host configuration, and used without rewriting .bro source. The provider consumes verified ProgramIR; compiler selection is not a vendor-specific source keyword.

The general-purpose language is a compact, statically typed design: variables, functions, methods, and collection elements use ordinary identifiers; `@` is reserved for declaration attributes supplied by Bro or installed packages. The grammar is deterministic, not arbitrary natural-language interpretation. See the [language specification](docs/language-specification.md) and [compiler-engine protocol](docs/architecture/compiler-engine-protocol.md).

## The platform

Bro is being built around independent responsibilities:

- **Languages and frontends** own their syntax, AST, semantic analysis, diagnostics, editor services, and optional lowering into Bro's semantic representation.
- **ProgramIR** is Bro-owned, typed, versioned, serializable, and verified. Its current schema-1 implementation includes typed SSA, control flow, namespaced dialect operations, declared effects, and source provenance.
- **IR transformations** run through a deterministic pass manager. Each pass declares a versioned contract; the manager verifies input and candidate output before accepting a transformation. A same-block constant-folding pass is implemented.
- **Composition** describes how independently authored units connect. It is distinct from the operations and semantics inside each program.
- **Compiler engines** are independently installable providers behind the Bro Compiler Engine Protocol. Bro now ships a first-party portable-bytecode provider registered through the same provider contract as third-party engines. The host now generates Rust protobuf bindings at build time, exposes the provider registry through a gRPC service, and ships a loopback-only compiler-host process for the default portable provider. A remote `CompilerEngine` adapter can negotiate an already-running BCEP service and invoke it through the same provider contract, with request deadlines, bounded artifact transfer, terminal-result validation, and structured diagnostics. The `compiler-host` library now provides an external-provider process supervisor with executable launch, Describe/Health startup negotiation, bounded startup and shutdown, child reaping, periodic health monitoring, bounded exponential restart, and a stable registry-facing provider handle across restarts. Cooperative cancellation now propagates from registry callers through remote BCEP clients and supervised provider handles to active provider requests; the shipped portable backend polls cancellation during lowering. The gRPC service retains a bounded completed-request history and distinguishes accepted, completed, and unknown cancellation requests. Authenticated remote transport, cross-language provider conformance, package installation/selection, and the general-purpose source-to-ProgramIR pipeline remain future work. Compatible providers may be implemented in different languages and selected without changing .bro source; they produce identified artifacts and diagnostics, not execute them.
- **Execution engines and hosts** choose how resource plans or future compiled programs are executed. Compiler-provider selection is separate from ProgramEngine selection; the existing resource-plan engine is not a general-purpose program runtime.

These are real foundations, not a claim that the full pipeline is complete. The default compiler currently lowers verified ProgramIR into a portable bytecode artifact; it is not yet a native machine-code backend, and the matching general-purpose ProgramEngine is not yet implemented. The built-in command frontend does not yet lower general-purpose programs. The current composition-level compiler interface is not yet connected to `ProgramModule`; the default portable provider is an initial ProgramIR backend, but there is not yet a native machine-code backend, general-purpose source frontend lowering into ProgramIR, or general-purpose `ProgramEngine`. Those are explicit remaining engineering tasks. See the [architecture overview](docs/architecture/README.md) and [common IR design](docs/architecture/common-ir.md).

## The language should stay simple

The current `bro` executable exposes a resource-oriented command language for the CLI. That interface is an application surface, not Bro's general-purpose source language or the grammar future `.bro` programs will use. Resource providers and execution contracts remain reusable platform capabilities; command parsing and dispatch do not define the language. The general-purpose language is a separate Rust-inspired, statically typed design with explicit ownership, typed errors, structured concurrency, and versioned extension contracts. It is intended for general application and systems programming; resources are only one application domain.

For the language direction, see [Bro Vision](docs/VISION.md), [Bro language design](docs/language-design.md) and the [canonical language specification](docs/language-specification.md). Both distinguish supported CLI commands from proposed general-purpose syntax and explain the attribute-only use of `@` and the simpler package workflow.

## A practical application today

Bro also provides a command-line application for resource-oriented operations such as creating, copying, finding, listing, writing, and managing files and directories. This is a useful application of the platform, not the limit of what Bro is intended to become.

~~~bash
bro create file notes/today.txt
bro write notes/today.txt --content "Review the release plan"
bro find file README.md .
bro list . where type = file and extension = rs and sort name asc and take 10
bro copy notes/today.txt archive/today.txt
~~~

The CLI uses provider-neutral resource requests and a replaceable execution engine. The filesystem provider remains the default. An optional persistent SQLite provider can be selected through configuration:

~~~bash
bro config set provider.backend sqlite
bro config set provider.sqlite.path .bro/resources.sqlite
bro create file records/main.json
bro list .
~~~

The SQLite backend persists resource descriptors and payloads and transactionally records mutation idempotency and fencing state. Provider capability checks prevent unsupported operations from silently falling back to another backend. Filesystem-specific `recover` and `restore` commands remain filesystem-scoped; provider-neutral recovery services are separate host integration surfaces.

See the [CLI reference](docs/CLI.md), [command documentation](docs/commands/README.md), and [language design document](docs/language-design.md).

## Development

Bro is maintained as a Cargo workspace with independently owned packages and explicit public contracts. The aim is to make each subsystem understandable, testable, and replaceable without exposing its internal implementation to other packages.

Install the development CLI with:

~~~bash
bash scripts/install-dev.sh
~~~

Run workspace checks with:

~~~bash
bash scripts/script.sh
~~~

## Design and architecture documents

- [Bro Vision](docs/VISION.md) — purpose, goals, differentiators, non-goals, and adopted design decisions.
- [General-purpose language specification](docs/language-specification.md) — proposed source syntax and semantic guarantees.
- [Language design overview](docs/language-design.md) — readability, declarations, attributes, and package workflow.
- [Bro Compiler Engine Protocol](docs/architecture/compiler-engine-protocol.md) — standard contract for independently implemented, installable compiler providers.
- [Compiler host contracts](crates/compiler-engine/README.md) and [shipped default compiler](crates/compiler-default/README.md) — initial Rust provider host API and first-party portable backend.
- [Common Intermediate Representation](docs/architecture/common-ir.md) — Bro-owned semantic IR and verification.
- [Compiler backends and artifacts](docs/architecture/compiler-backends.md) — provider integration and artifact production.
- [Stable language portability](docs/architecture/language-portability.md) — compatibility rules for replacing implementations.
- [Execution engines and host capabilities](docs/architecture/execution-engines.md) — program execution, isolation profiles, host authority, replaceable sandbox providers, and lifecycle.
- [Architecture overview](docs/architecture/README.md) — subsystem ownership and implementation boundaries.
- [Engineering roadmap](todos/TODO.md) — implementation tasks and release gates.
- [Engineering rules](AGENTS.md) — repository-wide constraints for contributors.

The active engineering roadmap is [todos/TODO.md](todos/TODO.md). Repository engineering requirements are in [AGENTS.md](AGENTS.md).
