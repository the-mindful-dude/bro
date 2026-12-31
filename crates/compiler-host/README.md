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

The host handles Ctrl-C and SIGTERM and allows up to 30 seconds for the gRPC server to drain. This is a provider service, not yet the supervising host that launches arbitrary external provider executables. External process discovery, handshake policy, cooperative cancellation, process reaping, TLS, and package-based provider installation remain separate host responsibilities.
