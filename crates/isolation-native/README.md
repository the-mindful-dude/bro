# Native Linux Isolation Provider

This crate implements Bro's isolation contract with a fresh Linux process group per invocation. A narrow seccomp filter blocks `setpgid` and `setsid` so workers cannot move out of the group used for cleanup.

## Enforced boundary

- Linux Landlock filesystem policy, installed before the worker executes.
- Read/execute access to an explicit runtime allowlist; full access only to a private per-invocation workspace.
- `no_new_privs`, CPU-time and address-space rlimits, and a monotonic wall-clock deadline.
- Bounded stdin/stdout/stderr handling; stdout overflow and timeout kill the complete process group, and kill the cgroup when cgroup v2 is configured.
- Cleared environment with only host-configured variables plus per-invocation HOME/TMPDIR.
- Per-invocation workspace cleanup after success or failure.

Construction probes Landlock ABI v1+ and fails closed if unavailable. The provider advertises only process boundary, filesystem confinement, and resource-limit guarantees.

## Explicit limitations

This is not a container or VM. Without `execution_identity`, the worker inherits the supervisor's UID/GID and capability context; use a dedicated Bro service account and do not co-locate sensitive processes under it. With `execution_identity`, the provider drops to the configured non-root UID/GID and clears ambient, bounding, effective, permitted, and inheritable capabilities (supplementary groups are cleared by default). Same-UID signaling and IPC are not isolated between processes sharing that worker identity. Optional cgroup v2 integration applies aggregate memory limits, optional aggregate CPU bandwidth ceilings, and (when requested) aggregate process/thread limits to the complete invocation tree; it requires a delegated parent with the relevant controllers enabled and fails closed if controls or cleanup are unavailable. Without cgroup integration, address-space and CPU-time rlimits are per-process rather than aggregate tree budgets. The provider does not claim a general seccomp syscall policy or aggregate workspace-byte quotas. Optional network-deny isolation is available through a fresh network namespace; it provides no network interfaces, routes, or controlled outbound connectivity. The narrow seccomp filter only blocks process-group/session escape syscalls. A requested `workspace_bytes` budget and sub-second CPU quota are rejected because this implementation cannot enforce them precisely. Network access remains governed by deployment policy.

The worker receives serialized bytes on stdin and returns bytes on stdout. Stderr is diagnostic only. Each invocation starts a new process and shares no process-local state. The workspace is unique to each invocation. The current synchronous session API can observe cancellation only between invocations; it cannot asynchronously interrupt a running call.


## Dedicated worker identity

A host may opt into `ProviderExecutionIdentity` with a non-root UID/GID. This requires a root supervisor with effective `CAP_SETGID`, `CAP_SETUID`, and `CAP_SETPCAP`; the provider checks these capabilities before modifying its workspace or accepting work. The workspace root and each invocation directory are assigned to the worker identity and kept private. Before the worker executes, the child clears ambient capabilities, drops every capability from its bounding set, clears supplementary groups by default, applies the configured GID and UID, then explicitly clears effective, permitted, and inheritable capability sets. The provider advertises `NonRootIdentity` only when this mode is configured. Any failed transition aborts process startup.

Identity isolation is opt-in. Without it, workers inherit the host supervisor's UID/GID and capability context (subject to the existing Landlock, seccomp, and rlimit controls). Do not run sensitive host workloads under the same service identity as Bro. The dedicated-identity mode does not provide user namespaces, mount/PID namespaces, or network isolation. Aggregate memory and task limits are a separate optional cgroup v2 policy configured with `cgroup_parent`; identity dropping alone is not a substitute for a container or microVM boundary.


Example host configuration:

```rust
use isolation_native::{NativeIsolationProvider, NativeProviderConfig, ProviderExecutionIdentity};

let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .execution_identity(ProviderExecutionIdentity::new(65_534, 65_534)),
)?;
```

The workspace root must be dedicated to this provider configuration. Do not share it between different worker identities.


## Aggregate resource enforcement

To enable per-invocation cgroup v2 enforcement, configure a delegated cgroup parent:

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .cgroup_parent("/sys/fs/cgroup/bro"),
)?;
```

The parent must be a cgroup v2 directory with the memory controller enabled in `cgroup.subtree_control`. The provider creates a fresh cgroup for every invocation, sets `memory.max`, disables swap for that cgroup, enables group OOM handling, and joins the child before exec. If the request includes `process_count` or `thread_count`, the pids controller must also be enabled and `pids.max` is set to the stricter requested limit. The provider kills and waits for the entire cgroup to become unpopulated before removing it. It never enables controllers or changes the delegated parent on the host's behalf. The live kernel integration test is opt-in through `BRO_TEST_NATIVE_CGROUP_V2_PARENT`; with a delegated parent it launches a CPU-bound worker and verifies that the kernel increments `cpu.stat`'s `nr_throttled` counter under the configured `cpu.max` ceiling. Ordinary CI without a delegated parent tests policy validation and pre-exec membership primitives, not kernel quota enforcement.

To add a host-configured aggregate CPU bandwidth ceiling, enable the cgroup CPU controller and configure a quota/period pair (microseconds):

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .cgroup_parent("/sys/fs/cgroup/bro")
        .cpu_bandwidth(50_000, 100_000), // at most 50% of one CPU per 100 ms period
)?;
```

The `cpu.max` limit is aggregate across the worker and all descendants. The existing CPU-time rlimit remains an independent cumulative CPU-time ceiling. CPU bandwidth configuration is rejected unless a delegated cgroup parent with the CPU controller enabled is supplied.

If no cgroup parent is configured, the provider retains its per-process rlimit behavior; it does not claim aggregate process-tree memory enforcement.


## Network-deny isolation

Network access can be disabled for each worker by placing it in a fresh Linux network namespace:

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .isolate_network(true),
)?;
```

The child calls `unshare(CLONE_NEWNET)` in its pre-exec phase. Namespace creation failure aborts process startup; the provider never silently falls back to the host network namespace. The worker receives no inherited host interfaces or routes. This is intentionally a network-deny policy, not endpoint allowlisting: no veth, loopback activation, DNS, UDP/TCP egress, or host-network bridge is configured. Leave the option disabled only when the host explicitly intends to inherit the supervisor network namespace. The feature descriptor distinguishes the isolated and inherited modes. An opt-in kernel test compares the worker and supervisor network namespace identities; enable it with `BRO_TEST_NETWORK_NAMESPACE=1` on a runner permitted to create network namespaces.


## PID namespace isolation

A host can opt each worker into a fresh Linux PID namespace:

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .isolate_pid(true),
)?;
```

The pre-exec child calls `unshare(CLONE_NEWPID)` and forks; Linux applies the new PID namespace to future children, so the forked worker becomes PID 1. The original host-visible child remains the process-group leader and waits for the worker, mirroring its exit status. The host still supervises and terminates the worker through its host PID and dedicated process group. Namespace creation failure aborts startup; the provider never silently falls back to the host PID namespace. The provider does not mount a namespace-specific `/proc`, so applications must not assume that `/proc` reflects the isolated PID view unless the host supplies an appropriate procfs mount. The opt-in kernel test checks that the worker observes PID 1; enable it with `BRO_TEST_PID_NAMESPACE=1` on a runner permitted to create PID namespaces.

PID namespace isolation is independent of network isolation. Neither option implies mount/user namespace isolation or a complete container boundary.


## Private mount namespaces and bounded invocation workspaces

A host can place each invocation in a private mount namespace, preventing mount changes from propagating to the host or sibling workloads:

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .isolate_mount_namespace(true),
)?;
```

For kernel-enforced workspace quotas, configure a dedicated tmpfs per invocation:

```rust
let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .tmpfs_workspace(64 * 1024 * 1024, 4096),
)?;
```

The tmpfs mount is created only after entering a new mount namespace and making mount propagation recursively private. It uses `nosuid,nodev,noexec`, an explicit byte ceiling (`size`), inode ceiling (`nr_inodes`), and mode 0700. Its owner is set to the configured worker UID/GID, or the supervisor's effective UID/GID when no dedicated identity is configured. Landlock is installed against a descriptor opened from the mounted tmpfs, not the covered host directory. The worker's current directory is switched to the new mount before execution.

Mount namespace creation and tmpfs mounting require kernel permissions (typically `CAP_SYS_ADMIN`); failure aborts the invocation without falling back to the host mount namespace or an unbounded directory. The mount exists only in the invocation's private mount namespace and disappears when its processes exit. The host-side invocation directory remains available for normal workspace cleanup.

A request-level `ResourceBudget.workspace_bytes` value is enforced by reducing the tmpfs `size` option to the smaller of the request and provider ceilings; requests specifying workspace bytes are rejected when no quota-backed tmpfs is configured. The opt-in `BRO_TEST_MOUNT_NAMESPACE=1` test checks namespace identity. `BRO_TEST_TMPFS=1` runs kernel-backed byte and inode exhaustion tests on a runner allowed to create mount namespaces. Standard CI validates configuration and compilation but may not have the privileges needed to execute those tests.
