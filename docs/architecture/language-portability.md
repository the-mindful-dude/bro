# Stable Language, Replaceable Implementation

Bro's portability goal is to let a program retain its source-language and observable semantic contract while its compiler implementation or execution host changes. Compiler-provider replacement is a first-class product capability: providers are installed and selected independently from application source and must satisfy the [Bro Compiler Engine Protocol](compiler-engine-protocol.md).

This is a compatibility architecture, not a promise that any arbitrary implementation can be swapped without consequences. Changing the compiler does not mean changing language semantics, and it does not automatically change the ProgramEngine or make every target artifact interchangeable.

## Four compatibility surfaces

A safe replacement must consider four independent contracts:

- Source language: grammar, syntax, identifiers, language version, and standard declarations.
- Semantics: evaluation order, numeric behavior, errors, side effects, concurrency, memory/resource semantics, and standard capabilities.
- Component interface: exported operations, types, ownership, error model, versioning, and boundary protocol.
- Implementation: backend identity/version, supported features, target, ABI, runtime requirements, and artifact format.

A replacement is compatible only when it satisfies the contracts required by the program and the host.

## Compiler providers and source independence

A compiler provider may be implemented in a different programming language from the Bro host and independently of the Bro source frontend. The host communicates with it through BCEP rather than requiring a shared in-process native ABI. Providers are installed as ordinary dependencies and selected by project/build configuration or trusted host policy. The selected provider and its version are included in build provenance and cache identity.

Changing provider must not require editing .bro source. It may require changing the preferred provider in bro.toml or overriding selection in a build/deployment command. The host must first verify protocol version, Bro semantic contract, ProgramIR schema, dialects, attributes, target, ABI, and artifact/runtime compatibility.

The compiler provider produces artifacts. ProgramEngine selection is a separate choice and must match the artifact's declared format, target, ABI, and runtime requirements.

## What can change

A compiler bug fix or optimization strategy can usually change without rewriting source if observable semantics remain stable. A target architecture can change when supported and the required interface and runtime contracts are preserved. An implementation language for an encapsulated component can change when its public interface and behavior are preserved.

A language semantic change may require a new semantic version. An ABI, memory model, ownership, or serialization change may require an explicit adapter or migration. Backend-specific extensions reduce portability and must be declared.

## Required backend compatibility

Backends must declare the semantic versions and feature sets they implement. A program must record the contract it requires. Registry resolution must reject backends that cannot satisfy those requirements.

The current implementation checks language identity, target support, and explicit component-boundary support. Semantic-version and feature compatibility are still planned work tracked in [issue #10](https://github.com/the-mindful-dude/bro/issues/10).

## Conformance and rollout

A practical replacement workflow pins the language semantics and interface versions, runs conformance fixtures against the current and candidate backend, compares outputs/errors/side effects for the supported test domain, validates artifact and ABI compatibility, and performs a host-controlled rollout with a rollback path.

Conformance testing provides evidence, not a mathematical proof of equivalence for arbitrary programs.

## Cross-language boundaries

Different implementation languages must not assume a common ABI or memory model. Use explicit serialization schemas, a documented foreign-function ABI, or a portable component interface. Bro's current BoundaryContract makes direct, serialized, and foreign-function boundaries explicit; deeper ownership, async, and error semantics remain to be specified.

## Non-goals

Bro does not mandate one runtime, scheduler, linker, deployment system, or worker lifecycle. It does not promise that every general-purpose language feature can be represented in one common IR. Unsupported semantics must be retained in a dialect or rejected by lowering, never silently erased.


## Standard protocol and trust

The provider contract is specified in [BCEP](compiler-engine-protocol.md). Its initial normative wire binding is proposed as Protocol Buffers over gRPC. Providers are executable build-time components and require explicit trust, sandboxing, capability limits, version pinning, and artifact provenance. Merely downloading a compiler package must not grant it unrestricted host authority.