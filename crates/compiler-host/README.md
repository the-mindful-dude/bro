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

Non-loopback addresses are rejected. The service currently uses unauthenticated gRPC; exposing it beyond loopback is prohibited until authenticated TLS, provider trust policy, and sandboxing are implemented.

## Current contract

- Describe returns the immutable descriptor captured by the registry.
- Compile accepts serialized verified ProgramIR, dialect contract JSON, target, required capabilities, and canonical options. It delegates to the registry so validation and artifact integrity checks are not duplicated or bypassed.
- Compile streams diagnostics, artifact bytes and SHA-256 metadata, followed by a terminal result.
- Health reports service readiness.
- Cancel explicitly returns cancellation-unsupported until providers expose a cancellation contract.

The host handles Ctrl-C and SIGTERM and allows up to 30 seconds for the gRPC server to drain.

## External provider supervision API

The `compiler-host` library now exposes `CompilerProcessSupervisor`,
`ProviderProcessSpec`, and `ManagedCompilerEngine`. The supervisor:

- Launches a configured executable with explicit arguments and environment.
- Keeps stdin/stdout isolated and inherits stderr for provider diagnostics.
- Enforces startup deadlines and requires both Describe negotiation and a
  successful Health RPC before declaring the provider ready.
- Owns the child handle with kill-on-drop semantics and reaps it on shutdown.
- Checks process state and provider health, and supports a monitor loop driven
  by a Tokio watch shutdown signal.
- Applies bounded exponential restart backoff and restart limits.
- Preserves one registry-facing `ManagedCompilerEngine` handle while swapping
  the underlying remote channel after a restart. Provider ID and version must
  remain unchanged across restarts.

A host can register the managed handle once:

```rust,no_run
use compiler_engine::CompilerRegistry;
use compiler_host::{CompilerProcessSupervisor, ProviderProcessSpec};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let spec = ProviderProcessSpec::new(
    "/path/to/compiler-provider",
    "http://127.0.0.1:55051",
);
let mut supervisor = CompilerProcessSupervisor::start(spec).await?;
let mut registry = CompilerRegistry::new();
registry.register(Box::new(supervisor.provider()))?;
// Run supervisor.monitor(shutdown_rx) in the host lifecycle task.
# Ok(())
# }
```

The supervisor is currently a library API; package-based provider discovery and
CLI configuration are not wired up. It does not yet provide authenticated
non-loopback transport, OS-level sandboxing, or cooperative request
cancellation. Shutdown currently uses bounded forced termination rather than a
provider-defined graceful-shutdown RPC.
