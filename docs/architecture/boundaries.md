# Crate Boundaries and Contracts

<p align="center">
  <img src="assets/boundaries.svg" alt="One-way public-contract dependencies between Bro crates" width="100%">
</p>

The architecture is a directed graph. A crate may depend on another crate's documented public API, but it must not know how the dependency implements that API. Private fields and modules remain owned by their crate.

## Allowed dependency direction

~~~text
bro-resource
    ↑
    ├── bro-language
    └── bro-provider
             ↑
        bro-execution

bro-diagnostics       bro-config       bro-filesystem
      ↑                   ↑                  ↑
      └──────────────── apps/bro-cli ────────┘

bro-core (public bro facade) re-exports:
    bro-language, bro-resource, bro-provider,
    bro-execution, bro-diagnostics
~~~

The CLI application is allowed to depend on reusable crates. No reusable crate may depend on the CLI application. Place adapters in the application or in a separately owned integration crate rather than adding reverse dependencies.

## Contract ownership

- A public type has one authoritative crate owner.
- Cross-crate communication uses public types and documented functions or traits.
- Do not reach into another crate's source directory or copy its private implementation.
- Do not redefine a contract merely to avoid a dependency.
- Avoid shared mutable global registries. Registries belong to an explicitly configured host or immutable language profile.
- Keep dependencies acyclic. Cargo compilation order should reflect architecture, not hide circular responsibility.

## Resource contract

bro-resource owns a versioned descriptor. A resource identity is not necessarily a path. A location is opaque and may be a URI, database key, queue address, or provider-specific locator. Only the owning provider may interpret it.

Provider-specific content bytes belong in explicit payloads, not in generic attributes. Provider metadata, resource attributes, and command presentation metadata are separate concepts.

## Provider and engine contract

A provider advertises operations and validates requests. An execution engine decides how to validate, preview, and execute a plan. A host may replace the engine without implementing the provider trait.

The current engine contract executes resource-operation plans. It is not the future engine contract for interpreting semantic IR or loading compiled artifacts.

## Language and compiler contract

A language frontend owns how authored text becomes structured, validated meaning. A compiler backend receives a verified representation it advertises support for and returns artifacts plus diagnostics. A compiler backend must not start processes or execute artifacts as a side effect of compilation.

The common IR must preserve effects, types, interfaces, source origin, and semantics required by a selected lowering. When a target cannot represent a required feature, lowering must fail explicitly.

## Integration contract

Xiron-specific schemas and runtime concepts remain outside Bro core. An Xiron adapter may consume Bro's language and IR APIs, then emit a versioned Xiron manifest. Xiron validates and compiles that manifest using its own implementation.

## Change checklist

Before adding or moving logic, identify its owner, public inputs and outputs, allowed dependencies, failure model, tests, README, architecture references, and TODO/issue impact. If a proposed change crosses boundaries, create or update an adapter contract rather than merging implementations.
