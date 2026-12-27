# bro-diagnostics

<p align="center"><img src="../../docs/architecture/assets/diagnostics.svg" alt="diagnostics architecture" width="100%"></p>

Owns: reusable actionable formatting for errors and command messages.

Does not own: lexical/syntax/semantic diagnostic production, terminal rendering, exit codes, logging policy, execution, filesystem operations, or provider-specific translation outside its formatting rules.

Public contract: consumers format an anyhow error or existing message without depending on CLI code. Language diagnostics remain structured values owned by bro-language.

Dependencies: general error types only. Must not depend on CLI, language, provider, execution, filesystem, config, or Xiron.

Verification: cargo test -p bro-diagnostics.
