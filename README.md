# bro

<p align="center">
  A programming-language platform for defining, composing, and tooling languages.
</p>

<p align="center">
  <img src="assets/bro-terminal.svg" alt="Animated bro terminal showing filesystem commands" width="100%">
</p>

<p align="center">
  <a href="docs/CLI.md">CLI reference</a>
</p>

## A language platform, with a practical CLI

bro is a resource-management CLI written in Rust. Its built-in commands currently focus on files and directories, while its command language and typed output model are designed to support other resource providers.

Its central principle is simple: **commands should be easy to understand, remember, and predict.** bro favors familiar words and explicit command shapes over compressed flags and abbreviations.

Resource words are optional when paths and filesystem metadata make the intent clear. Use `file` or `dir` when you want to enforce a resource type.

```bash
bro create main.ts packages/
bro create file main.ts
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro delete old-notes.txt
bro delete dir cache/ --recursive
bro move src/ resource/
bro find file README.md ./src/
bro find dir packages ./
bro find file rust --auto
bro list .
bro list file
bro list dir . -r
bro list dir . -r -e node_modules -e docs
bro list . where type = file and extension = rs or name contains README
bro list . where '(' type = file or name contains README ')' and extension = rs
bro list file ./src --exclude-defaults
bro move main.ts backup.ts
bro find dir docs/ . and create file README.md and write file "Hello" --force
```

## Consistent command grammar

```text
bro [global-options] <action> [resource] [arguments] [options]
```

- `create` creates files and directories.
- `copy` copies one or more files or directories.
- `move` moves one or more files or directories.
- `delete` removes files or directories.
- `find` searches recursively by name or file content.
- `list` displays files and directories, or a selected resource type, in a compact tree.
- `write` writes UTF-8 content to one or more files.
- `where` filters typed results using SQL-style predicates with `and` and `or`.
- `and` chains filesystem actions through typed results, with preflight type checks and dry-run propagation.
- `config` manages persistent global defaults, while `env` stores typed bro-managed named values.

Create, copy, move, delete, find, list, and write use a shared command interface. Commands publish a versioned, provider-neutral resource output for reliable pipeline composition. Create, copy, move, delete, find, and list support shorthand forms where the resource type can be inferred, plus explicit `file` and `dir` forms where a type restriction is useful. Multiple copy or move sources use `--to` or `-t` to make the destination unambiguous.

## Designed for people and scripts

Human-readable output is the default. Use `--json` for a stable response envelope with command status, stdout, stderr, structured per-item data, and execution metadata. Operations continue after an individual path fails and return a non-zero exit code if any item fails.

Use `--dry-run` to preview supported operations, including complete command pipelines. Use `--force` to replace conflicting destinations during copy or move, and `--recursive` to remove non-empty directories or traverse nested directories with `list`.

<p align="center">
  <img src="assets/bro-json-workflow.svg" alt="Animated example of bro structured JSON output" width="100%">
</p>

## Development

Install a development build into `~/.local/bin`:

```bash
bash scripts/install-dev.sh
```

Remove only the symlink and binary owned by this checkout:

```bash
bash scripts/uninstall-dev.sh
```

Run the local CI checks:

```bash
bash scripts/script.sh
```

The GitHub Actions workflow runs compilation checks, Clippy, Rust tests, and shell syntax checks on pushes and pull requests targeting `main` or `dev`.

See the [CLI reference](docs/CLI.md) for complete syntax and behavior.

## Documentation

- [Complete CLI reference](docs/CLI.md)
- [Command-by-command documentation](docs/commands/README.md)
- [Shell completion guide](docs/commands/completions.md)
- [Core architecture and library API](docs/architecture.md)
- [Replaceable execution engines](docs/execution-engines.md)
- [Stable language and replaceable implementations](docs/language-portability.md)


## Language composition

Bro's public Rust API exposes a target-neutral composition model through `bro::language::ir`. Components declare their implementation language, typed input/output ports, source provenance, dependencies, and explicit cross-language boundary contracts. Replaceable compiler backends can consume a validated composition unit and return opaque artifacts without executing them.

The core does not require a particular runtime, provider registry, or execution engine. Rust, Go, C, and other language toolchains can be integrated behind independently selected compiler backends. Cross-language calls require explicit interoperability contracts; Bro does not assume that different languages share an ABI or memory model.

See [core architecture](docs/architecture.md) for the language/compiler/runtime separation and current limitations.


## Stable language, replaceable implementation

Bro is being designed so a program's source language and semantic contract can remain stable while its compiler implementation changes. The public compiler registry selects a backend per component language, so a host can independently replace its Rust, Go, C, or custom compiler without rewriting unrelated components.

This is not permission for backends to change program meaning. A replacement must satisfy the language semantic version, declared features, and component interface contracts. Bro is building toward conformance suites and versioned compatibility rules to make that requirement testable. Linking and execution remain host responsibilities; Bro does not require one universal runtime.
