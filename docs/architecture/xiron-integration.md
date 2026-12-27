# Xiron Assembly Integration Boundary

<p align="center">
  <img src="assets/xiron-adapter.svg" alt="Bro and Xiron connected through an independent versioned manifest adapter" width="100%">
</p>

Xiron is an important integration target for Bro, but neither project should depend on the other's internal implementation.

Xiron already accepts multiple authoring frontends. Its YAML and TypeScript builders both produce a canonical Assembly manifest. Xiron then applies common identity/canonicalization rules, compiles the manifest into its runtime Assembly model, resolves executors, builds the execution plan, and runs it through Xiron Engine.

Bro should add an independently maintained Assembly frontend to that authoring boundary.

## Ownership

Bro owns the language package, grammar, AST, diagnostics, semantic validation, and lowering code needed to emit a supported Xiron Assembly definition.

Xiron owns the canonical manifest contract, manifest validation/canonicalization, runtime Assembly types, executor resolution, planner, engine, providers, and runtime lifecycle.

The adapter owns translation between Bro's Assembly-language representation and the versioned Xiron manifest. It must not make Bro core import Xiron types or make Xiron runtime import Bro internals.

## Integration path

The preferred initial connection is a versioned JSON artifact:

~~~text
Assembly source
    |
    v
Bro Assembly frontend
    |
    v
Bro-owned Assembly AST and validation
    |
    v
Versioned Xiron manifest artifact (JSON)
    |
    v
Xiron builder/adapter
    |
    v
Existing Xiron manifest and compiler pipeline
    |
    v
Existing Xiron Engine
~~~

An external Bro compiler executable invoked by an Xiron Builder is a practical first adapter. It avoids introducing Rust-Go FFI without a demonstrated need. The adapter should pin Bro's compiler version and validate the emitted manifest using Xiron's existing code.

## Semantic preservation

The frontend must preserve all declarations with execution meaning: assembly identity ownership, parameters, results, required/nullable port states, typed capability ports, structured value references, bindings, executor identity, runtime configuration, and supported validation rules.

A declaration that cannot be represented by the targeted Xiron manifest version must fail with a source-aware diagnostic. It must never be silently omitted.

## Xiron changes that may be needed

Xiron's Builder registry is a useful extension point, but its current language resolver recognizes a fixed YAML/TypeScript set and hard-codes entry conventions. A complete integration will need an injectable or open language registry and an adapter registration path.

These changes belong in Xiron. Bro should not duplicate its manifest compiler, runtime planner, executor registry, or runtime semantics.

## Independence test

A valid integration must demonstrate that Bro can build the Assembly manifest without linking to Xiron runtime internals; Xiron can validate and compile the artifact without importing Bro implementation crates; the same Assembly authored in Bro and an existing Xiron frontend has equivalent declared contracts and observable runtime behavior; and Bro remains useful when Xiron is not installed.
