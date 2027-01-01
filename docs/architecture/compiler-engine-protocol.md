# Bro Compiler Engine Protocol

**Status:** Partially implemented. The host-side Rust contract models, deterministic provider registry, artifact SHA-256 validation, first-party portable-bytecode provider, generated Rust protobuf bindings, gRPC service adapter, standalone provider host, and remote `CompilerEngine` client adapter are implemented. Non-loopback standalone listeners require mutual TLS; remote clients enforce HTTPS certificate verification, provider identity authorization, and optional version/descriptor pins. The remote adapter performs descriptor negotiation, bounded compilation, event/terminal validation, structured diagnostic mapping, and cooperative cancellation. Live TCP and generated-certificate integration tests cover successful compilation, provider-side preflight failure, cancellation propagation, mutual-TLS negotiation/compilation, and rejection of invalid client/server identities. The `compiler-host` library provides supervised external-provider process management with startup negotiation, Health readiness, child ownership/reaping, periodic monitoring, bounded restart/backoff on process and recoverable Health failures, and stable registry-facing provider handles. Remaining work includes checked-in cross-language bindings and conformance, package installation/selection, a general-purpose frontend-to-ProgramIR path, a production ProgramEngine, certificate lifecycle/workload identity, and endpoint allowlisting, mount/user namespaces, and stronger syscall allowlisting.

## Purpose

Bro's compiler implementation must be replaceable independently of the source language. A developer writes a program against a defined Bro edition and semantic contract. A compiler provider consumes verified Bro ProgramIR and produces artifacts. Another conforming provider can replace it without rewriting the program's .bro source.

A provider may be written in Rust, Go, C++, Java, C#, Python, or another language capable of implementing the published protocol binding. Internally it may use LLVM, MLIR, GCC, a vendor toolchain, or its own code generator. Those choices belong to the provider, not to the Bro source program.

The protocol makes compiler implementations independently maintained, installable, discoverable, selectable, and testable. It does not promise that every provider can compile every program or target. Compatibility is explicit and verified before compilation.

## Core separation

Bro must keep these responsibilities separate:

- The language frontend owns source syntax, parsing, name resolution, type checking, and lowering into Bro's semantic representation.
- Bro's IR and verifier own the canonical semantic contract presented to a compiler provider.
- A compiler engine provider owns target-specific lowering, code generation, and artifact production for the capabilities it advertises.
- The host owns provider installation, trust, selection, process lifecycle, sandboxing, configuration, and deployment.
- A ProgramEngine or artifact runtime owns execution. A compiler provider does not execute or deploy its artifacts.

A provider receives verified ProgramIR and exact contract requirements. It must not need to parse original Bro source or redefine Bro language semantics. It cannot weaken ownership, type, effect, cancellation, resource, or failure guarantees.

A compiler provider is not a ProgramEngine. Selecting a new compiler does not implicitly select a new runtime. The generated artifact must declare its target ABI, artifact format, runtime requirements, and supported execution environments. The host rejects an incompatible compiler/runtime combination.

## Source independence and provider selection

Compiler selection must never be encoded as a vendor-specific keyword, compiler name, or implementation language in ordinary .bro source.

A project may use the host's default compiler provider, declare a preferred provider in the existing bro.toml manifest, or let CI/deployment configuration select a compatible provider. A command-line override may test or compare another provider. A project manifest can pin a provider package, while bro.lock records its exact version and integrity digest.

A proposed workflow is:

~~~sh
bro add acme/compiler-native
bro compiler use acme/compiler-native
bro build
bro build --compiler acme/compiler-alternative
~~~

These command names describe the intended user experience; they are not implemented CLI commands.

A corresponding manifest sketch is:

~~~toml
[package]
name = "billing"
version = "0.1.0"
edition = "1"

[dependencies]
acme_compiler_native = "1"
acme_compiler_alternative = "1"

[compiler]
provider = "acme/compiler-native"
~~~

This is illustrative metadata, not a frozen package-manager schema. The important constraints are:

- The provider is an ordinary package dependency, not a separate plugin registry or second lockfile.
- Multiple providers may be available to one project, but selection is explicit and deterministic.
- A host or command-line override is visible in build provenance.
- Provider registration order must never decide which compiler is used.
- Switching providers must not require editing application source. A project preference may change bro.toml; host-level selection may leave the manifest unchanged.
- Compiler selection is a build/host concern, not a source-language semantic choice.

## Protocol identity and wire contract

The project-level protocol is named the **Bro Compiler Engine Protocol (BCEP)**. The initial normative service schema is checked in at [`proto/bcep/v1/compiler.proto`](../../proto/bcep/v1/compiler.proto).

BCEP defines a versioned, language-neutral service contract. Its first normative wire binding should use Protocol Buffers as the schema language and gRPC over HTTP/2 as the transport. This provides generated client/server interfaces, typed messages, streaming for artifacts and progress, and implementations across multiple programming languages.

The protocol contract is owned by Bro. gRPC and Protocol Buffers are the initial wire technologies, not the definition of Bro language semantics. The protocol document, schema, generated bindings, and conformance fixtures must be versioned together. A later transport binding may be added only if it implements the same BCEP semantics and passes the same conformance suite.

The preferred third-party provider boundary is an out-of-process service. This avoids requiring a stable Rust dynamic-library ABI or shared native object layout. The current Rust `CompilerEngine` trait is an in-process adapter for native providers, not the cross-language protocol. It must preserve the same logical descriptor, request, response, capability, artifact, and diagnostic semantics as the protobuf service. The shipped default compiler uses this same adapter and registry; it has no privileged compilation path. Rust gRPC bindings are generated at build time from the normative schema. The service adapter delegates to the same explicit provider registry and validates incoming ProgramIR through the existing host contract. A standalone compiler-host executable exposes the shipped default provider and requires mutual TLS before non-loopback binding. A reusable remote-provider client adapter now exists: it connects to a BCEP endpoint, negotiates and validates the descriptor, and implements the same synchronous `CompilerEngine` trait used by native providers. Its request path enforces deadlines, bounded artifact sizes, terminal-event presence, provider/request identity, and structured diagnostic mapping. A live gRPC integration test exercises the adapter against the shipped provider. This makes a remote provider invocable through the registry contract. The `compiler-host` library now launches configured provider executables, waits for Describe and Health readiness within a startup deadline, owns and reaps child processes, monitors process/health state, and restarts exited, stopped, or unhealthy providers using bounded exponential backoff. A `ManagedCompilerEngine` handle can be registered once and is rebound to the restarted channel without changing registry selection; the complete negotiated provider descriptor must remain unchanged across restarts, including provider identity/version, supported schemas, targets, dialects, and capabilities. A Tokio watch-driven monitor loop coordinates periodic checks and shutdown. The supervisor is currently a library API rather than a package/CLI workflow. Provider trust policy, authenticated non-loopback transport, and cooperative cancellation are implemented. Certificate-backed end-to-end TLS interoperability now verifies a real mTLS gRPC handshake, remote descriptor negotiation, health, compilation, and rejection of missing client identity, wrong trust roots, and hostname mismatch. Certificate rotation/revocation, workload identity, OS/container sandboxing, cross-language conformance, and package installation remain required for a production cross-language provider ecosystem.

### Authenticated transport and trust enforcement

The remote Rust BCEP client now applies an explicit transport policy before connecting. HTTPS always enables certificate verification; platform trust roots are used by default, with optional PEM CA roots, explicit server-name verification, and a client certificate/private-key identity for mutual TLS. No insecure verification mode is exposed. Plain HTTP is restricted to loopback addresses and can be disabled by the embedding host. The supervised provider specification carries the same trust policy across process restarts.

The standalone compiler host can expose a non-loopback listener only when server certificate, private key, and client CA are all configured through `BRO_COMPILER_TLS_CERT`, `BRO_COMPILER_TLS_KEY`, and `BRO_COMPILER_TLS_CLIENT_CA`. This makes remote listener authentication mutual-TLS rather than server-auth-only. Loopback remains available without TLS for local development. Certificate rotation, revocation/CRL policy, workload identity integration, and OS/container sandbox enforcement remain separate deployment concerns. The integration suite generates an ephemeral CA and distinct server/client certificates at runtime; it performs a full HTTPS/mTLS BCEP handshake and compilation, then proves that missing client identity, a different CA, and a mismatched DNS identity are rejected. Test private keys are never committed.

### Provider network isolation

The host may opt a supervised Linux provider into `ProviderNetworkPolicy::LinuxIsolatedNamespace`. The child calls `unshare(CLONE_NEWNET)` in the pre-exec hook, before applying the optional UID/GID drop and before the provider executable starts. A fresh network namespace does not inherit host interfaces or routes, so ordinary host-network access is unavailable. The policy is strict: if namespace creation fails (for example, because the service/container lacks `CAP_SYS_ADMIN`), process creation fails and the provider is not launched. The current implementation does not provision veth interfaces, DNS, or endpoint allowlists; it is a network-deny mode only. Since managed BCEP providers are currently reached over TCP, a provider in this namespace cannot complete host-side TCP readiness until controlled network attachment or local IPC transport is added. The policy is opt-in and does not silently alter existing providers. Network namespace isolation is separate from filesystem, cgroup, and identity policies.

### Provider execution identity

On Linux, a host may set `ProviderProcessSpec::execution_identity` to run a supervised provider under a non-root UID/GID. The child clears supplementary groups by default, applies the requested primary GID, then applies the UID in the pre-exec hook before the provider executable starts. Root UID/GID are rejected. Identity transitions and supplementary-group clearing require a privileged supervisor; an unprivileged supervisor may only retain its current identity without clearing groups. When combined with Landlock, the workspace must be pre-created, private, and owned by the target UID. This is conventional process credential dropping, not a user namespace or complete privilege/capability sandbox. The supervisor additionally supports an opt-in Linux seccomp denylist profile and capability bounding-set reduction. The seccomp profile blocks selected high-risk kernel interfaces (including namespace/mount changes, tracing, module loading, BPF/perf, keyring, userfaultfd, and io_uring setup) and kills a child that presents an unexpected syscall architecture. It also inspects `clone` flags and denies namespace-creating clones while preserving ordinary thread creation; `clone3` returns `ENOSYS` so runtimes can fall back to the checked `clone` path. It is defense in depth, not a complete syscall allowlist. Capability reduction clears ambient capabilities and drops the full child bounding set before optional UID/GID dropping; it requires effective CAP_SETPCAP and does not independently clear already-effective capabilities. Both policies are disabled by default and fail closed when requested support or privilege is unavailable.

For bounded provider workspaces, `ProviderIsolationPolicy::landlock_tmpfs` requires a host-provisioned tmpfs mount at the exact workspace root. The mount must be `rw,nosuid,nodev,noexec`, private to the provider, and configured with byte (`size`) and inode (`nr_inodes`) ceilings no larger than the host-requested limits. Before launch, the host verifies mountinfo, tmpfs filesystem type, total capacity, inode ceiling, owner, and permissions. The tmpfs quota is enforced by the kernel across the provider's process tree; Landlock confines writes to that mount. This is a per-provider workspace, not a per-invocation workspace, and host provisioning remains an explicit deployment responsibility.

The host also supports two separate opt-in Linux network policies: a fresh network namespace for network-deny mode, and a Landlock ABI v4+ TCP port policy that permits explicitly listed bind/connect ports and denies unlisted TCP ports. The latter does not filter destination IP addresses and does not constrain UDP or raw sockets; it is a TCP port allowlist, not an endpoint allowlist. Capability bounding-set reduction and a Linux seccomp denylist are now implemented as separate opt-in policies. A complete syscall allowlist and user/mount/PID namespaces or an equivalent supported runtime remain outstanding.

### Host-enforced process resource limits

The compiler-host supervisor can apply opt-in kernel resource ceilings before executing a provider. On Unix, the child is placed in a dedicated session/process group and receives configured hard and soft limits for CPU time, virtual address space, per-file size, and open file descriptors. Linux additionally supports a process-count ceiling. These limits are inherited by descendants. Shutdown and restart terminate the complete process group rather than only the immediate child, preventing provider-spawned workers from surviving their supervisor.

The limits are configured through `ProviderProcessSpec::resource_limits` and are intentionally opt-in: hosts must choose budgets appropriate to the provider and workload. Aggregate Linux resource budgets are separately available through `ProviderProcessSpec::cgroup_limits` and `CgroupV2Limits`: the host creates a dedicated child cgroup, configures `memory.max` (with swap disabled and group OOM handling), `cpu.max`, and/or `pids.max`, then moves the child into it in the pre-exec phase before provider code runs. Descendants inherit the same aggregate budgets. The parent must be a delegated cgroup v2 directory with the selected controllers enabled in `cgroup.subtree_control`; controller, control-file, or `cgroup.kill` setup failures reject startup rather than silently degrading to per-process rlimits. Shutdown, restart, and unexpected provider exit kill the cgroup in addition to the Unix process group; normal asynchronous lifecycle paths wait for cgroup.events to report populated=0 before removing the group directory. A live kernel integration test can be enabled by configuring BRO_TEST_CGROUP_V2_PARENT on a runner with delegated controllers. Provider processes also start with a clean environment by default; only explicitly supplied variables are passed to the child unless the host opts into environment inheritance. Unsupported platform-specific limits fail provider startup rather than being silently ignored.

Hosts can additionally select `ProviderIsolationPolicy::landlock(workspace)` on Linux. Before the provider starts, the host canonicalizes and opens the dedicated workspace, verifies Landlock ABI support, and installs a fail-closed filesystem ruleset in the child pre-exec phase. The provider receives read/execute access only to an explicit runtime allowlist (standard runtime directories and the provider executable directory by default) and write access only beneath the configured workspace; its working directory, HOME, and temporary-directory variables are redirected there. Hosts can extend the read allowlist with `ProviderIsolationPolicy::allow_read_only_path`; host home directories and other unlisted paths are not granted read access. Missing Landlock support, invalid workspace configuration, or ruleset installation errors prevent provider execution. The policy is opt-in and does not change existing deployments by default.

Landlock filesystem confinement is not network isolation and does not create mount or user namespaces, filter syscalls, or isolate credentials. Linux UID/GID dropping and supplementary-group clearing are available as a separate opt-in supervisor policy, but do not establish a user namespace or bound Linux capabilities. Resource ceilings, process-group cleanup, Landlock, and process credential dropping are separate containment controls, not a complete security sandbox. Destination-aware endpoint allowlisting, a complete syscall allowlist, user/mount/PID namespaces or an equivalent supported runtime, certificate lifecycle, and broader deployment isolation remain outstanding for untrusted third-party providers.

## Provider discovery and capability negotiation

Before a provider receives a compilation request, the host obtains and validates its descriptor. The descriptor must include:

- Stable provider identity and provider version.
- Supported BCEP protocol major/minor versions.
- Supported Bro editions and semantic-contract versions.
- Supported ProgramIR schema versions.
- Supported dialect identities and exact dialect contract versions.
- Supported language features and required attribute-provider contracts.
- Supported target architectures, operating systems, ABIs, object and executable formats.
- Supported ownership, async, concurrency, effect, capability, and resource-lifecycle semantics.
- Supported debug information, diagnostics, source mapping, optimization, and artifact capabilities.
- Required toolchains, runtime components, configuration, platform constraints, and declared build-time capabilities.

The host selects a provider only when its declared capabilities satisfy the program's requirements. A provider lacking a required dialect, feature, ABI, attribute contract, or target is rejected before code generation. Unknown required features are errors, not best-effort hints.

Capability negotiation is deterministic. Registration order must never decide which compiler is used. Selection records the exact provider identity/version and negotiated protocol contract in the build record.

## Required service operations

The BCEP service contract should expose the following operations.

### Describe

Returns the provider descriptor and supported contract versions for capability negotiation and preflight.

### Compile

Accepts a request containing:

- A canonical serialized, already-verified ProgramIR module or supported module bundle.
- The exact Bro edition, semantic contract, IR schema, and dialect versions.
- Required language features, declared effects, capability requirements, and attribute-provider provenance.
- The target triple, ABI, artifact format, and compatible execution environment requirements.
- Explicit optimization/debug options and provider configuration.
- Canonical source provenance and source-map information needed for diagnostics.
- Content digests and build identity inputs.

Compilation returns a stream of structured events. Events may report bounded progress, source-located diagnostics, artifact metadata and content, warnings, and the terminal result. Artifacts are transferred as protocol-defined binary data or content-addressed payloads; providers must not return arbitrary host filesystem paths and expect the host to trust them.

A successful result identifies every artifact by stable artifact ID, media type/format, digest, target, ABI, runtime requirements, and provider provenance. If required semantics cannot be preserved, compilation fails with a structured unsupported-feature or lowering diagnostic. It must not produce a partial artifact that silently omits required behavior.

### Cancel

Cancels a specific in-flight compilation. Cancellation is cooperative and distinguishes cancellation accepted, compilation already completed, unknown operation, and unsupported cancellation. A cancellation request is not proof that an external toolchain has stopped until the provider confirms termination or the host reaps the process.

### Health

Reports provider readiness and bounded health information. Health inspection must not compile or execute user programs.

A process-hosted provider also has an explicit process lifecycle owned by the host: launch, handshake, admission, cancellation, bounded shutdown, and process reaping. Those mechanics must not be hidden inside Compile.

## Compile request and response invariants

The host passes verified IR, not unchecked source, to the provider. The provider may validate input again, but it must reject unknown schema versions, unsupported operations, missing required dialects, invalid semantic contracts, or incompatible targets.

The provider preserves all semantics represented by the input contract. It may optimize, lower, combine, or eliminate operations only when the transformation preserves language-defined observable behavior. It may not silently:

- Remove a declared effect or capability requirement.
- Change ownership, borrowing, drop, cancellation, or task-group behavior.
- Convert an indeterminate external outcome into a definite failure or success.
- Weaken a declared contract or treat a runtime assertion as a static proof.
- Ignore a required attribute-provider or dialect operation.
- Change numeric, error, resource, ordering, or concurrency semantics to fit a target.

The provider returns artifacts and diagnostics only. Running, loading, deploying, or supervising artifacts belongs to a separate ProgramEngine or host.

## Protocol versioning and compatibility

BCEP has an explicit protocol major version and compatible minor-version policy. The host and provider negotiate the highest mutually supported version. A major-version mismatch or unsupported required capability fails before compilation. Additive minor-version changes must not change the meaning of existing fields or operations.

The Protocol Buffers schema follows safe evolution rules: field numbers are permanent, deleted field numbers and names are reserved, and new required semantics are introduced through capability negotiation rather than by assuming old providers understand them.

The ProgramIR schema, Bro semantic contract, dialect contracts, BCEP protocol, provider package version, and target ABI are independent version surfaces. They must not be collapsed into one version number. Compatibility is exact where required and explicitly negotiated where permitted.

A provider may support multiple Bro editions and IR schemas, but must declare each explicitly. The host must not rewrite a program to an older semantic version merely to make a provider accept it.

## Trust, isolation, and permissions

A compiler provider is executable build-time software. Installing a package is not by itself evidence that the provider is safe.

The host applies explicit trust policy before executing a provider. Provider execution should be isolated from application runtime authority, use a bounded workspace, receive only required IR inputs and output access, and have resource limits and cancellation. Network access, secrets, arbitrary filesystem access, process creation, and user credentials must not be granted implicitly.

The provider package declares identity, version, digest, protocol implementation, and build-time requirements. The lockfile pins the resolved provider package. The host records provider and toolchain provenance for reproducibility and incident investigation.

A provider must not modify source files or project semantics during compilation. Generated source or build-script behavior must be separately declared, sandboxed, and recorded in build provenance.

## Reproducibility and cache identity

The build identity includes:

- Canonical source and verified ProgramIR digests.
- Bro edition and semantic-contract version.
- IR schema and every required dialect version.
- Attribute-provider identities and contract versions.
- BCEP protocol version and compiler provider identity/version/digest.
- Target triple, ABI, artifact format, runtime requirements, compiler options, and declared environment inputs.
- Relevant dependency versions and integrity digests.

A cache hit validates the same semantic, provider, target, and provenance constraints as a fresh compile. Provider selection or compiler version changes invalidate the relevant cache identity. A provider should report whether it supports reproducible output for declared inputs; Bro must not assume bit-for-bit determinism when the provider/toolchain does not promise it.

## Conformance and provider certification

A provider is compatible only after it passes a versioned conformance suite for its advertised capabilities. The suite covers:

- Protocol handshake, capability negotiation, and version rejection.
- Advertised IR schemas, dialects, language features, targets, and artifact formats.
- Type, ownership, effect, resource-lifecycle, cancellation, and concurrency semantics.
- Typed errors, failure propagation, and indeterminate-operation semantics.
- Source-located diagnostics, source maps, artifact metadata, and provenance.
- Cancellation, timeout, malformed input, process failure, and bounded resource use.
- Reproducible-build claims and cache-key correctness where advertised.
- Differential behavior against a reference interpreter or trusted implementation for the supported test domain.

Conformance provides evidence, not mathematical proof that compilers behave identically for every possible program. Hosts should support staged rollout, comparison, fallback, and rollback. A production compiler must not be switched solely because a package registered itself.

## Relationship to existing compiler and engine contracts

CompilerBackend is the Bro-side compilation abstraction. BCEP is the standard external-provider protocol used to implement that abstraction across process and implementation-language boundaries. The internal adapter translates protocol messages into Bro-owned compiler requests and validates returned artifacts.

The composition-level compiler interface currently described elsewhere is not yet the complete verified-ProgramIR path. BCEP does not make that gap disappear. Bro now has the ProgramIR compile request contract, a provider registry, a first-party portable-bytecode provider, build-time generated Rust protobuf bindings, a gRPC service adapter, a standalone default-provider host, a supervised external-provider process manager, authenticated transport, provider identity trust, and cooperative cancellation. It still needs checked-in bindings and conformance suites for other languages, package-based provider installation and selection, a general-purpose frontend that lowers source into verified ProgramIR, a portable-bytecode ProgramEngine, and end-to-end tests from source through execution.

The general ProgramEngine remains a separate contract for executing verified IR or compatible artifacts. A future ProgramEngine provider may have its own standard protocol, but it must not be conflated with BCEP.

## Research and design precedents

BCEP follows established architectural patterns without claiming to invent them:

- [LLVM IR](https://llvm.org/docs/LangRef.html) is a common compiler representation used across compiler phases. Bro's ProgramIR has a different scope and remains independently owned.
- [The Language Server Protocol](https://microsoft.github.io/language-server-protocol/) demonstrates how an independently implemented language service can be reused by multiple editors through a defined inter-process protocol.
- [The WebAssembly Component Model](https://component-model.bytecodealliance.org/design/component-model-concepts.html) demonstrates language-agnostic typed interfaces and explicit component contracts. Its [Canonical ABI](https://component-model.bytecodealliance.org/advanced/canonical-abi.html) shows why binary boundary rules must be specified rather than inferred from native layouts.
- [gRPC](https://grpc.io/docs/what-is-grpc/introduction/) and [Protocol Buffers](https://protobuf.dev/overview/) provide a schema-driven cross-language RPC approach. Their compatibility rules must be followed deliberately; using Protobuf does not automatically make every schema change safe.

These are precedents for shared representations, service protocols, typed interfaces, and boundary versioning. Bro's specific goal is to make compiler-provider replacement a normal, supported platform capability while keeping source semantics independent from a vendor implementation.

## Implementation status

The protobuf schema is compiled into Rust bindings during Cargo builds using vendored protoc; the gRPC service adapter and loopback-only standalone default-provider server are implemented. The adapter streams artifacts, diagnostics, and terminal status through the same provider registry used by in-process compilation. The standalone host requires mutual TLS for non-loopback listeners; remote clients enforce server certificate verification and provider identity trust. Cooperative cancellation is propagated through the request context. The supervisor supports bounded process restarts, recoverable Health failures, opt-in Unix kernel resource ceilings, and process-group cleanup. It is an initial real compiler backend, not a native code generator or executable general-purpose language toolchain. Package installation/selection, cross-language provider conformance, source-to-ProgramIR integration, and the matching ProgramEngine remain roadmap work.

### Cooperative cancellation

BCEP hosts assign each active compile request a monotonic cancellation context. The Cancel RPC signals that context and returns `CANCEL_ACCEPTED` while active, `ALREADY_COMPLETED` for IDs in a bounded 4,096-entry completion history, and `UNKNOWN_REQUEST` for unknown or expired IDs. Recently completed IDs cannot be reused. The provider trait exposes a backward-compatible `compile_with_context` hook. Existing providers are checked before and after their legacy compile call; providers performing long-running work should override the hook and poll at safe phase boundaries. Cancellation is cooperative, not process preemption. Cross-language provider conformance tests remain outstanding.

The synchronous `RemoteCompilerEngine` adapter now observes the caller's `CompileContext` while consuming the provider stream. When cancellation is requested, it sends the BCEP Cancel RPC within the original request deadline. An accepted cancellation returns `BCEP_REMOTE_COMPILE_CANCELLED`; if completion wins the race (`ALREADY_COMPLETED` or `UNKNOWN_REQUEST`), the adapter continues consuming the authoritative compile stream. Providers that report cancellation unsupported return a distinct error. A live TCP integration test verifies caller-to-client-to-server-to-provider cancellation propagation. The supervised registry handle now forwards the same context to the active remote adapter, so cancellation is preserved when a provider is restarted behind a stable handle.
The remote adapter also monitors cancellation while the initial Compile RPC is still being established (before the server can return its stream), retrying transient `UNKNOWN_REQUEST` responses without dropping the original compile RPC. Once the stream is available, cancellation continues to be monitored while events are consumed.

### Provider identity authorization

Remote HTTPS connections additionally require an explicit provider-ID allowlist entry before accepting the negotiated descriptor. Deployments may pin the exact provider version and SHA-256 digest of the serialized descriptor; mismatches are rejected before the provider is registered or receives compile requests. Loopback development endpoints retain the existing unpinned behavior unless the host supplies pins. These controls are host configuration, not source-language metadata.