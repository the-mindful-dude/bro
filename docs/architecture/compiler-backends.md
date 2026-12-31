# Compiler Engines, Providers, and Artifacts

A compiler engine is an independently replaceable implementation of Bro's verified-IR-to-artifact contract. It may be developed outside the Bro repository and written in any implementation language that conforms to the standard [Bro Compiler Engine Protocol](compiler-engine-protocol.md) (BCEP). Bro owns the semantic contract, provider descriptors, selection policy, compatibility checks, artifact metadata, and conformance infrastructure. A provider may invoke LLVM, MLIR, GCC, a vendor toolchain, or its own code generator; those internals are not part of the user's .bro source.

The source program must not name a compiler vendor or implementation language. A provider is installed as an ordinary package dependency and selected through project/build/host configuration. The source code remains unchanged when a compatible provider is switched. BCEP is the external protocol; the internal CompilerBackend is an adapter boundary, not a promise of a stable native Rust ABI.

## Current implementation

The current composition IR exposes a CompilerBackend trait and a registry that can register or replace a backend for a component language. It preflights language support, target support, and both participating backends' support for cross-language boundaries. It returns per-component backend identities and opaque artifacts.

This is a real composition-level dispatch contract, but it is not yet the semantic ProgramIR compiler path or a full build system. The registry currently stores one backend per language, compiles each component in isolation, and leaves linking, packaging, caching, and execution to the host. Existing composition tests use test backends; they prove registration, preflight, dispatch, and artifact-envelope contracts—not production Rust/Go/C compiler adapters.

## Missing ProgramIR bridge

The current backend trait accepts the composition-level `CompilationUnit`. That type contains per-component source text and interfaces; it is not the verified `ProgramModule` defined by `crates/ir`. No production adapter currently transforms verified ProgramIR into a backend input. The IR pass manager is also distinct from a compiler target-lowering pipeline.

Before claiming that Bro compiles a language program, the compiler package must define a versioned input contract for verified ProgramIR and supported dialects, preserve provenance, preflight compatibility, and invoke at least one real toolchain adapter. The full path needs a test that starts with source, passes through a real frontend and verified IR, produces a real artifact, and can be repeated with a compatible replacement backend.

## Compiler provider descriptor

A production provider descriptor should declare provider identity/version, BCEP protocol versions, supported Bro editions, required language features and package-provided attribute contracts, supported IR core and dialect versions, ownership/async lowering capabilities, target platforms, output artifact formats, ABI and serialization boundary capabilities, toolchain identity, configuration, dependencies, and platform constraints. Attribute providers expand or lower declarations before the backend consumes verified ProgramIR; the backend must receive provider/package provenance and reject unsupported dialects or required semantics before code generation.

Compiler-provider selection must support multiple implementations of one Bro edition. It must resolve deterministically using explicit provider identity, target, features, compatibility, trust, and host/project policy. A host may use its default provider, a project may pin a preferred provider in bro.toml, and an explicit build override may select another installed compatible provider. Registration order must never silently select a production compiler. The resolved choice is recorded in build provenance.

## Reproducible artifacts

An artifact should carry a stable identifier, media type/format, digest, target, and provenance. Build identity should include normalized source, semantic and dialect versions, selected backend and version, compiler options, dependencies, target, and relevant environment inputs.

Caching is valid only when the complete declared build input is represented in the key. A cache hit must not bypass validation of provenance or compatibility requirements.

## Compilation is not execution

Compilation returns artifacts and diagnostics. It must not launch the produced code, start workers, register runtime instances, or perform deployment. A separate artifact/link/package contract and a separate engine contract own those responsibilities.

## Compatibility

A backend must support the exact Bro edition, required language features, and package-provided attribute contracts represented in the verified ProgramIR. The resolved package versions, attribute-provider identities, and their contract versions belong in build provenance and artifact cache keys. Conformance and differential tests provide evidence; they do not mathematically prove equivalence for every program. Hosts retain rollout, fallback, canary, and rollback policy.


## Standard provider protocol

BCEP defines external discovery, capability negotiation, compile, cancel, health, diagnostics, and artifact-transfer contracts. The complete requirements and conformance target are described in [the protocol document](compiler-engine-protocol.md). No provider is interchangeable until it consumes verified ProgramIR and passes relevant conformance tests.

The external protocol must not depend on a stable Rust dynamic-library ABI. A trusted host may support an embedded adapter, but independently maintained providers must communicate through the published language-neutral protocol.