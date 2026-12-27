# bro

<p align="center"><strong>An independent platform for defining, composing, compiling, and tooling languages.</strong></p>
<p align="center"><img src="assets/bro-terminal.svg" alt="Bro command language in a terminal" width="100%"></p>

Bro is a language and program infrastructure project. Its built-in resource-management CLI is one application of the platform, not its architectural boundary.

Bro separates source languages, semantic representations, compiler implementations, resource contracts, and execution engines. A language frontend describes meaning; a common representation preserves program structure and contracts; interchangeable backends produce artifacts; and a host-selected engine decides how supported programs or plans are executed.

## Workspace architecture

<p align="center"><img src="docs/architecture/assets/workspace.svg" alt="Bro Cargo workspace and one-way crate dependencies" width="100%"></p>

The repository is a Cargo workspace. Each crate owns one responsibility and exposes only documented public contracts.

- crates/bro-language owns source-language services and the initial composition IR.
- crates/bro-resource owns provider-neutral resource descriptors and versioned output.
- crates/bro-provider owns provider capabilities, operation plans, registries, and provider contracts.
- crates/bro-execution owns the replaceable engine for provider operation plans. It is not a general compiled-program runtime.
- crates/bro-diagnostics owns reusable diagnostic formatting.
- crates/bro-filesystem owns filesystem operation primitives.
- crates/bro-config owns global configuration.
- crates/bro-core is the small public bro facade over reusable crates.
- apps/bro-cli owns the terminal application, shell compatibility parsing, presentation, and filesystem provider adapter.

The root is a workspace root, not an application source directory. There is no root-level src/.

## Stable language, replaceable implementation

<p align="center"><img src="docs/architecture/assets/common-ir.svg" alt="Language frontends lower into a shared representation and target backends" width="100%"></p>

Bro's portability goal is to keep a program's language contract and observable semantics stable while compiler implementations and execution hosts evolve independently. That requires more than syntax compatibility: backends must declare supported semantic versions, features, interfaces, and targets, and Bro must reject incompatible selections.

## Common IR

The existing bro::language::ir module provides a target-neutral composition model with components, typed ports, explicit boundaries, dependency validation, and replaceable compiler-backend contracts.

This is a foundation, not a claim that a complete universal semantic IR, lowering pipeline, linker, or production compiler toolchain already exists. Those are explicit Bro v1 workstreams.

## A practical CLI

Bro's built-in CLI manages files and directories through a consistent resource-oriented interface. Resource kinds and locations are provider-neutral at the public boundary; filesystem path interpretation stays inside filesystem-specific code.

~~~bash
bro create main.ts packages/
bro create file main.ts
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro find file README.md ./src/
bro list . where type = file and extension = rs
bro find dir docs/ . and create file README.md and write file "Hello"
~~~

See the [CLI reference](docs/CLI.md) and [command documentation](docs/commands/README.md).

## Build and test

Install the development CLI with:

~~~bash
bash scripts/install-dev.sh
~~~

Run workspace checks with:

~~~bash
bash scripts/script.sh
~~~

CI checks every workspace member. A crate is not complete because its interface compiles in isolation: dependency boundaries, tests, docs, and workspace integration must remain healthy.

## Architecture documentation

- [Architecture overview](docs/architecture/README.md)
- [Workspace and crate map](docs/architecture/workspace.md)
- [Dependency and contract boundaries](docs/architecture/boundaries.md)
- [Common IR and dialect design](docs/architecture/common-ir.md)
- [Language packages](docs/architecture/language-packages.md)
- [Compiler backends](docs/architecture/compiler-backends.md)
- [Execution engines](docs/architecture/execution-engines.md)
- [Stable language portability](docs/architecture/language-portability.md)
- [Xiron integration boundary](docs/architecture/xiron-integration.md)

Development rules live in [AGENTS.md](AGENTS.md). The active v1 plan is [todos/TODO.md](todos/TODO.md).
