# Common Intermediate Representation

<p align="center">
  <img src="assets/common-ir.svg" alt="Language frontends lower through common IR to compiler backends" width="100%">
</p>

A common IR is the center of Bro's portability architecture. It allows independently authored source languages to express compatible program meaning without sharing syntax or requiring every target engine to understand every frontend.

Bro must implement and own this representation, its verifier, and its transformation contracts. Integrating an external toolchain as a backend is valid; claiming another project's IR as Bro's own is not.

## The layers must remain distinct

~~~text
Source text
   │
   ▼
Language frontend ──► AST + semantic model
   │
   ▼
Composition model (when components/modules are composed)
   │
   ▼
Bro semantic ProgramIR
   │
   ▼
IR verification + dialect interfaces
   │
   ▼
Deterministic lowering/pass pipeline
   │
   ▼
Compiler backend ──► identified artifact + provenance
   │
   ▼
Host-selected ProgramEngine (separate contract)
~~~

Each layer has a separate owner and contract. Syntax describes how a program is authored. Semantics describes what it means. IR makes selected semantics explicit and machine-processable. A compiler transforms verified representations into artifacts. An engine interprets IR or runs artifacts. None of these responsibilities should be collapsed into a single crate or service.

## Current implementation: composition IR

The existing `CompilationUnit` is a composition-level model. It describes components, source units, typed input/output ports, dependencies, bindings, and explicit cross-component boundaries. It validates identities, references, port compatibility, boundary metadata, and dependency cycles.

This is useful implemented functionality, but it is not a semantic representation of the operations inside arbitrary components. The current code lives in `bro-language` as an initial implementation and must be extracted into the dedicated composition/IR ownership boundaries without changing its public meaning accidentally.

The existing compiler-backend registry is also an initial compiler contract, not a full compiler subsystem. Its extraction target is `bro-compiler`.

## Semantic ProgramIR ownership

The target `bro-ir` crate must define Bro-owned structures for the semantics Bro actually supports. The initial scope should be deliberately bounded and executable, not an aspirational universal AST.

The core should evolve through explicit, versioned concepts:

- modules, symbols, visibility, imports, and stable identity;
- typed values, constants, operations, and result types;
- control flow and data flow, with regions/blocks where required;
- effects and capability requirements;
- source locations and provenance through transformations;
- dialect-owned operations, types, attributes, verifiers, and interfaces;
- canonical serialization and compatibility rules.

Every operation must have defined semantics, verifier invariants, and transformation behavior. Unknown or unsupported operations must fail explicitly. Do not silently erase constructs to make a backend appear compatible.

## Dialects

A dialect is a namespaced extension to the common representation. Candidate built-in dialects include `bro.core`, `bro.types`, `bro.flow`, and `bro.resource`. A separately maintained `xiron.assembly` dialect may describe Assembly concepts without importing Xiron runtime types into Bro core.

A dialect contributes explicit operations, types, attributes, verifiers, and interfaces through a registry. It cannot silently redefine core semantics or mutate another language profile. Dialect dependencies and versions must be declared and resolved deterministically.

## Composition is not semantic IR

Composition describes how independently authored units connect. Semantic IR describes the operations and meaning inside a unit. Keep them separate so component graphs do not become a catch-all program AST and so a language can lower a single module without requiring a composition graph.

The target `bro-composition` crate owns component graphs, ports, bindings, dependency resolution, and cross-unit boundary contracts. The target `bro-ir` crate owns semantic operations and types. They communicate through documented, versioned contracts.

## Lowering and verification

The target `bro-compiler` crate owns lowering pass contracts and pass orchestration; `bro-ir` owns the IR and verification invariants. A pass declares its required input dialects/features, produced dialects/features, and diagnostics. Pass ordering is deterministic and the pipeline validates every intermediate result.

A pipeline must fail when it encounters unhandled semantics, missing conversions, invalid interfaces, or unsupported target requirements. It must not emit a partially meaningful artifact.

## Interoperability

A component boundary must declare a real mechanism. Serialization requires a named format and versioned schema. Direct calls require a compatible ABI guarantee. Foreign-function calls require calling convention, ownership/lifetime, memory, async, and error rules.

A port name and scalar type alone do not establish interoperability. Cross-language compatibility is a checked contract, not an assumption.

## Crate extraction rule

Do not create empty `bro-ir`, `bro-composition`, or `bro-compiler` packages just to satisfy a diagram. Extract each responsibility when its first complete implementation and tests can move together. During transition, mark the current implementation location honestly in package READMEs and this document. The architecture target and current implementation must never be confused.
