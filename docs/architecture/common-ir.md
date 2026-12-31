# Common Intermediate Representation

A common IR is central to Bro's portability architecture. It allows independently authored source languages to express compatible program meaning without sharing syntax or requiring every target engine to understand every frontend.

Bro must implement and own this representation, its verifier, and its transformation contracts. Integrating an external toolchain as a backend is valid. Claiming another project's IR as Bro's own is not.

## The layers must remain distinct

~~~text
Source text
   |
   v
Language frontend
   |
   v
AST and semantic model
   |
   v
Composition model when components are connected
   |
   v
Bro semantic ProgramIR
   |
   v
IR verification and dialect interfaces
   |
   v
Deterministic lowering pipeline
   |
   v
Compiler backend
   |
   v
Identified artifact and provenance
   |
   v
Host selected ProgramEngine
~~~

Each layer has a separate owner and contract. Syntax describes how a program is authored. Semantics describes what it means. IR makes selected semantics explicit and machine processable. A compiler transforms verified representations into artifacts. An engine interprets IR or runs artifacts. None of these responsibilities should be collapsed into a single package or service.

## Current implementation: composition representation

The existing `CompilationUnit` is a composition level model. It describes components, source units, typed input and output ports, dependencies, bindings, and explicit cross component boundaries. It validates identities, references, port compatibility, boundary metadata, and dependency cycles.

This is useful implemented functionality, but it is not a semantic representation of the operations inside arbitrary components. The current code lives in `language` as an initial implementation and must be extracted into dedicated composition and IR ownership boundaries without changing its public meaning accidentally.

The existing compiler backend registry is also an initial compiler contract, not a full compiler subsystem. Its extraction target is `compiler`.

## Semantic ProgramIR ownership

The `ir` package now defines Bro-owned structures for an intentionally bounded, executable semantic subset. It is not an aspirational universal AST. The initial contract is versioned as schema 1 and includes modules, function signatures, primitive and namespaced named types, typed SSA values, block parameters, constants, numeric addition, equality, direct calls, branch/conditional-branch/return terminators, and source spans. SSA identities are function-wide unique; cross-block values travel through explicit block arguments. Integer addition is wrapping, floating-point arithmetic uses IEEE-754 binary64, and equality is defined only for the primitive types whose comparison semantics are specified.

The current schema-1 implementation now includes a versioned dialect operation registry and function effect declarations. Dialect instructions carry an exact contract version and are verified against registered operand/result types, required typed attributes, and declared effects. Function calls are checked against the caller's declared effect upper bound. These contracts are intentionally conservative: effect inference, effect polymorphism, dialect conversion, and custom type verifiers remain future work.

The core should evolve through explicit, versioned concepts:

1. Modules, symbols, visibility, imports, and stable identity.
2. Typed values, constants, operations, and result types.
3. Control flow and data flow, with regions and blocks where required.
4. Effects and capability requirements.
5. Source locations and provenance through transformations.
6. Dialect-owned operations, types, attributes, verifiers, and interfaces.
7. Canonical serialization and compatibility rules.
8. Aggregate/value and identity/object types, enums, generic instantiation, traits, and method dispatch.
9. Ownership, moves, borrows, lifetimes, drop behavior, and safe foreign boundaries.
10. Typed Option/Result control flow and checked arithmetic.
11. Async futures, cancellation, structured task groups, channels, and synchronization.
12. Typed declaration-attribute metadata, provider identity/version, validated arguments, accepted targets, and the verified IR transformations contributed by installed packages.
13. Resource ownership and protocol-state transitions, including the distinction between local destruction and fallible external cleanup.
14. Typed cancellation, deadline propagation, and structured task lifecycle semantics.
15. Operation outcomes that distinguish known completion, known failure, and indeterminate external outcome, plus the explicit evidence needed for retry or reconciliation.
16. Optional contract metadata and assurance evidence, including whether a contract is only declared, dynamically checked, statically established, or unproven.
17. Source and execution provenance sufficient for portable diagnostics and optional instrumentation without embedding a telemetry vendor's runtime in core IR.

The proposed source-level rules and first-edition scope are defined in [the language specification](../language-specification.md). The current schema-1 ProgramIR does not yet model these richer constructs or declaration-attribute expansion metadata. Do not encode them as untyped opaque operations and claim the language is implemented: each needs typed verifier rules, effect/capability semantics, transformation invariants, provider provenance, and a versioned serialization contract before the frontend lowers it.

Optional contracts must not be confused with mandatory language invariants. The verifier must validate the shape and type of declared contract expressions and preserve them through transformations. If a proof-capable analysis is later added, its result must be represented with the assumptions and evidence required by that analysis. A verifier pass that only checks IR well-formedness must not label a behavioral postcondition as proven. Runtime assertions must remain distinguishable from statically established properties.

For external operations, the IR must preserve whether the result is known, failed before the side effect, or indeterminate. A backend must not collapse an indeterminate result into an ordinary failure. Retry safety is a separate contract; a generic error or cancellation edge is not evidence of idempotency. The representation should carry operation identity and provider reconciliation requirements when the source/host contract supplies them.

Every operation must have defined semantics, verifier invariants, and transformation behavior. Unknown or unsupported operations must fail explicitly. Do not silently erase constructs to make a backend appear compatible.

## Compiler-provider input boundary

The future compiler-provider interface consumes verified ProgramIR, not an unchecked source string or the composition-level CompilationUnit. The host sends the exact IR schema, Bro semantic contract, required dialect versions, feature/attribute provenance, effects, target, and ABI requirements. The provider advertises those capabilities before selection and rejects unknown or unsupported required semantics.

The ProgramIR verifier remains Bro-owned and authoritative. A compiler provider may implement target-specific lowering and optimization, but its transformations must preserve verified program meaning. It must not reinterpret source declarations, remove effects, weaken ownership/cancellation/resource guarantees, or silently erase dialect operations. Returned artifacts carry provider identity/version, protocol version, input digest, target/ABI, artifact digest, runtime requirements, and diagnostics/provenance.

The external provider protocol is [BCEP](compiler-engine-protocol.md). It is distinct from ProgramEngine: compiler providers produce artifacts; ProgramEngines execute compatible artifacts or supported verified IR.

## Dialects

A dialect is a namespaced extension to the common representation. Candidate built in dialects include `platform.core`, `platform.types`, `platform.flow`, and `platform.resource`. A separately maintained `xiron.assembly` dialect may describe Assembly concepts without importing Xiron runtime types into Bro core.

A dialect contributes explicit, versioned operations through the current registry, with exact operand/result types, required attribute kinds, and effect requirements. It cannot silently redefine core semantics or mutate another language profile. Custom types, custom verifier hooks, interfaces, dependencies, and conversion rules remain future extensions and must be declared and resolved deterministically.

## Composition is not semantic IR

Composition describes how independently authored units connect. Semantic IR describes the operations and meaning inside a unit. Keep them separate so component graphs do not become a catch all program AST and so a language can lower a single module without requiring a composition graph.

The target `composition` package owns component graphs, ports, bindings, dependency resolution, and cross unit boundary contracts. The `ir` package owns semantic operations and types. Its verifier rejects unsupported named-type equality instead of assuming every user-defined type is comparable. They communicate through documented, versioned contracts.

## Lowering and verification

The current `ir` package owns a verified transformation pass manager and a constant-folding pass. Each pass has a stable ID/version and required/produced dialect versions. The manager verifies input, runs passes in registration order against isolated candidates, verifies each candidate, and only then commits it to the next stage. This is an IR transformation pipeline; it is not yet the compiler's target-lowering or code-generation pipeline. The target `compiler` package can later own those broader stages and artifact orchestration; it must reuse these contracts rather than duplicate them.

A pipeline must fail when it encounters unhandled semantics, missing conversions, invalid interfaces, or unsupported target requirements. It must not emit a partially meaningful artifact.

## Interoperability

A component boundary must declare a real mechanism. Serialization requires a named format and versioned schema. Direct calls require a compatible ABI guarantee. Foreign function calls require calling convention, ownership and lifetime, memory, async, and error rules.

A port name and scalar type alone do not establish interoperability. Cross language compatibility is a checked contract, not an assumption.

## Frontend lowering boundary

`LanguageFrontend::lower` is the optional source-to-ProgramIR contract. A frontend that cannot preserve its source semantics must return an explicit unsupported error; it must not fabricate a partial module. `LanguageProfile::lower` invokes the selected frontend and runs the IR verifier before returning the module. The built-in Bro command frontend currently does not implement general-purpose lowering, while independent frontends can implement the hook. This keeps command-language support honest and establishes the same target contract for future general-purpose languages.

## Current compiler integration gap

The semantic IR and the initial compiler-backend interface are not connected end to end yet. The current `CompilerBackend` contract in `language::ir` accepts a composition-level `CompilationUnit`, whose components carry source text and declared ports. It does not accept a verified `ProgramModule` from the independent `ir` crate.

Therefore, the repository currently has a real semantic IR, verifier, dialect registry, and IR transformation pass manager, plus a separate composition/compiler dispatch prototype. It does not yet have a production path that lowers a general-purpose language into `ProgramModule`, transforms it, and supplies that verified module to a real compiler backend. Do not describe the existing composition compiler tests as proof of ProgramIR compilation.

The required next step is a deliberate, versioned compiler input contract over verified ProgramIR (and any explicitly supported composition metadata), followed by a real backend and end-to-end conformance test. Do not solve this by making composition source text masquerade as semantic IR.

## Package extraction rule

The `ir` package is now implemented and tested; do not duplicate its types in `language` or `compiler`. The composition and compiler responsibilities remain transitional until their first complete implementations and tests can move together. The architecture target and current implementation must never be confused.
