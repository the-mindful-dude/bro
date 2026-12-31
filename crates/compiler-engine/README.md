# Bro Compiler Engine Contracts

This crate defines the host-side, transport-neutral BCEP request, response, descriptor, diagnostic, artifact, and provider contracts. It also provides deterministic provider registration and capability preflight.

The public Rust trait is an in-process adapter for native providers. Cross-language providers implement the normative BCEP service in `proto/bcep/v1/compiler.proto`; they do not need to implement a Rust trait or link against Rust. The host must map both forms to the same logical contract.

The host never chooses by registration order. Builds select an explicit provider identity and target, and preflight checks IR schema, target, and required capabilities before invoking a provider.

## BCEP gRPC transport

The crate generates Rust protobuf client/server bindings from the normative schema during Cargo builds, using a vendored protoc binary. BcepGrpcService adapts a single explicitly selected registry provider to the BCEP v1 service. Descriptor negotiation, ProgramIR decoding, dialect contract decoding, capability preflight, artifact integrity checks, diagnostics, and terminal compile events all pass through the shared registry boundary.

The crate also exposes `RemoteCompilerEngine`, a synchronous `CompilerEngine` adapter backed by the generated gRPC client. `RemoteCompilerEngine::connect` performs a bounded connection and descriptor handshake, validates BCEP major/minor compatibility, and captures an immutable descriptor for ordinary registry registration. Because the trait is synchronous, async hosts should invoke registry compilation on their blocking executor rather than directly on an async worker. Compilation is translated to BCEP messages and returns structured diagnostics/artifacts through the same trait. The adapter also exposes a bounded Health RPC for readiness monitoring. Per-artifact and aggregate response-byte limits, event-count limits, absolute request deadlines, stream terminal checks, and provider identity checks protect the host boundary. The outer `CompilerRegistry` remains responsible for target/capability preflight and final digest validation.

The standalone compiler-host application runs the shipped portable provider on loopback for development and integration. Non-loopback listeners require server identity and a client CA, enforcing mutual TLS. Remote clients verify server certificates and names, optionally present client identities, and authorize provider descriptors through an explicit allowlist with optional version and descriptor pins. A certificate-backed integration test now starts a real TLS gRPC server, negotiates and compiles through `RemoteCompilerEngine`, and verifies rejection of missing client identity, an untrusted CA, and a mismatched server name. Process supervision carries the trust policy across restarts. Certificate rotation/revocation, workload identity, OS/container sandboxing, and package-based provider installation remain outstanding.


## Cooperative cancellation

`CompilerRegistry::compile_with_context` accepts a cloneable `CompileContext`. The context is monotonic and thread-safe; providers can poll `is_cancelled` or call `check_cancelled` between safe phases. Existing implementations remain compatible through the default `CompilerEngine::compile_with_context` adapter, which checks before and after the legacy call. Long-running providers should override the hook and add checkpoints throughout compilation phases. The gRPC service tracks active request IDs and a bounded history of 4,096 completed IDs. Active requests receive `CANCEL_ACCEPTED`, recently completed requests receive `ALREADY_COMPLETED`, and unknown/expired IDs receive `UNKNOWN_REQUEST`. Request IDs cannot be reused while they remain in the completed history. A cancellation signal does not forcibly interrupt a provider that does not cooperate.

The synchronous `RemoteCompilerEngine` adapter monitors the same `CompileContext` while reading the remote stream. Cancellation triggers the provider's BCEP Cancel RPC under the original request deadline. `CANCEL_ACCEPTED` maps to `BCEP_REMOTE_COMPILE_CANCELLED`; `ALREADY_COMPLETED` and `UNKNOWN_REQUEST` are treated as completion races and the stream is drained for its authoritative result. `CANCELLATION_UNSUPPORTED` maps to a distinct error. The integration suite exercises this full caller-to-provider path over TCP.
Cancellation is monitored during both the initial Compile RPC and stream consumption. The client keeps the original compile RPC alive while retrying transient `UNKNOWN_REQUEST` responses, avoiding a race where Cancel arrives before the server registers the request. The supervised provider handle forwards the same caller context to its current remote adapter, preserving cancellation through process supervision and restart rebinding.


## Remote transport trust

Remote BCEP connections use an explicit `RemoteTransportSecurity` policy. HTTPS verifies the provider certificate using platform roots by default; deployments may add PEM trust anchors, set an expected DNS name, and configure a client certificate/key pair for mutual TLS. There is no certificate-verification bypass. Plain HTTP is accepted only for loopback development endpoints and can be disabled. The legacy `RemoteCompilerEngine::connect` API retains loopback development behavior; use `connect_with_security` to provide deployment trust material. `ProviderProcessSpec::remote_security` carries the same policy through supervised restarts.

The standalone `compiler-host` permits non-loopback listeners only with mutual TLS. Configure `BRO_COMPILER_TLS_CERT`, `BRO_COMPILER_TLS_KEY`, and `BRO_COMPILER_TLS_CLIENT_CA` with PEM files. Clients must present an identity signed by that client CA. Keep private keys in a secret manager or protected files; do not commit them to the project.

### Provider identity authorization

Remote HTTPS connections additionally require an explicit provider-ID allowlist entry before accepting the negotiated descriptor. Deployments may pin the exact provider version and SHA-256 digest of the serialized descriptor; mismatches are rejected before the provider is registered or receives compile requests. Loopback development endpoints retain the existing unpinned behavior unless the host supplies pins. These controls are host configuration, not source-language metadata.
Example deployment configuration:

```rust
use compiler_engine::{
    ProviderTrustPolicy, RemoteCompilerEngine, RemoteCompilerLimits,
    RemoteTlsConfig, RemoteTransportSecurity,
};

let security = RemoteTransportSecurity {
    allow_insecure_loopback: false,
    provider_trust: ProviderTrustPolicy {
        allowed_provider_ids: ["org.example.compiler".to_owned()].into_iter().collect(),
        pinned_provider_versions: [(
            "org.example.compiler".to_owned(),
            "2.4.1".to_owned(),
        )].into_iter().collect(),
        ..ProviderTrustPolicy::default()
    },
    tls: RemoteTlsConfig {
        ca_certificate_pem: Some(std::fs::read("provider-ca.pem")?),
        server_name: Some("compiler.example".to_owned()),
        client_identity: Some((
            std::fs::read("client-cert.pem")?,
            std::fs::read("client-key.pem")?,
        )),
    },
};

let provider = RemoteCompilerEngine::connect_with_security(
    "https://compiler.example:50051",
    RemoteCompilerLimits::default(),
    security,
).await?;
```

The descriptor SHA-256 pin can be supplied in `pinned_descriptor_sha256` when the deployment manages a reviewed, exact descriptor fingerprint. The digest is computed from the descriptor after BCEP deserialization and before provider registration.
