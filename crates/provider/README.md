# provider

Owns operation kinds and requests, provider capabilities, validation contracts, serializable operation plans and previews, typed results, opaque payloads, provider registry and preflight, and the reference in memory provider.

Does not own language syntax or semantic IR, compiler backend selection, scheduling or host lifecycle policy, filesystem path handling, terminal presentation, or Xiron runtime provider mechanisms.

A provider advertises capabilities, validates provider owned parameters and inputs, and performs an operation. The registry rejects unavailable providers and unsupported or invalid steps before the first side effect.

Depends on the public contracts from `resource`. It must not depend on the CLI, filesystem, language, or execution packages.

Verify with `cargo test -p provider`.


## Provider conformance testing

Provider implementations can use `provider::testing::run_provider_conformance` from unit or integration tests. A suite supplies an isolated provider instance and ordered operation cases, declares the expected resource identities and kinds, and must cover every operation advertised by that provider. The harness executes each case through the same plan preflight and result validation path used by the provider registry. This catches missing capability implementations, invalid ownership, duplicate output identities, and incorrect output contracts without prescribing provider-specific storage or locator semantics.
