# Bro Compiler Engine Contracts

This crate defines the host-side, transport-neutral BCEP request, response, descriptor, diagnostic, artifact, and provider contracts. It also provides deterministic provider registration and capability preflight.

The public Rust trait is an in-process adapter for native providers. Cross-language providers implement the normative BCEP service in `proto/bcep/v1/compiler.proto`; they do not need to implement a Rust trait or link against Rust. The host must map both forms to the same logical contract.

The host never chooses by registration order. Builds select an explicit provider identity and target, and preflight checks IR schema, target, and required capabilities before invoking a provider.

## BCEP gRPC transport

The crate generates Rust protobuf client/server bindings from the normative schema during Cargo builds, using a vendored protoc binary. BcepGrpcService adapts a single explicitly selected registry provider to the BCEP v1 service. Descriptor negotiation, ProgramIR decoding, dialect contract decoding, capability preflight, artifact integrity checks, diagnostics, and terminal compile events all pass through the shared registry boundary.

The transport currently reports cancellation as unsupported because the provider trait has no cancellation handle yet. The standalone compiler-host application runs the shipped portable provider on loopback for development and integration. Remote listener exposure is deliberately rejected until authenticated TLS and provider trust policy are implemented.
