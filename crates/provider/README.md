# provider

Owns operation kinds and requests, provider capabilities, validation contracts, serializable operation plans and previews, typed results, opaque payloads, provider registry and preflight, and the reference in memory provider.

Does not own language syntax or semantic IR, compiler backend selection, scheduling or host lifecycle policy, filesystem path handling, terminal presentation, or Xiron runtime provider mechanisms.

A provider advertises capabilities, validates provider owned parameters and inputs, and performs an operation. The registry rejects unavailable providers and unsupported or invalid steps before the first side effect.

Depends on the public contracts from `resource`. It must not depend on the CLI, filesystem, language, or execution packages.

Verify with `cargo test -p provider`.
