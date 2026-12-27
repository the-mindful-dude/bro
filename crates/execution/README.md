# execution

Owns the host replaceable `ExecutionEngine` contract for serializable resource operation plans and its optional provider registry backed implementation.

Does not own language semantics, parsing, common IR, compiler backends, compilation artifacts, general program interpretation, artifact execution, scheduling, retries, durability, deployment, process supervision, or worker lifecycle.

An engine previews and executes an operation plan defined by `provider`. Hosts may supply another engine without implementing `ResourceProvider`. This is not a general compiled program runtime. A future program engine must be a separate contract.

Dependencies are limited to the public plan and result APIs from `provider` and `resource`.

Verify with `cargo test -p execution`.
