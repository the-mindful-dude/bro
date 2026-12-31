# diagnostics

Owns reusable actionable formatting for errors and command messages.

Does not own lexical, syntax, or semantic diagnostic production, terminal rendering, process exit codes, logging policy, execution, filesystem operations, or provider specific translation.

Consumers can format an error or existing message without depending on application code. Structured language diagnostics remain owned by `language`.

Dependencies are limited to general error types. It must not depend on the CLI, language, provider, execution, filesystem, or configuration packages.

Verify with `cargo test -p diagnostics`.
