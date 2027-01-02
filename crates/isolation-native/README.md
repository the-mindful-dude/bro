# Native Linux Isolation Provider

This crate implements Bro's isolation contract with a fresh Linux process group per invocation. A narrow seccomp filter blocks `setpgid` and `setsid` so workers cannot move out of the group used for cleanup.

## Enforced boundary

- Linux Landlock filesystem policy, installed before the worker executes.
- Read/execute access to an explicit runtime allowlist; full access only to a private per-invocation workspace.
- `no_new_privs`, CPU-time and address-space rlimits, and a monotonic wall-clock deadline.
- Bounded stdin/stdout/stderr handling; stdout overflow and timeout kill the complete process group.
- Cleared environment with only host-configured variables plus per-invocation HOME/TMPDIR.
- Per-invocation workspace cleanup after success or failure.

Construction probes Landlock ABI v1+ and fails closed if unavailable. The provider advertises only process boundary, filesystem confinement, and resource-limit guarantees.

## Explicit limitations

This is not a container or VM. The worker inherits the supervisor's UID/GID; it is not a separate Unix identity. Run the Bro host under a dedicated service account and do not co-locate sensitive processes under that same account. Same-UID signaling and IPC are not isolated. The provider does not claim network isolation, a distinct non-root execution identity, a general seccomp syscall policy, aggregate workspace-byte quotas, or process-count enforcement. The narrow seccomp filter only blocks process-group/session escape syscalls. A requested `workspace_bytes` budget and sub-second CPU quota are rejected because this implementation cannot enforce them precisely. Network access remains governed by deployment policy.

The worker receives serialized bytes on stdin and returns bytes on stdout. Stderr is diagnostic only. Each invocation starts a new process and shares no process-local state. The workspace is unique to each invocation. The current synchronous session API can observe cancellation only between invocations; it cannot asynchronously interrupt a running call.


## Dedicated worker identity

A host may opt into `ProviderExecutionIdentity` with a non-root UID/GID. This requires a root supervisor with effective `CAP_SETGID`, `CAP_SETUID`, and `CAP_SETPCAP`; the provider checks these capabilities before modifying its workspace or accepting work. The workspace root and each invocation directory are assigned to the worker identity and kept private. Before the worker executes, the child clears ambient capabilities, drops every capability from its bounding set, clears supplementary groups by default, applies the configured GID and UID, then explicitly clears effective, permitted, and inheritable capability sets. The provider advertises `NonRootIdentity` only when this mode is configured. Any failed transition aborts process startup.

Identity isolation is opt-in. Without it, workers inherit the host supervisor's UID/GID and capability context (subject to the existing Landlock, seccomp, and rlimit controls). Do not run sensitive host workloads under the same service identity as Bro. The dedicated-identity mode does not provide user namespaces, mount/PID namespaces, cgroup aggregate quotas, or network isolation. It is not a substitute for a container or microVM boundary.


Example host configuration:

```rust
use isolation_native::{NativeIsolationProvider, NativeProviderConfig, ProviderExecutionIdentity};

let provider = NativeIsolationProvider::new(
    NativeProviderConfig::new("/usr/bin/bro-worker", "/var/lib/bro/isolation")
        .execution_identity(ProviderExecutionIdentity::new(65_534, 65_534)),
)?;
```

The workspace root must be dedicated to this provider configuration. Do not share it between different worker identities.
