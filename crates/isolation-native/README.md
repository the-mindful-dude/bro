# Native Linux Isolation Provider

This crate implements Bro's isolation contract with a fresh Linux process group per invocation.

## Enforced boundary

- Linux Landlock filesystem policy, installed before the worker executes.
- Read/execute access to an explicit runtime allowlist; full access only to a private per-invocation workspace.
- `no_new_privs`, CPU-time and address-space rlimits, and a monotonic wall-clock deadline.
- Bounded stdin/stdout/stderr handling; stdout overflow and timeout kill the complete process group.
- Cleared environment with only host-configured variables plus per-invocation HOME/TMPDIR.
- Per-invocation workspace cleanup after success or failure.

Construction probes Landlock ABI v1+ and fails closed if unavailable. The provider advertises only process boundary, filesystem confinement, and resource-limit guarantees.

## Explicit limitations

This is not a container or VM. It does not claim network isolation, non-root identity, seccomp filtering, aggregate workspace-byte quotas, or process-count enforcement. A requested `workspace_bytes` budget and sub-second CPU quota are rejected because this implementation cannot enforce them precisely. Network access remains governed by deployment policy.

The worker receives serialized bytes on stdin and returns bytes on stdout. Stderr is diagnostic only. Each invocation starts a new process and shares no process-local state. The workspace is unique to each invocation.
