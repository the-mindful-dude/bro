# Bro Compiler Engine Contracts

This crate defines the host-side, transport-neutral BCEP request, response, descriptor, diagnostic, artifact, and provider contracts. It also provides deterministic provider registration and capability preflight.

The public Rust trait is an in-process adapter for native providers. Cross-language providers implement the normative BCEP service in `proto/bcep/v1/compiler.proto`; they do not need to implement a Rust trait or link against Rust. The host must map both forms to the same logical contract.

The host never chooses by registration order. Builds select an explicit provider identity and target, and preflight checks IR schema, target, and required capabilities before invoking a provider.
