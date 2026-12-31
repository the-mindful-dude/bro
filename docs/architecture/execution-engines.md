# Execution Engines and Host Capabilities

Bro has an execution interface, but its current scope must be described accurately.

## Existing resource-plan engine

The bro-execution crate owns ExecutionEngine and ProviderExecutionEngine. This interface previews and executes serializable resource-operation plans defined by bro-provider.

It is independent from the language parser and compiler backend. A host can supply a different implementation without implementing Bro's ResourceProvider trait.

The built-in provider engine is one optional implementation. It performs complete provider/capability/request preflight before the first provider side effect.

## This is not a general program runtime

The current ExecutionEngine does not interpret common IR and does not load or execute CompilationArtifact values returned by CompilerBackend. Do not overload it with those responsibilities.

A future ProgramEngine or artifact execution contract must be designed separately. It should declare supported language editions/profiles, IR and dialect versions, artifact formats, target ABI, host capabilities, isolation guarantees, cancellation, deadlines, structured failures, progress, and event behavior.

## General-purpose program execution target

The proposed Bro language uses async functions, structured task groups, typed channels, cancellation, and bounded concurrency. These are language-level semantics, not instructions to use one particular runtime. A ProgramEngine descriptor must declare the async and task model it supports, including child-task joining, cancellation propagation, failure aggregation, channel behavior, and synchronization guarantees.

A host may replace the scheduler, allocator, interpreter, or artifact engine without changing source. A replacement is eligible only when it supports the selected language semantic profile and required IR/dialect/ABI contracts. Conformance tests must cover results, typed failures, cancellation, externally visible effects, and concurrency invariants.

Detached tasks, ambient I/O, and host permissions are not granted by a source-level async declaration. The host controls capabilities and any explicitly permitted detached-work service. The provider-operation ExecutionEngine remains separate from this future general-purpose ProgramEngine.

## Reliability semantics for a future ProgramEngine

A ProgramEngine descriptor must state the semantics it supports for resource cleanup, structured task scopes, cancellation, deadlines, and typed failures. Scheduler replacement is valid only when conformance tests establish the same observable language behavior. Cancellation is cooperative: descriptors must identify the points at which cancellation is observed and how blocking providers or foreign calls respond. A host must not advertise stronger interruption guarantees than its integrations provide.

Deadline measurement uses a monotonic time source. Child operations inherit the parent's remaining budget according to the language contract; a scheduler must not silently extend it. Timeouts, cancellation, known failure, and indeterminate external outcomes remain distinct. If a remote mutation may have committed before a timeout or disconnect, the engine preserves the unknown outcome for provider/application reconciliation.

The engine must not automatically retry an arbitrary failed mutation. Retry requires an explicit operation-level idempotency or reconciliation contract and a host policy that defines attempt limits, deadline, backoff, and jitter. A durable host such as Xiron may own workflow-level delivery and retry, but the Bro adapter must preserve provider identity and operation outcomes rather than claim exactly-once external effects.

Bro's runtime boundary should also allow opt-in instrumentation and controllable test services. A test engine may inject a virtual clock, deterministic scheduler, random source, or faulting provider. Production hosts are not required to use these facilities, and telemetry export remains host-selected.

## Compiler provider is not ProgramEngine

Compiler providers follow the [Bro Compiler Engine Protocol](compiler-engine-protocol.md). They consume verified ProgramIR and produce artifacts. They do not execute, deploy, or supervise the output. A ProgramEngine is a separate replaceable runtime contract that may interpret a supported verified IR or execute a compatible artifact.

Compiler-provider selection and ProgramEngine selection are independent. Every artifact must declare its target, ABI, format, and runtime requirements. The host checks that the selected ProgramEngine can execute that artifact before launch. Switching a compiler must not silently switch the runtime or claim that output formats are universally interchangeable.

A future ProgramEngine provider may itself use an out-of-process protocol, but it must not be treated as a compiler backend or inherit compiler-provider guarantees automatically.

## Host capability boundary

An engine may request host capabilities through explicit contracts. Potential capabilities include filesystem access, network access, process creation, secrets, environment variables, and clock/randomness. Permissions must be declared and enforced by the host; a language package cannot grant itself authority by writing a declaration.

Bro should not implement a mandatory scheduler, deployment system, durable workflow runtime, process supervisor, or worker lifecycle merely to support compiler portability. Those are host or separately justified product concerns.

## Provider relationship

A provider implements operations against one resource system. An engine chooses and applies execution policy. A provider is not an engine, and an engine is not required to use Bro's built-in provider registry.

The filesystem provider adapter remains in the CLI application because it delegates to CLI command managers and report semantics. Low-level filesystem operations are isolated in bro-filesystem.
