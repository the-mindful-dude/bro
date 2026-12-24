# bro

<p align="center">
  Filesystem commands that read like plain English.
</p>

<p align="center">
  <img src="assets/bro-terminal.svg" alt="Animated bro terminal showing clear filesystem commands and their results" width="100%">
</p>

<p align="center">
  <a href="docs/CLI.md">CLI reference</a>
</p>

## A different idea for the command line

bro is a filesystem management CLI written in Rust. It brings common file and directory operations into one consistent command interface.

But bro is about more than managing files. It is built around a simple principle: **commands should be easy to understand, remember, and predict.**

Many command-line tools optimize for the fewest keystrokes. Over time, short options, abbreviations, aliases, and special command patterns can make the interface harder to learn than the work it is supposed to simplify.

bro takes a different approach. It favors familiar words and explicit command shapes, while keeping resource words optional when the paths make the intent clear:

```bash
bro create main.ts packages/
bro create file main.ts
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro delete file old-notes.txt
```

This is intentionally more descriptive than a compressed command such as `bro -c -f main.ts`. The objective is not to make every command as short as possible. It is to reduce the mental effort required to use it.

Use `file` or `dir` when you want to enforce a resource type. Leave the resource word out for shorthand behavior: create infers from an existing path or trailing directory separator, while copy detects each source from the filesystem.

## Commands that feel consistent

The command grammar follows one predictable structure:

```text
bro [global-options] <action> [resource] [arguments] [options]
```

The action describes what you want to do. The resource is optional for commands that can infer it. Paths and options follow.

```bash
# Create files and directories together
bro create main.ts packages/

# Explicitly create only files or only directories
bro create file src/main.rs src/lib.rs
bro create dir src/commands src/services

# Copy a file or directory
bro copy main.ts backup/
bro copy src/ resource/

# Copy multiple sources, including files and directories
bro copy src/ packages/ -t project/

# Preview an operation
bro --dry-run copy src/ packages/ -t project/
```

bro creates missing parent directories when creating files and directories. Multi-source copy uses an explicit `--to` destination, so the destination is never confused with another source path.

## Designed for people and scripts

Human-readable output is the default. Use `--json` when another program needs a predictable response.

The JSON response uses a shared structure for command status, standard output, errors, command data, and execution metadata. The create and copy commands provide structured per-path results, including partial failures.

For large copies, bro displays a progress bar only when the operation is large enough to benefit from one. Small operations stay quiet and immediate.

<p align="center">
  <img src="assets/bro-json-workflow.svg" alt="Animated terminal showing bro returning a structured JSON response for a multi-file copy" width="100%">
</p>

## Learn the command interface

The [CLI reference](docs/CLI.md) documents command syntax, global options, destination behavior, JSON fields, exit codes, and examples.

bro is being developed as a focused filesystem tool. Its command surface is intentionally built around clear, repeatable language rather than a large collection of abbreviations and flags.
