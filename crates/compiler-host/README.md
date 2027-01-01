# BCEP Compiler Host

This executable exposes the shipped portable compiler provider through the normative BCEP v1 gRPC service. It registers that provider through the same CompilerRegistry contract used by native in-process providers; configurable third-party provider selection is not implemented yet.

## Run

```sh
cargo run -p compiler-host
```

The service listens on `127.0.0.1:50051` by default. Override the loopback address with `BRO_COMPILER_LISTEN`:

```sh
BRO_COMPILER_LISTEN=127.0.0.1:55051 cargo run -p compiler-host
```

Loopback is available without TLS for local development. A non-loopback listener requires mutual TLS: set `BRO_COMPILER_TLS_CERT`, `BRO_COMPILER_TLS_KEY`, and `BRO_COMPILER_TLS_CLIENT_CA` to PEM file paths. The server verifies client certificates against the configured CA. Remote provider clients must also apply an explicit provider identity trust policy. OS/container sandboxing remains a separate deployment requirement.

## Current contract

- Describe returns the immutable descriptor captured by the registry.
- Compile accepts serialized verified ProgramIR, dialect contract JSON, target, required capabilities, and canonical options. It delegates to the registry so validation and artifact integrity checks are not duplicated or bypassed.
- Compile streams diagnostics, artifact bytes and SHA-256 metadata, followed by a terminal result.
- Health reports service readiness.
- Cancel signals the request-scoped cooperative cancellation context and distinguishes accepted, completed, and unknown request IDs.

The host handles Ctrl-C and SIGTERM and allows up to 30 seconds for the gRPC server to drain.

## External provider supervision API

The `compiler-host` library exposes `CompilerProcessSupervisor`,
`ProviderProcessSpec`, `ProcessResourceLimits`, `CgroupV2Limits`, `ProviderExecutionIdentity`, `ProviderNetworkPolicy`, `ProviderSeccompPolicy`, `ProviderCapabilityPolicy`, and `ManagedCompilerEngine`. The supervisor:

- Launches a configured executable with explicit arguments and environment.
- Keeps stdin/stdout isolated and inherits stderr for provider diagnostics. Clears the host environment by default and passes only explicitly configured variables; hosts may opt into full inheritance when required.
- Enforces startup deadlines and requires both Describe negotiation and a
  successful Health RPC before declaring the provider ready.
- Owns the child handle with kill-on-drop semantics and reaps it on shutdown.
- Checks process state and provider health, and supports a monitor loop driven
  by a Tokio watch shutdown signal. Process exits, stopped children, provider
  Health RPC failures, timeouts, and explicit not-ready responses trigger
  bounded process replacement; host-internal and trust/configuration failures
  remain visible rather than causing restart loops.
- Applies bounded exponential restart backoff and restart limits.
- On Unix, creates a dedicated session/process group for each provider and kills the entire group on shutdown, including provider-spawned descendants.
- Applies opt-in kernel resource ceilings before provider execution: CPU time, virtual address space, per-file size, open file descriptors, and (on Linux) process count. Limits are inherited by descendants.
- Supports optional aggregate Linux cgroup v2 budgets through `ProviderProcessSpec::cgroup_limits`. Configure a delegated cgroup v2 parent and one or more hard limits for memory, CPU quota/period, and process/thread count. The child joins the pre-created cgroup in the pre-exec phase, before executing provider code; descendants inherit the same aggregate budget. Memory limits also disable swap for the group and enable group OOM handling. Required controllers must already be enabled in the delegated parent's `cgroup.subtree_control`; missing delegation, controllers, writable controls, or `cgroup.kill` cause startup to fail closed. The host kills the cgroup on shutdown/restart and waits for cgroup.events to report populated=0 before removing the cgroup directory; ordinary process-group cleanup remains a second boundary. An optional live kernel test runs when BRO_TEST_CGROUP_V2_PARENT points to a delegated parent.
- Supports opt-in Linux UID/GID privilege dropping through `ProviderProcessSpec::execution_identity`. The host clears supplementary groups by default, then applies the configured non-root primary GID and UID in the child pre-exec hook. Identity transitions and group clearing require a privileged supervisor; an unprivileged supervisor may only retain its existing identity. Root UID/GID are rejected. When combined with Landlock, the workspace must be pre-created, private, and owned by the target UID. This is identity separation, not a user-namespace boundary.
- Supports opt-in Linux seccomp filtering through `ProviderProcessSpec::seccomp = ProviderSeccompPolicy::DenyDangerousSyscalls`. The built-in profile denies high-risk mount/namespace, tracing, kernel-module, keyring, BPF/perf, userfaultfd, and io_uring interfaces with `EPERM`; namespace-creating `clone` flags are inspected, `clone3` returns `ENOSYS` for a checked fallback, and a syscall-ABI mismatch kills the child. The profile is a denylist, not a complete syscall allowlist, and remains disabled by default.
- Supports opt-in Linux capability reduction through `ProviderProcessSpec::capabilities = ProviderCapabilityPolicy::DropBoundingSet`. The host verifies `CAP_SETPCAP`, clears ambient capabilities, and drops every capability from the child bounding set before optional UID/GID dropping. The policy fails closed if the supervisor lacks the required privilege; it does not by itself remove already-effective capabilities unless paired with a non-root execution identity.
- Supports opt-in Linux network isolation through `ProviderProcessSpec::network`. `LinuxIsolatedNamespace` enters a fresh network namespace with no inherited host interfaces or routes and fails closed if namespace creation is denied. Because the supervised BCEP host currently connects over TCP, this deny mode also makes the provider's listener unreachable from the host until a controlled network attachment or local IPC transport is added. `LandlockTcpPorts` uses Landlock ABI v4+ to allow only configured TCP bind/connect ports; empty lists deny that operation entirely. Port rules do not filter destination IPs and do not constrain UDP or raw sockets, so they are not endpoint allowlists or complete network isolation.
- Supports opt-in Linux Landlock filesystem confinement. The host prepares a dedicated workspace, makes it the provider working directory and HOME/TMPDIR, grants read/execute access only to an explicit runtime allowlist (standard runtime directories and the provider executable directory by default), and grants write access only beneath the workspace. Add custom runtime paths with `ProviderIsolationPolicy::allow_read_only_path`. If Landlock is unavailable or setup fails, provider startup fails before execution.
- Supports `ProviderIsolationPolicy::landlock_tmpfs(workspace, max_bytes, max_files)` for kernel-enforced aggregate provider-workspace byte and inode ceilings. The host must provision the workspace as the root of a dedicated tmpfs mount with `rw,nosuid,nodev,noexec`, `size` and `nr_inodes` limits, and private ownership/permissions before supervisor startup. The host verifies the mount type, mount root, security options, total byte capacity, and inode ceiling; an ordinary directory, oversized mount, or missing mount fails closed. This provides per-provider workspace storage limits; it does not create per-invocation workspaces.
- Preserves one registry-facing `ManagedCompilerEngine` handle while swapping
  the underlying remote channel after a restart. The complete negotiated descriptor must remain unchanged across
  restarts, including supported schemas, targets, dialects, and capabilities.

A host can register the managed handle once:

```rust,no_run
use compiler_engine::CompilerRegistry;
use compiler_host::{CgroupV2Limits, CompilerProcessSupervisor, ProcessResourceLimits, ProviderCapabilityPolicy, ProviderExecutionIdentity, ProviderIsolationPolicy, ProviderNetworkPolicy, ProviderProcessSpec, ProviderSeccompPolicy};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let mut spec = ProviderProcessSpec::new(
    "/path/to/compiler-provider",
    "http://127.0.0.1:55051",
);
// Preserve the host-reachable loopback BCEP endpoint while denying
// provider-initiated outbound TCP connections.
spec.network = ProviderNetworkPolicy::LandlockTcpPorts {
    allowed_connect_ports: Vec::new(),
    allowed_bind_ports: vec![55051],
};
// Optional defense-in-depth syscall filtering (Linux x86_64/aarch64).
spec.seccomp = ProviderSeccompPolicy::DenyDangerousSyscalls;
// Optional hard workspace quota. The path must already be a dedicated tmpfs
// mount with size/nr_inodes limits and rw,nosuid,nodev,noexec options.
spec.isolation = ProviderIsolationPolicy::landlock_tmpfs("/srv/bro/provider-workspace", 512 * 1024 * 1024, 4096);
// Optional CAP_SETPCAP-backed bounding-set reduction; pair with UID/GID drop.
spec.capabilities = ProviderCapabilityPolicy::DropBoundingSet;
// Optional privilege drop; any Landlock workspace must be owned by this UID.
spec.execution_identity = Some(ProviderExecutionIdentity::new(65534, 65534));
spec.resource_limits = ProcessResourceLimits {
    cpu_time_seconds: Some(300),
    address_space_bytes: Some(4 * 1024 * 1024 * 1024),
    file_size_bytes: Some(1024 * 1024 * 1024),
    open_files: Some(256),
    process_count: if cfg!(target_os = "linux") { Some(64) } else { None },
};
// Optional aggregate cgroup v2 budgets. The parent must be delegated to this
// host and have the selected controllers enabled in cgroup.subtree_control.
let mut budget = CgroupV2Limits::new("/sys/fs/cgroup/bro");
budget.memory_max_bytes = Some(2 * 1024 * 1024 * 1024);
budget.cpu_quota_micros = Some(200_000);
budget.cpu_period_micros = Some(100_000);
budget.process_count_max = Some(128);
spec.cgroup_limits = Some(budget);

// Linux-only, fail-closed filesystem confinement. Use a dedicated directory
// private and owned by the target UID when identity dropping is enabled.
// Custom runtime files can be
// added explicitly; host home directories and other paths remain unreadable.
if cfg!(target_os = "linux") {
    spec.isolation = ProviderIsolationPolicy::landlock(
        "/var/lib/bro/providers/example/workspace",
    )
    .allow_read_only_path("/opt/vendor/compiler-runtime");
}
let mut supervisor = CompilerProcessSupervisor::start(spec).await?;
let mut registry = CompilerRegistry::new();
registry.register(Box::new(supervisor.provider()))?;
// Run supervisor.monitor(shutdown_rx) in the host lifecycle task.
# Ok(())
# }
```

The supervisor is currently a library API; package-based provider discovery and
CLI configuration are not wired up. Authenticated non-loopback mTLS transport and cooperative request
cancellation are implemented. These controls provide process-tree cleanup, resource ceilings, and (when explicitly enabled) Linux Landlock filesystem access control. Filesystem Landlock does not itself provide network isolation, mount namespaces, syscall filtering, or certificate lifecycle management. The TCP port policy restricts TCP bind/connect ports only; it does not filter destination IPs and does not constrain UDP or raw sockets. Network namespace isolation and UID/GID dropping are separate opt-in policies; neither creates a user namespace or provides capability bounding. These controls must not be described as a complete sandbox. Resource ceilings are opt-in and must be configured by the host for untrusted providers. Shutdown currently uses bounded forced termination rather than a
provider-defined graceful-shutdown RPC.
