# Crate Boundaries and Contracts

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

A language frontend owns how authored text becomes structured, validated meaning. A compiler provider receives verified Bro ProgramIR through BCEP, advertises the semantic/IR/target capabilities it supports, and returns artifacts plus diagnostics. It may be implemented in any language that conforms to the published binding. A provider must not redefine language semantics, execute artifacts, or silently discard unsupported operations. Provider selection belongs to project/build/host configuration, not .bro source. Compilation must not execute artifacts.

The common IR must preserve effects, types, interfaces, source origin, and semantics required by a selected lowering. When a target cannot represent a required feature, lowering must fail explicitly.

## Command-language and CLI boundary

The current command schemas, command catalog, command invocation model, and resource-command parser are part of the existing CLI-facing surface. They describe operations offered by the resource-oriented CLI; they are not the grammar or semantic model for general-purpose `.bro` programs. The current placement of these APIs in the `language` crate is transitional and must not be treated as a reason to couple the future general-purpose frontend to command-specific types.

Keep resource descriptors, provider capabilities, operation plans, resource execution engines, persistence adapters, and optional Xiron integrations reusable independently of command syntax. During migration, preserve the existing CLI behavior and its OS-native path boundary. Extract command-specific parsing and dispatch only after the dependency graph and public consumers are understood; do not delete the current CLI surface as part of this boundary decision. See [command execution flow](command-flow.md) and [issue #15](https://github.com/the-mindful-dude/bro/issues/15).

## Reliability and assurance boundary

The language owns the semantics that safe code depends on: types, ownership, borrowing, declared effects, resource lifetime rules, and structured task behavior. These rules are enforced consistently by compatible compilers and engines.

Additional contracts, proof-oriented analysis, runtime assertions, tracing, deterministic test services, and durable execution are opt-in. Their implementation may belong to the frontend, compiler, verifier, standard library, test engine, or host integration, but the boundary must be explicit. A host or backend must not silently enable expensive behavior, weaken a declared contract, or report a runtime assertion as a static proof.

Resource types and providers must document lifecycle and failure semantics. Local scope cleanup does not imply that a remote operation committed or rolled back. An operation whose external result is uncertain must preserve that uncertainty for reconciliation. Retry orchestration belongs to an explicit operation policy or the owning runtime; it must not be inferred from a generic error alone.

Cancellation and deadlines cross runtime boundaries only to the extent that the scheduler and provider cooperate. Their descriptors and conformance tests must state the supported observation points and blocking-call limitations. A cancellation request is not evidence that arbitrary foreign code stopped or that a remote side effect was undone.

## Isolation and execution boundary

Bro owns the language-level isolation requirement, the host-facing isolation/provider contract, capability and resource-policy negotiation, and the conformance rules that determine whether an execution provider satisfies a requested boundary. A selected host/provider owns the actual OS sandbox, WASM runtime, OCI container, microVM, or remote worker implementation. Bro core must not embed a mandatory container daemon or make one backend part of source-language semantics.

Keep these contracts distinct: isolation profile (minimum boundary), effects/capabilities (permitted operations), resource budgets (quantitative limits), and provider/backend (mechanism). A source annotation may request isolation but cannot grant authority, choose an implicitly trusted runtime, or override host policy. The host fails closed when it cannot meet a required profile.

The current compiler-host process-containment implementation is scoped to supervised BCEP compiler providers. It is not a general ProgramEngine and does not sandbox arbitrary Bro functions. Future function isolation belongs to the separate ProgramEngine contract and must define serialization, explicit capability transfer, cancellation/deadline propagation, failure mapping, resource inheritance, and nested-boundary semantics. The first boundary should be an explicit asynchronous execution unit; borrowed references and implicit process-local state cannot cross it.

Reusable low-level isolation adapters may serve both compiler-host and ProgramEngine, but neither consumer inherits the other's guarantees automatically. Xiron may orchestrate durable execution of isolated workloads; it does not own Bro's language or provider contract and is not required for local isolation.

## Integration contract

Xiron-specific schemas and runtime concepts remain outside Bro core. An Xiron adapter may consume Bro's language and IR APIs, then emit a versioned Xiron manifest. Xiron validates and compiles that manifest using its own implementation.

## Change checklist

Before adding or moving logic, identify its owner, public inputs and outputs, allowed dependencies, failure model, tests, README, architecture references, and TODO/issue impact. If a proposed change crosses boundaries, create or update an adapter contract rather than merging implementations.
