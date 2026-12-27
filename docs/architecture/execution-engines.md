# Execution Engines and Host Capabilities

<p align="center">
  <img src="assets/boundaries.svg" alt="Compiler, provider, and execution engine responsibilities remain independent" width="100%">
</p>

Bro has an execution interface, but its current scope must be described accurately.

## Existing resource-plan engine

The bro-execution crate owns ExecutionEngine and ProviderExecutionEngine. This interface previews and executes serializable resource-operation plans defined by bro-provider.

It is independent from the language parser and compiler backend. A host can supply a different implementation without implementing Bro's ResourceProvider trait.

The built-in provider engine is one optional implementation. It performs complete provider/capability/request preflight before the first provider side effect.

## This is not a general program runtime

The current ExecutionEngine does not interpret common IR and does not load or execute CompilationArtifact values returned by CompilerBackend. Do not overload it with those responsibilities.

A future ProgramEngine or artifact execution contract must be designed separately. It should declare supported IR/artifact versions, dialects, host capabilities, isolation guarantees, cancellation, deadlines, structured failures, progress, and event behavior.

## Host capability boundary

An engine may request host capabilities through explicit contracts. Potential capabilities include filesystem access, network access, process creation, secrets, environment variables, and clock/randomness. Permissions must be declared and enforced by the host; a language package cannot grant itself authority by writing a declaration.

Bro should not implement a mandatory scheduler, deployment system, durable workflow runtime, process supervisor, or worker lifecycle merely to support compiler portability. Those are host or separately justified product concerns.

## Provider relationship

A provider implements operations against one resource system. An engine chooses and applies execution policy. A provider is not an engine, and an engine is not required to use Bro's built-in provider registry.

The filesystem provider adapter remains in the CLI application because it delegates to CLI command managers and report semantics. Low-level filesystem operations are isolated in bro-filesystem.
