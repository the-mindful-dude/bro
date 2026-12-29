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

## The language to artifact path

A language frontend parses and analyses source, then lowers valid declarations into a structured representation. Bro verifies that representation and runs explicit lowering passes. A compiler backend consumes a supported representation and produces opaque, identified artifacts with diagnostics and provenance.

The current implementation has source-language services, a Bro-owned typed SSA ProgramIR subset with a verifier, a composition representation with typed component ports and explicit boundaries, and an initial compiler backend registry. Language frontends now have an explicit lowering hook, and the language profile verifies emitted ProgramIR before exposing it to downstream compiler work. The built-in command frontend does not yet lower general-purpose programs. Versioned dialect operation registration and declared effect checking are implemented in the schema-1 IR. A verified IR pass manager and constant-folding pass are now implemented. Dialect conversion, effect inference/polymorphism, production toolchain adapters, linker, artifact cache, and a general program engine remain v1 implementation work.

## Distinct execution concerns

Bro currently has an execution interface for serializable resource operation plans. That is not a general program runtime and does not execute the opaque artifacts produced by the compiler backend interface. A future program engine must be a separately specified contract.

The built in filesystem CLI is a host application that consumes reusable packages and registers a filesystem resource provider. The application is not imported by the language or IR packages.

## Design documents

[Workspace and package map](workspace.md)

[Dependency and contract boundaries](boundaries.md)

[Common IR and dialect design](common-ir.md)

[Language packages](language-packages.md)

[Command language and execution flow](command-flow.md)

[Compiler backends](compiler-backends.md)

[Execution engines](execution-engines.md)

[Stable language portability](language-portability.md)

[Xiron integration boundary](xiron-integration.md)

## Implementation status

The public library, source language service, composition representation, compiler registry, resource contract, provider registry, provider operation engine, and filesystem CLI exist in the inspected implementation. They are isolated into workspace packages.

The next major work is implementing dialect conversion and a verified lowering pipeline, then adding an independently authored general-purpose frontend that lowers to ProgramIR and a real optional compiler backend. Provider and resource integrations remain one capability of the wider platform, not its defining scope.
