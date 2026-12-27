# bro-execution

<p align="center"><img src="../../docs/architecture/assets/execution-engine.svg" alt="execution engine architecture" width="100%"></p>

Owns: host-replaceable ExecutionEngine contract for serializable resource-operation plans and its optional provider-registry-backed implementation.

Does not own: language semantics, parsing, common IR, compiler backends, compilation artifacts, general program interpretation, artifact execution, scheduling, retries, durability, deployment, process supervision, or worker lifecycle.

Public contract: an engine previews and executes a bro-provider operation plan. Hosts may supply another engine without implementing ResourceProvider. This is not a general compiled-program runtime; a future ProgramEngine must be a separate versioned contract.

Dependencies: bro-provider public plan/result types. Must not depend on language frontend, CLI, filesystem adapter, or Xiron.

Verification: cargo test -p bro-execution.
