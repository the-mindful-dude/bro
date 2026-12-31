# Bro

<p align="center"><strong>A language and program infrastructure platform designed to keep languages independent from the systems that implement them.</strong></p>
<p align="center"><img src="assets/bro-terminal.svg" alt="The Bro command line application" width="100%"></p>

## Why Bro exists

A programming language should not be permanently tied to the compiler, runtime, or implementation that happens to execute it today. When a better implementation becomes available, teams should be able to change that implementation without rewriting a program whose language and meaning have not changed.

Bro exists to make that separation practical. It should own the language-facing contracts and semantic representation that preserve program meaning, while compiler implementations and execution hosts remain replaceable.

Bro's intended language-level concern is reliability without compulsory ceremony. Safe code should have strong type, ownership, lifecycle, and concurrency rules. Developers should be able to opt into stronger contracts, resource-protocol checks, deterministic test controls, instrumentation, and recovery integrations where the risk justifies them. Failure and cancellation should have explicit semantics; remote operations with unknown outcomes must not be treated as definite failures or retried blindly.

Read [the Bro Vision](docs/VISION.md) for the intended product, language, and platform direction. The general-purpose language is a compact Rust-inspired, statically typed design: variables, functions, methods, and collection elements use ordinary identifiers; `@` is reserved for declaration attributes supplied by Bro or installed packages. The grammar is deterministic, not arbitrary natural-language interpretation. The proposed syntax and semantic contract are in [the language specification](docs/language-specification.md).

## The platform

Bro is being built around independent responsibilities:

- **Languages and frontends** own their syntax, AST, semantic analysis, diagnostics, editor services, and optional lowering into Bro's semantic representation.
- **ProgramIR** is Bro-owned, typed, versioned, serializable, and verified. Its current schema-1 implementation includes typed SSA, control flow, namespaced dialect operations, declared effects, and source provenance.
- **IR transformations** run through a deterministic pass manager. Each pass declares a versioned contract; the manager verifies input and candidate output before accepting a transformation. A same-block constant-folding pass is implemented.
- **Composition** describes how independently authored units connect. It is distinct from the operations and semantics inside each program.
- **Compiler backends** are intended to be replaceable implementations that produce identified artifacts, not launch them.
- **Execution engines and hosts** choose how resource plans or future compiled programs are executed. The existing resource-plan engine is not a general-purpose program runtime.

These are real foundations, not a claim that the full pipeline is complete. The built-in command frontend does not yet lower general-purpose programs. The current composition-level compiler interface is not yet connected to `ProgramModule`; the repository has no production compiler backend or general-purpose `ProgramEngine`. Those are explicit remaining engineering tasks. See the [architecture overview](docs/architecture/README.md) and [common IR design](docs/architecture/common-ir.md).

## The language should stay simple

The present CLI offers a small, task-oriented command language for resources. The general-purpose language is a separate Rust-inspired, statically typed design with explicit ownership, typed errors, structured concurrency, and versioned extension contracts. It is intended for general application and systems programming; resources are only one application domain.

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

The active engineering roadmap is [todos/TODO.md](todos/TODO.md). Repository engineering requirements are in [AGENTS.md](AGENTS.md).
