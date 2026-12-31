# Cargo Workspace and Package Ownership

The root is a Cargo workspace manifest only. Application source belongs under `apps/`; reusable implementation belongs under `crates/`; independently maintained language frontends and downstream adapters belong in their own package areas. Do not add a root level `src/`.

## Current repository structure

~~~text
bro/
├── AGENTS.md
├── Cargo.toml
├── Cargo.lock
├── README.md
├── apps/
│   └── cli/
│       ├── Cargo.toml
│       ├── README.md
│       └── src/
├── crates/
│   ├── config/
│   ├── diagnostics/
│   ├── execution/
│   ├── filesystem/
│   ├── filesystem-journal/       # optional move-recovery persistence adapter
│   ├── ir/                       # typed ProgramIR, dialects, effects, passes
│   ├── language/
│   ├── platform/
│   ├── provider/
│   └── resource/
├── docs/
│   └── architecture/
├── scripts/
└── todos/
    └── TODO.md
~~~

The current workspace contains source-language services, an independently owned semantic `ir` crate, provider/execution infrastructure, optional persistence adapters, and the CLI host. The initial composition and compiler contracts remain transitional in `language` and must be extracted behind stable contracts when their dedicated implementations are ready.

## Target architectural package layout

~~~text
bro/
├── apps/
│   └── cli/                     # terminal host and CLI adapter
├── crates/
│   ├── platform/                # public facade only
│   ├── language/                # language descriptors, frontend API and registry
│   ├── ir/                      # common semantic IR, types, dialects, verifier
│   ├── composition/             # composition graph and component contracts
│   ├── compiler/                # passes, lowering, backend contracts and registry
│   ├── resource/                # provider neutral resource contracts
│   ├── provider/                # resource capabilities and operation plans
│   ├── execution/               # resource plan engine only
│   ├── program-engine/          # future IR and artifact engine
│   ├── diagnostics/
│   ├── filesystem/
│   └── config/
├── languages/
│   └── native/                  # built in language frontend package
├── integrations/
│   └── xiron-assembly/          # optional versioned Xiron adapter
├── docs/
│   └── architecture/
├── scripts/
└── todos/
~~~

The target is an architectural destination, not a demand to create empty packages. Create or extract a package only when it has a real implementation, an independently owned contract, tests at its boundary, and a README. Do not add placeholder packages merely to make the tree look complete.

## Package responsibilities

### language

Owns language identity and version descriptors, frontend contracts, deterministic language registration and selection, language service orchestration, and stable interfaces consumed by editors and hosts.

It does not own a specific downstream compiler toolchain, common IR internals, resource providers, execution engines, CLI presentation, or runtime lifecycle. Individual language implementations should be independently packaged under `languages/` when the frontend extension contract is implemented.

### ir

Owns the implemented v1 semantic subset: versioned modules, function signatures, typed SSA values, basic blocks, constants, arithmetic/equality/direct calls, explicit branch and return terminators, source spans, JSON serialization, and deterministic verification. The current subset is intentionally not a complete universal IR. The remaining extensions include effect inference/polymorphism, richer types and custom type contracts, regions, imports, dialect conversion, and source-map preservation through transformations.

It must be a real Bro owned representation, not a type alias or wrapper around LLVM IR, MLIR, Xiron types, or a downstream runtime model. It must not parse source text, invoke compilers, execute programs, or own application policy.

### composition

The target owner of composition structures: components, source units, public ports, bindings, dependency graphs, boundary declarations, and graph validation. Composition metadata is not the semantic body of a program and must not be conflated with `ProgramIR`.

It does not own frontend grammar, general semantic operations, compiler toolchains, or execution lifecycle.

### compiler

The target owner of compiler infrastructure: verified ProgramIR input, target-lowering contracts and passes, backend descriptors and registry, target and feature negotiation, diagnostics, artifact metadata, and reproducible build provenance. The general IR transformation pass manager remains owned by `ir`.

It does not own source language syntax, IR definitions, artifact execution, provider operations, or scheduling. Backends produce artifacts. They do not launch them.

### execution

Owns the host replaceable engine for provider operation plans. It remains separate from compilation and from any future compiled program engine.

### program engine

A future package for interpreting supported semantic IR or executing compiled artifacts. Do not create it until the engine contract and at least one real implementation are ready. It must not be merged into `execution`.

### Existing resource and host packages

`resource` owns provider neutral resource identity, opaque locations, attributes, and versioned output.

`provider` owns resource operation requests, capabilities, plans, provider validation, and provider registration.

`filesystem` owns filesystem primitives and safety.

`config` owns configuration representation and persistence.

`diagnostics` owns reusable diagnostic formatting.

`platform` is the public facade and must remain thin.

`apps/cli` owns CLI parsing adapters, orchestration, filesystem provider wiring, terminal presentation, and process exit behavior. Its executable remains named `bro`.

## Dependency direction

~~~text
languages/* ─────► language ─────► ir
composition ─────────────────────► ir
compiler ────────────────────────► ir
execution ───────────────────────► provider ───► resource
platform ─────► documented public APIs from selected packages
apps/cli ─────► reusable packages and host adapters

integrations/xiron-assembly ─────► public language and IR APIs
integrations/xiron-assembly ─────► versioned Xiron manifest contract
~~~

The graph is illustrative of intended public contract dependencies. Implementation must keep the Cargo graph acyclic and document every edge. The CLI may depend on reusable packages, but reusable packages must never depend on the CLI. An integration adapter may depend on both sides' public contracts. Neither core project may import the other's private implementation.

## Package README contract

Every crate, language package, integration package, and application package has a README documenting its purpose and authoritative ownership, what it explicitly does not contain, public APIs and serialized contracts, allowed dependency direction, extension points and compatibility policy, verification commands, and implementation status.

A README is not a substitute for API documentation or architecture documentation. Update it whenever ownership, public API, dependencies, or behavior changes. Do not add graphics or animation merely to make package documents look consistent.
