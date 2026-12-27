# Cargo Workspace and Crate Ownership

<p align="center">
  <img src="assets/workspace.svg" alt="Bro workspace and crate dependency graph" width="100%">
</p>

The root is a Cargo workspace manifest only. Application source belongs under `apps/`; reusable logic belongs under `crates/`; independently maintained language frontends and downstream adapters belong in their own package areas. Do not restore a root-level `src/`.

## Current repository structure

~~~text
bro/
├── AGENTS.md
├── Cargo.toml
├── Cargo.lock
├── README.md
├── apps/
│   └── bro-cli/
│       ├── Cargo.toml
│       ├── README.md
│       └── src/
├── crates/
│   ├── bro-config/
│   ├── bro-core/
│   ├── bro-diagnostics/
│   ├── bro-execution/
│   ├── bro-filesystem/
│   ├── bro-language/
│   ├── bro-provider/
│   └── bro-resource/
├── docs/
│   └── architecture/
│       ├── assets/
│       └── *.md
├── scripts/
└── todos/
    └── TODO.md
~~~

This is the current implemented workspace, not the final decomposition of every planned v1 subsystem. In particular, `bro-language` currently contains the source-language service and the initial composition/compiler contracts. Those concerns must be extracted behind stable contracts as the dedicated IR and compiler crates become real implementations.

## Target architectural package layout

~~~text
bro/
├── apps/
│   └── bro-cli/                 # terminal host and CLI adapter
├── crates/
│   ├── bro-core/                # public facade only
│   ├── bro-language/            # language descriptors, frontend API and registry
│   ├── bro-ir/                  # common semantic IR, types, dialects, verifier
│   ├── bro-composition/         # composition graph and component contracts
│   ├── bro-compiler/            # passes, lowering, backend contracts and registry
│   ├── bro-resource/            # provider-neutral resource contracts
│   ├── bro-provider/            # resource provider capabilities and plans
│   ├── bro-execution/           # resource-plan engine only
│   ├── bro-program-engine/      # future IR/artifact engine, only when implemented
│   ├── bro-diagnostics/
│   ├── bro-filesystem/
│   └── bro-config/
├── languages/
│   └── bro/                     # built-in Bro language frontend package
├── integrations/
│   └── xiron-assembly/          # optional, versioned Xiron adapter
├── docs/
│   └── architecture/
├── scripts/
└── todos/
~~~

The target is an architectural destination, not a demand to create empty crates. Create or extract a crate only when it has a real implementation, an independently owned contract, tests at its boundary, and a README. Do not add placeholder packages merely to make the tree look complete. The exact package split may be refined when implementation reveals a genuinely independent responsibility, but the dependency direction and ownership rules below are binding.

## Crate responsibilities

### bro-language

Owns language identity and version descriptors, frontend contracts, deterministic language registration and selection, language-service orchestration, and the stable interfaces consumed by editors and hosts.

It does not own a specific downstream compiler toolchain, common IR internals, resource providers, execution engines, CLI presentation, or runtime lifecycle. Individual language implementations should be independently packaged under `languages/` when the frontend extension contract is implemented.

### bro-ir

Target owner of the semantic common IR: core types, symbols, values, operations, regions/blocks, effects, dialect interfaces, verification contracts, canonical representation, and source provenance.

It must be a real Bro-owned representation, not a type alias or wrapper around LLVM IR, MLIR, Xiron types, or a downstream runtime model. It must not parse source text, invoke compilers, execute programs, or own application policy.

### bro-composition

Target owner of composition-level structures: components, source units, public ports, bindings, dependency graphs, boundary declarations, and graph validation. Composition metadata is not the semantic body of a program and must not be conflated with `ProgramIR`.

It does not own frontend grammar, general semantic operations, compiler toolchains, or execution lifecycle.

### bro-compiler

Target owner of compiler-facing contracts and infrastructure: verified-IR input, lowering pass contracts and manager, backend descriptors and registry, target/feature negotiation, diagnostics, artifact metadata, and reproducible build provenance.

It does not own source-language syntax, IR definitions, artifact execution, provider operations, or scheduling. Backends produce artifacts; they do not launch them.

### bro-execution

Owns the host-replaceable engine for provider-operation plans. It remains separate from compilation and from any future compiled-program engine.

### bro-program-engine

A future package for interpreting supported semantic IR or executing compiled artifacts. Do not create it until the engine contract and at least one real implementation are ready. It must not be merged into `bro-execution`.

### Existing resource and host packages

- `bro-resource` owns provider-neutral resource identity, opaque locations, attributes, and versioned output.
- `bro-provider` owns resource operation requests, capabilities, plans, provider validation, and provider registration.
- `bro-filesystem` owns filesystem primitives and safety.
- `bro-config` owns configuration representation and persistence.
- `bro-diagnostics` owns reusable diagnostic formatting.
- `bro-core` is the public facade and must remain thin.
- `apps/bro-cli` owns CLI parsing adapters, orchestration, filesystem-provider wiring, terminal presentation, and process exit behavior.

## Dependency direction

~~~text
languages/* ───────► bro-language ───────► bro-ir
                         │                   ▲
                         └───────────────────┘
bro-composition ──────────────────────────► bro-ir
bro-compiler ────────────────────────────► bro-ir
bro-execution ───────────────────────────► bro-provider ───► bro-resource
bro-core ─────► documented public APIs from selected crates
apps/bro-cli ─► reusable crates and host adapters

integrations/xiron-assembly ─► public Bro language/IR APIs
integrations/xiron-assembly ─► versioned Xiron manifest contract
~~~

The graph is illustrative of intended public-contract dependencies; implementation PRs must keep the Cargo graph acyclic and document every edge. The CLI may depend on reusable crates, but reusable crates must never depend on the CLI. An integration adapter may depend on both sides' public contracts; neither core project may import the other's private implementation.

## Package README contract

Every crate, language package, integration package, and application package has a README documenting:

- purpose and authoritative ownership;
- what it explicitly does not contain;
- public API and serialized contracts;
- allowed dependency direction;
- extension points and compatibility policy;
- build, test, lint, and documentation verification commands;
- implementation status, distinguishing implemented behavior from planned work.

A README is not a substitute for API docs or architecture docs. Update it whenever ownership, public API, dependencies, or behavior changes. Use the repository's visual documentation approach: a concept-specific animated SVG where a diagram materially clarifies the package boundary. Do not use Markdown tables.
