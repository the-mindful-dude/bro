# Bro Architecture

Bro is an independently implemented language and program infrastructure platform. It owns the contracts and infrastructure that let source languages describe programs, preserve their meaning in a common representation, and target interchangeable compiler implementations and execution hosts.

Bro is not a wrapper around LLVM, MLIR, Xiron, or a runtime. Those systems can be integrated behind explicit contracts where appropriate. Bro must implement and own its language frontends, language services, IR contracts, verification, transformation pipeline, registries, lowering contracts, and tooling.

## Architectural principles

1. One responsibility per package, with documented public contracts.
2. One way dependencies and no cross package access to private implementation.
3. Source syntax is separate from observable semantics.
4. Frontends are separate from common IR.
5. IR verification and lowering are separate from code generation.
6. Compiler backends produce artifacts. They do not execute them.
7. Execution engines are host selected and separate from compiler backends.
8. Resource providers implement resource capabilities. They do not own execution policy.
9. Runtime lifecycle, scheduling, deployment, and worker supervision are not implicit responsibilities of the language core.
10. Xiron is an integration target, not a dependency or privileged runtime.
11. Reliability is a language-level design concern, but stronger contracts, proofs, runtime assertions, instrumentation, and deterministic test services are opt-in.
12. The safe-language baseline is mandatory and backend-independent; optional assurance must report exactly what was checked and must not overstate proof.
13. Resource lifecycle, cancellation, and failure semantics are part of program meaning; host/runtime implementations must preserve them or reject unsupported programs.
14. Unknown external outcomes must remain distinct from definite failures; retries require an explicit idempotency or reconciliation contract.
15. Compiler engines are independent, installable providers behind BCEP; selection is external to .bro source.
16. Compiler providers consume verified ProgramIR and produce artifacts; ProgramEngine execution is a separate contract.
17. Protocol compatibility, not a shared native ABI or registration order, determines compiler-provider interoperability.
18. Isolation requirements, host capabilities, resource budgets, and execution backends are separate replaceable contracts; Bro owns their semantics, not a mandatory container runtime.

## The language to artifact path

A language frontend parses and analyses source, then lowers valid declarations into a structured representation. Bro verifies that representation and runs explicit lowering passes. A compiler backend consumes a supported representation and produces opaque, identified artifacts with diagnostics and provenance.

The current implementation has source-language services, a Bro-owned typed SSA ProgramIR subset with a verifier, a composition representation with typed component ports and explicit boundaries, an initial BCEP host registry, and a first-party portable-bytecode compiler provider. The default provider is an ordinary registered provider, not a privileged path. Language frontends expose an optional lowering hook; language profiles resolve exact language and dialect dependencies and verify lowered ProgramIR against the selected dialect registry. The existing command-oriented frontend and command schemas serve the resource CLI; they are not the general-purpose Bro grammar and do not yet lower general-purpose programs. Keep that CLI compatibility surface separate from the future general-purpose frontend rather than extending command syntax into the language. The separation and migration are tracked in [issue #15](https://github.com/the-mindful-dude/bro/issues/15). Schema-1 ProgramIR includes versioned dialect operations, declared function-effect upper bounds, transitive effect checks across direct calls, and a verified pass manager with same-block constant folding. Dialect conversion, effect inference/polymorphism, cross-language gRPC bindings/host, package-based provider installation, independent external providers, native toolchain adapters, a general-purpose frontend-to-ProgramIR pipeline, linker, artifact cache, and a general program engine remain v1 implementation work.

The compiler-host currently has opt-in process containment for supervised BCEP providers: process-group cleanup, clean environments, kernel resource limits, Landlock filesystem confinement, delegated cgroup v2 budgets, Linux UID/GID dropping, and Linux network-namespace isolation. These controls are host-selected and fail closed when a requested policy cannot be established. They are still an incomplete provider sandbox (for example, syscall filtering, mount/user/PID namespaces, endpoint allowlisting, and further escape/cleanup validation remain open under [issue #16](https://github.com/the-mindful-dude/bro/issues/16)). They do not execute or sandbox general-purpose Bro functions. A separate ProgramEngine isolation contract and replaceable OS/WASM/OCI/microVM providers are planned under [issue #17](https://github.com/the-mindful-dude/bro/issues/17).

## Distinct execution concerns

Bro currently has an execution interface for serializable resource operation plans. That is not a general program runtime and does not execute the opaque artifacts produced by the compiler backend interface. A future program engine must be a separately specified contract.

The built in filesystem CLI is a host application that consumes reusable packages and registers a filesystem resource provider. The application is not imported by the language or IR packages.

## Design documents

[Bro Vision](../VISION.md)

[Workspace and package map](workspace.md)

[Dependency and contract boundaries](boundaries.md)

[Common IR and dialect design](common-ir.md)

[Language packages](language-packages.md)

[Language syntax and user-facing design](../language-design.md)

[General-purpose language specification](../language-specification.md)

[Command language and execution flow](command-flow.md)

[Compiler backends and artifacts](compiler-backends.md)

[Bro Compiler Engine Protocol](compiler-engine-protocol.md)

[Execution engines](execution-engines.md)

[Stable language portability](language-portability.md)

[Xiron integration boundary](xiron-integration.md)

## Implementation status

The public library, source language service, composition representation, compiler registry, resource contract, provider registry, provider operation engine, and filesystem CLI exist in the inspected implementation. They are isolated into workspace packages.

The next major work is to implement the general-purpose language contract in [the language specification](../language-specification.md), connect its frontend to verified ProgramIR, complete BCEP with generated bindings and a supervised process host, implement provider installation and independent cross-language providers, connect the general-purpose frontend to ProgramIR, and implement a distinct ProgramEngine for the shipped portable artifact. Ownership/borrowing, async state machines, concurrency, host capability checks, and language-profile extensions must be represented and verified before the language is described as production-ready. The current composition compiler interface still consumes composition components with source text; it is not yet the ProgramIR compiler path. Provider and resource integrations remain one capability of the wider platform, not its defining scope.
