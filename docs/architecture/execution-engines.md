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

## Implemented host-owned isolation contract

The standalone `isolation` crate now owns the first version of the replaceable isolation-provider contract. It is deliberately separate from `execution` (resource-operation plans) and `compiler-host` (BCEP build-provider processes).

The v1 contract includes versioned provider descriptors, platform declarations, host-defined profile/version descriptors, guarantee negotiation, validated serialized input/output envelopes, host-defined resource budgets, and an execution-session lifecycle (execute, cooperative cancel, terminate). Provider selection remains host policy; source-level requirements cannot select a runtime or grant capabilities. The registry rejects unsupported profiles and missing guarantees before provider preparation. It also rejects and terminates a prepared session when the provider's actual guarantee declaration is weaker than the requested guarantees. The `HostIsolationPolicy` resolver now maps source-level minimum profile requests onto host-configured profiles, enforces the host default as a floor, chooses the least-strength configured profile whose guarantees include both the host default and requested minimum, and injects provider selection and resource budgets from trusted host configuration. Session wrappers enforce input/output byte budgets, reject use after cancellation or termination, make termination idempotent, and attempt cleanup on drop.

The contract is an interface, not a sandbox implementation or proof of provider trustworthiness. Descriptors and returned guarantees are provider claims; hosts must authorize implementations and run conformance/adversarial suites. Native OS, WASM, OCI, microVM, and remote adapters can implement the same contract. ProgramEngine integration, concrete providers, capability transfer, nested-boundary semantics, and production conformance remain separate work.

## Compiler provider is not ProgramEngine

Compiler providers follow the [Bro Compiler Engine Protocol](compiler-engine-protocol.md). They consume verified ProgramIR and produce artifacts. They do not execute, deploy, or supervise the output. A ProgramEngine is a separate replaceable runtime contract that may interpret a supported verified IR or execute a compatible artifact.

Compiler-provider selection and ProgramEngine selection are independent. Every artifact must declare its target, ABI, format, and runtime requirements. The host checks that the selected ProgramEngine can execute that artifact before launch. Switching a compiler must not silently switch the runtime or claim that output formats are universally interchangeable.

A future ProgramEngine provider may itself use an out-of-process protocol, but it must not be treated as a compiler backend or inherit compiler-provider guarantees automatically.

## Host capability boundary

An engine may request host capabilities through explicit contracts. Potential capabilities include filesystem access, network access, process creation, secrets, environment variables, and clock/randomness. Permissions must be declared and enforced by the host; a language package cannot grant itself authority by writing a declaration.

## Isolation is a separate execution contract

Sandboxing is a first-class Bro platform concern, but it is not the same thing as the existing resource-plan engine, compiler-provider supervision, or a particular container runtime. The current `compiler-host` containment policies apply to supervised BCEP compiler processes only. They do not execute arbitrary Bro functions, and they must not be presented as a general-purpose program sandbox.

A future general-purpose `ProgramEngine` must accept a host-validated isolation requirement for each execution boundary. Keep four concerns independent:

- **Isolation profile:** the minimum security boundary requested by the program, such as a host-defined `restricted` or `untrusted` profile. The profile is a policy identifier, not a promise that every host provides identical kernel primitives.
- **Capabilities/effects:** the operations the program may perform, such as filesystem, network, process, or secret access. The host grants concrete authority independently of the isolation profile.
- **Resource budgets:** CPU, memory, wall-clock time, process/thread count, workspace storage, output size, and other quotas. Budgets are host-enforced and inherited or bounded across child execution.
- **Execution provider:** the replaceable implementation that realizes the requested guarantees, for example an OS sandbox, WASM runtime, OCI container runtime, or microVM service.

The language may request a minimum isolation profile, but source code cannot select a trusted backend, grant capabilities, weaken a host policy, or provide its own privileged sandbox configuration. A deployment may strengthen the requested boundary, never silently weaken it. If the host cannot satisfy a required profile, it rejects execution before running the function; it must not fall back to ordinary in-process execution.

## Function and task isolation semantics

The initial language-level boundary should apply to an explicit asynchronous execution unit, not pretend that any ordinary synchronous function can transparently move into another process or machine. A function selected for isolated execution must have a well-defined call boundary. Values crossing it must satisfy a versioned serialization/ABI contract; borrowed references, stack addresses, unbounded closures, and implicit shared mutable state cannot cross. Captures, resource handles, and capabilities must be passed through explicit, validated boundary contracts.

The ProgramEngine contract must define input/output encoding, typed failure mapping, cancellation and deadline propagation, child-task joining, resource-budget inheritance, observable effects, and cleanup when the worker exits or is terminated. Nested isolated calls must have explicit inheritance/override rules. Unsupported types, effects, or lifecycle guarantees are rejected during verification or host preflight rather than being silently copied or executed with weaker semantics.

The first implementation should support explicit async task/function boundaries with serializable inputs and outputs. In-process calls remain ordinary calls unless an isolation boundary is declared and verified. Bro should not promise transparent isolation for arbitrary references, callbacks, FFI state, or synchronous call stacks.

## Replaceable sandbox and container providers

Bro should own the isolation policy model, provider contract, capability negotiation, lifecycle semantics, and conformance suite—not embed a mandatory Docker daemon or implement an OCI engine. A built-in OS sandbox provider can cover supported local platforms; optional adapters can target WASM runtimes, OCI-compatible runtimes (including Docker- or Podman-managed environments), and stronger microVM/external isolation services. Third-party providers implement the same host-owned contract and advertise their actual guarantees and platform requirements.

A container is one possible execution backend, not a synonym for a security sandbox. Container configuration must be host-controlled, with explicit image identity/digest, mounts, network policy, user identity, resource budgets, and runtime trust. A container provider must not claim isolation properties it cannot enforce. WASM and microVM providers similarly declare their boundary and host-call capabilities.

The compiler-provider supervisor and general-purpose ProgramEngine may reuse low-level isolation adapters, but they remain separate consumers with separate lifecycle and protocol contracts. A compiler provider is build infrastructure; an isolated Bro function is a program workload. Xiron may schedule and durably orchestrate isolated workloads, while Bro defines the program boundary and the selected provider enforces it. Xiron is not a mandatory sandbox dependency.


Bro should not implement a mandatory scheduler, deployment system, durable workflow runtime, process supervisor, or worker lifecycle merely to support compiler portability. Those are host or separately justified product concerns.

## Provider relationship

A provider implements operations against one resource system. An engine chooses and applies execution policy. A provider is not an engine, and an engine is not required to use Bro's built-in provider registry.

The filesystem provider adapter remains in the CLI application because it delegates to CLI command managers and report semantics. Low-level filesystem operations are isolated in bro-filesystem.


## First-party native isolation provider

The `isolation-native` crate implements the v1 provider contract on Linux. It starts a fresh process group for each invocation, installs Landlock before executing the configured worker, gives the worker a private per-invocation workspace, applies CPU/address-space limits and a monotonic wall deadline, bounds stdin/stdout/stderr handling, installs a narrow seccomp filter that blocks `setpgid`/`setsid` escape attempts, and kills the worker process group on timeout or output overflow. The environment is cleared and rebuilt from host configuration.

The provider requires Landlock ABI v1+ at construction and advertises only `ProcessBoundary`, `FilesystemConfinement`, and `ResourceLimits`. Workers inherit the supervisor's UID/GID; this is not a distinct Unix identity, so deployments must run Bro under a dedicated service account and must not share that account with sensitive host processes. Same-UID signaling and IPC are not isolated. It does not claim network isolation, a distinct non-root execution identity, a general seccomp syscall policy, aggregate workspace quotas, or container/VM isolation. The narrow seccomp filter is only a process-group cleanup safeguard. The synchronous session interface can observe cancellation between invocations but cannot interrupt an in-flight call. Workspace-byte budgets and sub-second CPU budgets are rejected rather than approximated. The worker protocol is serialized stdin/stdout; each invocation starts a new process and shares no process-local state.


### Native worker execution identity

`isolation-native` now supports an optional host-owned `ProviderExecutionIdentity`. It preflights a root supervisor and effective `CAP_SETGID`, `CAP_SETUID`, and `CAP_SETPCAP`; assigns the private workspace to the target UID/GID; clears ambient capabilities and the capability bounding set; clears supplementary groups by default; applies GID/UID; and explicitly clears effective, permitted, and inheritable capability sets before executing the worker. The provider advertises the contract's `NonRootIdentity` guarantee only when this mode is active. A failed capability probe or transition fails closed. This mode is opt-in and does not claim user/mount/PID namespaces, cgroup aggregate quotas, or network isolation.


### Native aggregate resource budgets

The native provider can optionally use a host-delegated cgroup v2 parent. Each invocation gets its own cgroup; the provider writes the effective memory budget to `memory.max`, disables swap, enables group OOM handling, writes an optional host-configured aggregate CPU quota/period to `cpu.max`, and writes the effective process/thread ceiling to `pids.max` when requested. The child joins through a pre-opened `cgroup.procs` descriptor in `pre_exec`, before Landlock, seccomp, identity reduction, or untrusted execution. Completion, timeout, and output-overflow paths kill the cgroup and wait for `populated 0` before removal. Controller availability and delegation are preflighted; there is no silent fallback to per-process rlimits when a configured cgroup cannot be used.

Without cgroup v2, the native provider's address-space and CPU-time rlimits are per-process. The optional `cpu.max` bandwidth policy is a distinct aggregate ceiling and requires the delegated CPU controller. These controls must not be conflated or described as interchangeable. Network isolation remains a separate control; workspace-byte quotas are enforced only when the host configures the quota-backed tmpfs workspace described below.


### Native Linux provider network boundary

The first-party `isolation-native` provider supports an opt-in network-deny mode. When enabled, the child enters a fresh Linux network namespace in its pre-exec phase. Namespace creation is fail-closed; the worker does not inherit the supervisor's interfaces or routes and no network attachment is configured. The provider reports the selected mode in its feature descriptor. This is not endpoint allowlisting or controlled network access. The default remains inherited networking for compatibility, so hosts that execute untrusted code must explicitly enable network isolation or enforce an equivalent deployment-level policy. The kernel-backed namespace identity test is opt-in via `BRO_TEST_NETWORK_NAMESPACE=1` because CI runners may prohibit namespace creation.


### Native Linux PID namespace boundary

The native provider can optionally place each worker in a fresh PID namespace using `CLONE_NEWPID`. Because `unshare(CLONE_NEWPID)` affects future children rather than the calling task, the pre-exec supervisor forks a namespace-init worker; that worker becomes PID 1 while the original host-visible child remains the process-group leader and mirrors the worker's exit status. Namespace creation is fail-closed. No namespace-specific procfs is mounted automatically; the feature must not be interpreted as a complete container or mount namespace implementation. The kernel-backed test is opt-in via `BRO_TEST_PID_NAMESPACE=1`.


### Native private mount namespaces and bounded workspaces

The native provider optionally enters a new mount namespace and applies recursive private propagation before worker execution. This prevents mount events initiated by the worker from propagating into the host or sibling namespaces. An optional per-invocation tmpfs workspace is mounted inside that namespace with `nosuid,nodev,noexec`, explicit `size` and `nr_inodes` limits, mode 0700, and ownership matching the selected worker identity (or supervisor identity). These are kernel-enforced aggregate byte and inode ceilings across the worker process tree. A request-level `ResourceBudget.workspace_bytes` ceiling further reduces the configured tmpfs byte limit; requesting a workspace-byte budget without configured tmpfs is rejected.

Landlock is applied using a descriptor opened after the tmpfs mount, and the child changes directory onto the mounted filesystem before the worker starts. This avoids granting access to the covered host directory instead of the new mount. Namespace and mount failures are fail-closed. The feature descriptor distinguishes private mount namespaces and quota-backed tmpfs from inherited mount namespaces and ordinary host workspaces.

The mount namespace and tmpfs tests are opt-in (`BRO_TEST_MOUNT_NAMESPACE=1`, `BRO_TEST_TMPFS=1`) because CI environments commonly deny `CLONE_NEWNS` or mount privileges. This does not yet provide a private PID-aware procfs mount, a user namespace, or a complete container boundary.
