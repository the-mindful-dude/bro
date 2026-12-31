# Bro Default Compiler Provider

The first-party provider is shipped with Bro and is registered through the exact same `CompilerEngine` contract and `CompilerRegistry` used by other native providers. It has no privileged compilation path.

It targets `bro-portable`, ABI `bro-vm-v1`, and emits the versioned `bro-bytecode-v1` portable artifact. It consumes only verified Bro ProgramIR. Unsupported dialect operations fail with diagnostics rather than being silently dropped.

This provider is a portable compiler backend, not a native machine-code compiler and not the runtime. A compatible ProgramEngine is responsible for executing the artifact. Cross-language providers implement the normative BCEP service in `proto/bcep/v1/compiler.proto`.
