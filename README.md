# Bro

<p align="center"><strong>A language and program infrastructure platform designed to keep languages independent from the systems that implement them.</strong></p>
<p align="center"><img src="assets/bro-terminal.svg" alt="The Bro command line application" width="100%"></p>

## Why Bro exists

Software languages and the systems that implement them are often tied together more closely than they need to be. A team may choose a language because of its compiler, runtime, ecosystem, or current implementation. When a better implementation becomes available, adopting it can require a costly migration even when the language still expresses the software clearly.

Bro exists to separate those decisions.

Bro is being built as an independent platform for defining languages and building the infrastructure around them. A language should describe a program and define what that program means. The compiler, execution engine, and host environment should be replaceable implementations of clearly defined contracts rather than permanent dependencies of the language itself.

## What Bro aims to provide

Bro lets language authors build independent frontends while sharing a common foundation for semantic representation and verification; transformation, compiler integration, and broader tooling are being implemented against those contracts.

The foundation is a common intermediate representation implemented and owned by Bro. Its initial schema-1 implementation defines modules, functions, typed SSA values, basic blocks, primitive operations, control-flow edges, and source spans, with a verifier and versioned serialization. The IR is deliberately bounded: effects, dialect interfaces, richer types, and transformation contracts are the next extensions. Language frontends have an optional lowering contract, and the language profile verifies emitted IR before downstream compiler work. Compiler backends will declare which representations and semantics they support and produce identified artifacts. Hosts will choose the appropriate execution mechanism.

This separation is intended to make implementation replacement practical without pretending that different compilers are automatically equivalent. Semantic versions, supported features, interfaces, targets, and conformance evidence must establish compatibility. Unsupported behavior must fail clearly rather than disappear during compilation.

Bro is not intended to be a wrapper around an existing compiler framework or runtime. External tools can be integrated when they are useful, but the language infrastructure and common representation must be real Bro implementations with their own contracts and tests.

## A practical application

Bro also provides a command line application for resource oriented operations such as creating, copying, finding, listing, and managing files and directories. This is a useful application of the platform and a real product in its own right. It is not the boundary of what Bro is intended to become.

~~~bash
bro create main.ts packages/
bro copy src/ resource/
bro find file README.md ./src/
bro list . where type = file and extension = rs
~~~


The CLI uses a provider abstraction rather than embedding filesystem behavior in its command semantics. The filesystem provider remains the default. An optional persistent SQLite provider can be selected through configuration:

~~~bash
bro config set provider.backend sqlite
bro config set provider.sqlite.path .bro/resources.sqlite
bro create file records/main.json
bro list .
~~~

The SQLite backend persists resource descriptors and payloads and transactionally records mutation idempotency and fencing state. Provider capability checks prevent unsupported operations from silently falling back to another backend. Filesystem-specific `recover` and `restore` commands remain filesystem-scoped; the provider-neutral recovery service is a separate host integration surface.

See the [CLI reference](docs/CLI.md) and [command documentation](docs/commands/README.md).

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
