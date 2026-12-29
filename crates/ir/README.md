# ir

Owns Bro's versioned semantic ProgramIR, typed values and operations, control-flow representation, source provenance, canonical serialization, and deterministic verification.

This crate is deliberately independent of source-language syntax, composition graphs, compiler toolchains, resource providers, Xiron, and runtime lifecycle. Frontends lower analyzed source into this representation; compiler passes consume verified modules and produce other explicitly versioned representations or artifacts.

## Initial supported subset

- Modules with stable IDs and named functions.
- Function signatures with primitive and namespaced named types.
- SSA values, typed block parameters, constants, integer/floating addition, equality, and direct calls.
- Explicit branch, conditional branch, and return terminators.
- Source spans on functions, blocks, instructions, and terminators.
- Function-wide SSA identity uniqueness and explicit edge arguments for values crossing basic-block boundaries.
- Verification of symbol uniqueness, block/value identity, SSA use-before-definition, operand/result types, call signatures, branch arguments, and return types.
- Versioned JSON serialization and deterministic serialization of a fixed in-memory module.

The schema-1 operation semantics are explicit: `i64` addition wraps modulo 2^64; `f64` operations use IEEE-754 binary64; equality is defined for booleans, integers, floats, and exact UTF-8 string contents (floating equality follows IEEE ordered equality, so NaN is never equal and signed zero compares equal). Opaque named types do not gain equality implicitly. Direct calls resolve by unique function name within the same module. Values are function-unique SSA identities and may cross blocks only through explicit block arguments.

Unknown operations are not representable as core operations; dialect extension and conversion contracts are a later, separately versioned layer. The initial verifier does not claim whole-program type inference, memory safety, effect analysis, or optimization.

Run `cargo test -p ir`.
