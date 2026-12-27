# bro-provider

<p align="center"><img src="../../docs/architecture/assets/provider-operations.svg" alt="Provider operation preflight and execution lifecycle" width="100%"></p>

Owns: operation kinds/requests, provider capabilities, validation contracts, serializable operation plans/previews, typed results, opaque payloads, provider registry/preflight, and the reference in-memory provider.

Does not own: language syntax or semantic IR, compiler backend selection, scheduling or host lifecycle policy, filesystem path handling, terminal presentation, or Xiron runtime provider mechanisms.

Public contract: a provider advertises capabilities, validates provider-owned parameters/inputs, and performs an operation. The registry rejects unavailable providers and unsupported/invalid steps before the first side effect.

Dependencies: bro-resource public contracts. Must not depend on CLI, filesystem, language, or execution.

Verification: cargo test -p bro-provider.
