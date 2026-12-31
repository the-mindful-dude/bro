# Command language and execution flow

**Scope:** This document describes the existing resource-oriented CLI command surface and its execution adapters. It is not the specification for the general-purpose Bro language and does not define the grammar for future `.bro` programs. The command parser and schemas are a CLI-specific compatibility surface pending the separation tracked in [issue #15](https://github.com/the-mindful-dude/bro/issues/15). Preserve existing CLI behavior during that work; resource/provider/execution contracts remain independently reusable.

This document describes the current implementation, not a future language proposal.

## The command path

A terminal command passes through several distinct layers:

1. **Process and terminal decoding.** The CLI entry point receives operating-system arguments. Clap currently decodes global process options and the command surface, including nested compatibility forms such as `create file`, `copy dir`, `find file`, and the nested `recover` and `config` actions. The CLI preserves native OS strings for filesystem paths where required.
2. **Language parsing.** The CLI language adapter separates pipeline segments and translates command tokens into the language crate's syntax representation. Source-text consumers use the source lexer/parser and build the same AST model. Shell token parsing is a compatibility input adapter; it is not the definition of command semantics.
3. **Schema validation.** The active `CommandCatalog` resolves aliases and validates positional arity, argument constraints, options, option values, defaults, conflicts, and source ranges. A successful validation produces a `CommandInvocation` with a canonical command name, named positional roles, normalized options, and ranges.
4. **Application adaptation.** The CLI application maps a validated invocation to a provider-neutral `OperationRequest`. A host-owned `ResourceBinding` resolves opaque user locators and declares the owning provider; the default CLI binding resolves filesystem paths, while an embedding host can supply another binding. This layer translates language intent into the provider contract; it should not re-parse command syntax.
5. **Planning and execution.** The request is placed in an `ExecutionPlan`. The selected `ExecutionEngine` previews and executes that plan. The default CLI configuration registers the filesystem provider with the provider-backed execution engine. A host can independently supply another execution engine and a `ResourceBinding`; plan routing follows the binding for operations without inputs and the input resource owner for operations with inputs.
6. **Output adaptation.** The application converts execution results into the command report and output contract. The terminal renderer decides whether to display human-readable or JSON output.

The language crate does not execute filesystem operations. The provider does not parse Bro syntax. The execution engine does not need to know whether a user typed a short option, long option, nested command, or pipeline stage.

## Why invocations have named roles

The same number of positional values can have different meanings depending on options. For example:

```sh
bro copy source destination
bro copy source-a source-b --to destination
```

The first form has two roles: `source` and `destination`. The second form has repeated `source` roles, while `--to` supplies the destination. The command schema selects the appropriate positional layout before producing the invocation. The host adapter reads those names; it does not infer that the last token is a destination.

The same rule applies to `move`. Conditional positional layouts are language-level syntax contracts and can be reused by source analysis, editor tooling, and any host that consumes the language frontend.

Resource-kind qualifiers such as `file` and `dir` remain accepted through the CLI's compatibility surface. The explicit `--kind KIND` option is now declared by the language schemas for create/copy/move/delete/find/list and is forwarded as a provider parameter. Resource kinds remain provider-defined; the language validates that a kind is present but does not enumerate every possible resource type.

## Current command surface

The examples below show the primary terminal forms. Global options can be supplied with commands; they are decoded by the CLI and placed into the application context.

### Resource operations

- `bro create PATH...` creates one or more resources. `bro create file PATH...` and `bro create dir PATH...` constrain the requested kind.
- `bro copy SOURCE DESTINATION` copies one resource. For multiple sources, use `bro copy SOURCE... --to DESTINATION`. The `-t` spelling is equivalent to `--to`. The `file` and `dir` nested forms add kind intent.
- `bro move SOURCE DESTINATION` and `bro move SOURCE... --to DESTINATION` follow the same destination rules as copy. It also accepts `--kind KIND`.
- `bro delete PATH...` moves resources into Bro's recoverable quarantine by default. `--permanent` bypasses recovery and permanently removes them. `file` and `dir` forms express a kind constraint; `--kind KIND` accepts provider-defined kinds.
- `bro write PATH... --content TEXT` writes the same UTF-8 content to each target. `-c` is the short option. Global `--force` controls replacement behavior in the filesystem provider.
- `bro find [file|dir] [QUERY] [SEARCH_FROM] [--auto]` searches resources. `--auto` requests case-insensitive matching; `--kind KIND` restricts the search to a provider-defined resource kind.
- `bro list [file|dir] [PATH]` discovers resources below a path. Global `--recursive` controls recursive discovery; `--kind KIND` expresses a provider-defined discovery filter.

### Recovery and configuration

- `bro restore RECOVERY_PATH [DESTINATION]` restores a quarantined resource. If the destination is omitted, Bro infers the original basename when the recovery entry contains it.
- `bro recover list [PATH]` lists recoverable entries. `bro recover purge [PATH] --older-than AGE`, `--retention`, or `--all` selects an explicit purge scope. Purging also requires the global `--yes` confirmation; `--dry-run` previews it.
- `bro config set KEY VALUE`, `get KEY`, `list`, and `unset KEY` manage global configuration.
- `bro env set NAME VALUE`, `get NAME`, `list`, and `unset NAME` manage environment configuration exposed by the CLI.
- `bro completions SHELL` generates shell completion scripts.

The primary `create`, `copy`, `move`, `delete`, `find`, `list`, `write`, `restore`, and `recover` operations execute from validated invocations. Resource-kind shorthand is normalized in the language layer, so CLI execution no longer strips `file`/`dir` prefixes or infers resource kinds by inspecting filesystem metadata before provider execution. `config` and `env` actions also execute from their language-assigned `action`, `key`/`name`, and `value` roles. Clap still decodes the terminal command enum for compatibility and global options, but these migrated command families no longer use that enum to determine their operation. Completion handling remains a CLI-specific service.

## Nested command action contracts

Nested command families use literal action variants in the language command schema. The selected action determines positional roles and arity before a CLI adapter receives the invocation.

Current validated forms include:

- `recover list [PATH]`
- `recover purge [PATH] --older-than AGE|--retention|--all`
- `config list`, `config get KEY`, `config set KEY VALUE`, and `config unset KEY`
- `env list`, `env get NAME`, `env set NAME VALUE`, and `env unset NAME`

The schema rejects unknown actions, missing values, and extra positionals. The same validator is used by source-text analysis and shell-token parsing, so editor analysis and terminal decoding share the action-specific contracts. Execution consumes the validated invocation directly: recover dispatches by the semantic `action` role and normalized options; config/env dispatch by action and named key/name/value roles. The CLI manager implementations remain host adapters for filesystem recovery and global configuration persistence, not syntax interpreters.

## Pipelines

A pipeline starts with a resource-producing command and adds stages separated by `and`. For example:

```sh
bro find dir docs . and copy to backup/
bro list . where type = file and extension = rs and sort name asc and take 10
```

The language adapter separates the stages. Each non-`where` stage is validated against the language-owned pipeline catalog. The `where` stage uses the shared language grammar and produces a boolean expression tree with SQL-like `and`/ `or` precedence and parentheses. The pipeline executor passes typed resource output between stages; it does not use arbitrary JSON fields as an implicit data contract. The first command is validated against its primary command schema and dispatched through the same invocation adapter registry as standalone commands, using the same host `ResourceBinding`. The binding-selected provider is preflighted for every provider-backed stage before the first command runs; the first command's published resource ownership is then checked, and each live stage is routed using its input resource owner.

Pipeline stages currently include `copy`, `move`, `delete`, `create`, `write`, `where`, `take`, `skip`, `reverse`, and `sort`. Their argument rules are defined by the pipeline catalog. For example, pipeline `copy to DESTINATION` consumes the selected input resources; it is not the same syntax as the top-level `bro copy SOURCE DESTINATION`.

## Host command adapters

The CLI application exposes a host-level command adapter registry keyed by the
canonical command identity produced by language validation. A host can replace
or extend one command implementation without changing its grammar, editing the
central dispatcher, or coupling the language frontend to a provider. Handlers
receive the application context and a validated `CommandInvocation`; they do
not receive raw shell tokens or Clap argument structs.

Built-in resource and recovery handlers live in the application adapter module and are independently registered by canonical command identity rather than sharing a monolithic execution match. A registered host adapter takes precedence over the built-in handler, allowing hosts and integrations to replace behavior incrementally. Config and environment commands are registered as built-in invocation adapters over a shared synchronized configuration store; shell completion remains CLI-owned. The legacy Clap fallback is limited to command families without a semantic invocation adapter. This seam is separate from the replaceable
provider execution engine: command adapters own command-level orchestration,
while execution engines own execution of provider operation plans.

## Boundaries and current limitations

- The language catalog is the authoritative place for command syntax and semantic argument roles.
- The CLI remains responsible for terminal decoding, global process configuration, presentation, and compatibility with native OS paths. Locator resolution and provider ownership are delegated to the host's `ResourceBinding` policy.
- Application adapters construct provider-neutral requests. A host-owned `ResourceBinding` resolves locators and selects provider ownership; the filesystem binding is only the default CLI policy, not a language requirement.
- An operation with input resources is routed to their declared provider. Mixed-provider inputs are rejected explicitly until cross-provider semantics are specified; Bro does not silently choose a provider or pretend that cross-provider copy/move is atomic.
- Execution engines are replaceable. A custom engine can receive an operation plan without the default filesystem provider performing the operation.
- Canonical command implementations are replaceable through the host adapter registry; built-in create/copy/move/delete/write/find/list/recover/restore handlers are separate registered functions and consume validated invocations rather than parsing CLI syntax.
- Clap remains the terminal argument decoder, but validated invocations are now the only application dispatch input. A missing adapter is an explicit dispatch error; the application invocation API no longer accepts a decoded Clap command as a compatibility argument. Configuration persistence is implemented in the application configuration service, outside pipeline execution.
- The current provider operation model is distinct from a future Bro Program IR execution engine. These resource operations should not be mistaken for execution of arbitrary Bro programs.
