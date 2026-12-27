# Common Intermediate Representation

<p align="center">
  <img src="assets/common-ir.svg" alt="Language frontends lower through common IR to compiler backends" width="100%">
</p>

A common IR is the center of Bro's portability architecture. It lets different source languages describe compatible program meaning without forcing every language to share syntax or requiring each execution host to understand every frontend.

Bro must implement and own this representation and its verification/lowering infrastructure. External compiler toolchains may be integrated, but a wrapper around another IR is not Bro's own implementation.

## The problem it solves

Without a shared representation, each frontend tends to implement separate logic for validation, code generation, and runtime integration. Every new language then needs a separate integration path.

With a common representation, a frontend lowers source into a structured model. Verification checks invariants. Dialects add domain concepts. Lowering passes transform those concepts into representations a selected backend can consume.

## Keep composition and semantic IR distinct

The current CompilationUnit is a composition-level model. It describes components, source units, typed input/output ports, dependencies, and explicit bindings. It validates identities, component/port references, boundary metadata, type compatibility, and dependency cycles.

It is valuable and should remain available, but it does not yet represent the full semantics inside each component. Bro must not claim it already has a complete universal semantic IR.

The v1 design should distinguish:

- Composition model: independently authored components, modules, build dependencies, public interfaces, and cross-component bindings.
- Semantic program IR: typed values and operations, symbols, control/data flow, effects, regions/blocks where needed, declarations, and source provenance.
- Dialect extensions: namespaced operations, types, attributes, and interfaces for domain-specific concepts.
- Lowered target IR: the verified representation accepted by a selected compiler or engine.

Do not flatten all of these into one ever-growing struct.

## Dialects

A dialect is a namespaced extension to the common representation. Potential examples include bro.core, bro.flow, bro.resource, and a separately maintained xiron.assembly dialect.

A dialect is not an excuse to import a downstream runtime into Bro core. A Xiron dialect may describe Assembly semantics, but Xiron-specific manifests and runtime conversion remain in the Xiron integration adapter.

## Lowering passes

A lowering pass transforms one verified representation into another. It declares required source dialects, produced target dialects, feature constraints, and diagnostics. Pass ordering must be deterministic. Pass pipelines must fail on unhandled operations rather than producing incomplete artifacts.

The current code has composition validation and compiler dispatch, not a full dialect registry or conversion pass manager. Those are v1 implementation tasks.

## Interoperability

A component boundary must declare a supported mechanism. Direct calls require a compatible ABI guarantee. Serialization requires a named format and versioned schema. Foreign-function calls require calling convention, ownership/lifetime, error, and memory rules.

A port name and scalar type alone do not make two languages interoperable.
