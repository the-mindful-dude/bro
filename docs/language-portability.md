# Stable Language, Replaceable Implementation

## Purpose

Bro aims to let a program keep one programmer-facing language and semantic contract while the implementation beneath it evolves. A team should be able to replace a compiler, code generator, runtime adapter, or component implementation without automatically rewriting the source program.

This is not a promise that any arbitrary compiler or runtime can be swapped without consequences. It is a compatibility architecture: source-level meaning and public interfaces are stable contracts; implementations are replaceable only when they satisfy those contracts.

## The four compatibility surfaces

1. **Source language contract** — grammar, syntax, names, typing rules, standard declarations, and language version.
2. **Semantic contract** — observable behavior: evaluation order, integer and floating-point rules, error behavior, concurrency guarantees, memory and resource semantics, and standard capabilities.
3. **Component interface contract** — exported operations, input/output types, ownership, error model, versioning, and cross-component boundary protocol.
4. **Implementation contract** — compiler/backend identity, supported language semantic versions and features, target platform, ABI, runtime requirements, and artifact format.

Changing the implementation is safe only when the replacement satisfies the contracts required by the program. A syntax-compatible compiler that changes observable behavior is not a compatible replacement.

## What can change independently?

| Change | Source rewrite normally required? | Compatibility requirement |
|---|---:|---|
| Compiler bug fix | No | Preserve language semantics |
| Compiler optimization strategy | No | Preserve observable behavior |
| Code generator or target architecture | No, if supported | Same semantics and supported target behavior |
| Runtime implementation | No, if host contract is preserved | Runtime and component contracts |
| Implementation language of an encapsulated component | No | Preserve its public interface and behavior |
| Serialization implementation | No, if wire contract is preserved | Same schema and protocol |
| ABI or memory model | Sometimes | Explicit adapter or migration |
| Language semantic change | Possibly | New semantic version or migration |
| Public interface change | Depends | Versioned interface migration |
| Use of backend-specific extension | Potentially | Explicit opt-in; portability is reduced |

## Bro's role

Bro should own the language-side contracts and tooling:

- Language definitions, parser, AST, semantic analysis, type checking and diagnostics.
- Stable language and semantic version identifiers.
- A typed, target-neutral intermediate representation.
- Component interface and boundary contracts.
- Backend registration, capability negotiation and compatibility checks.
- Conformance test definitions and source mapping.
- Editor services that understand the same language semantics.

Bro should not require its own runtime, scheduler, process supervisor, linker, deployment system, or worker lifecycle. Hosts can provide those facilities or use another project's runtime.

## Current implementation

The public module bro::language::ir currently provides:

- CompilationUnit, Component, typed ports and explicit dependencies.
- BoundaryContract variants for direct calls, serialization and foreign-function ABIs.
- Validation of component and port references, types, dependency cycles and boundary metadata.
- CompilerBackend, which returns opaque artifacts and diagnostics without executing them.
- CompilerRegistry, which selects a backend independently for each component language.
- Preflight of backend availability, target support and both sides of each cross-language boundary before compilation.
- Per-component output that records the selected backend identity.

A host can register separate Rust, Go, C or custom compiler backends. It can replace the backend for one language without replacing other registrations or changing the component source. The host remains responsible for linking, packaging and execution.

The current registry compiles each component independently. It is an initial compiler-dispatch contract, not yet a complete build system or linker. Cross-component linking, dependency artifacts, incremental compilation and target packaging remain future work.

## The critical missing piece: semantic compatibility

A backend must eventually declare more than 'I support Rust' or 'I support Bro.' It must declare which language semantic versions and feature sets it implements.

A future semantic contract should describe at least:

- Language identity and semantic version.
- Required and optional language features.
- Numeric overflow, integer width and floating-point behavior.
- Evaluation order and side-effect rules.
- Error and exception behavior.
- Memory ownership and lifetime rules where observable.
- Concurrency and async guarantees.
- Standard-library and host capability requirements.
- Undefined, implementation-defined and target-dependent behavior.

The compiler registry will then be able to reject a backend that cannot satisfy the program's declared contract. A host may additionally choose a stricter backend policy for production, such as pinned compiler versions or approved targets.

## Conformance and migration strategy

A practical implementation-replacement workflow should be:

1. Pin the source language and semantic contract version.
2. Pin component interface versions and boundary protocols.
3. Build a conformance suite that exercises observable behavior.
4. Compile the same source and fixtures with the current and candidate backends.
5. Run differential tests against the same inputs and compare observable outputs, errors and side effects.
6. Validate generated artifacts and ABI/interface compatibility.
7. Roll out the new implementation behind a host-controlled canary or feature flag.
8. Retain a rollback path until operational evidence is sufficient.

Conformance tests provide evidence; they do not mathematically prove equivalence for every possible program. Formal verification can strengthen guarantees for selected properties, but should not be presented as a universal property of compiler replacement.

## Cross-language composition

Language components should communicate through explicit, versioned interfaces rather than depending on each other's private memory layouts.

A boundary may use:

- A direct call only when the selected host/backends guarantee a compatible ABI.
- A serialization protocol with a stable schema.
- A foreign-function ABI with explicit calling convention, ownership and error rules.
- A future portable component ABI such as a WebAssembly Component Model adapter.

The interface should hide implementation language and private representation. This is what makes it possible to rewrite an internal component in another language while preserving its consumers.

## Design constraints

- No one runtime or downstream project is privileged.
- No backend may silently redefine source-language semantics.
- Backend-specific extensions must be declared and visible to tooling.
- Language profiles must be isolated; loading one language must not mutate another language's grammar or semantics.
- The IR must preserve source provenance and stable identifiers.
- Runtime and execution APIs remain optional host integrations.
- Dynamic plugin loading and binary ABI stability require separate versioning and security designs.

## Research references

- [MLIR Language Reference](https://mlir.llvm.org/docs/LangRef/) — multi-level, extensible compiler IR and lowering.
- [MLIR Rationale](https://mlir.llvm.org/docs/Rationale/Rationale/) — why a flexible intermediate representation supports multiple abstraction levels.
- [WebAssembly Component Model: Why the Component Model?](https://component-model.bytecodealliance.org/design/why-component-model.html) — implementation-language-independent component interfaces and ABI.
- [WebAssembly Component Model Use Cases](https://github.com/WebAssembly/component-model/blob/main/design/high-level/UseCases.md) — hiding implementation language, toolchain and memory representation behind component contracts.