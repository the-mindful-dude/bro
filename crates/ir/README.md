# ir

Owns Bro's versioned semantic ProgramIR, typed values and operations, control-flow representation, source provenance, canonical serialization, and deterministic verification.

This crate is deliberately independent of source-language syntax, composition graphs, compiler toolchains, resource providers, Xiron, and runtime lifecycle. Frontends lower analyzed source into this representation; compiler passes consume verified modules and produce other explicitly versioned representations or artifacts.

## Initial supported subset

- Modules with stable IDs and named functions.
- Function signatures with primitive and namespaced named types.
- SSA values, typed block parameters, constants, integer/floating addition, equality, and direct calls.
- Explicit branch, conditional branch, and return terminators.
- Source spans on functions, blocks, instructions, and terminators.
- Verification of symbol uniqueness, block/value identity, SSA use-before-definition, operand/result types, call signatures, branch arguments, and return types.
- Versioned JSON serialization and deterministic serialization of a fixed in-memory module.

Unknown operations are not representable as core operations; dialect extension and conversion contracts are a later, separately versioned layer. The initial verifier does not claim whole-program type inference, memory safety, effect analysis, or optimization.

Run `cargo test -p ir`.
