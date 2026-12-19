# bro

**A practical filesystem management utility for the command line.**

bro is a Rust-based command-line application for working with files and directories through one consistent interface. It brings common filesystem operations together under a predictable command model: action first, resource second, followed by the arguments and options needed to complete the operation.

The goal is to make routine filesystem work easier to understand, easier to repeat, and straightforward to automate. Instead of remembering a different command shape for every operation, users work with a small set of consistent verbs such as **create**, **find**, **copy**, **move**, and **delete**.

## Why bro

Filesystem work is part of almost every development workflow. Creating project files, locating source code, inspecting directories, moving resources, and cleaning up generated files are ordinary tasks, but the commands and conventions used to perform them can vary across shells and operating systems.

bro aims to provide a focused, coherent interface for these operations. Its command structure is designed to be predictable, its defaults are intended to avoid accidental overwrites, and its output is designed to work both for people in a terminal and for scripts that need structured data.

bro is not intended to replace a shell or become a general-purpose command interpreter. It concentrates on filesystem management and keeps shell responsibilities such as changing the current shell directory out of scope.

## What it is for

bro is being designed for workflows such as:

- **Project setup:** create nested directories and files without having to create each parent directory separately.
- **Codebase discovery:** find files by name or locate text within files, with controls for hidden paths, patterns, and search depth.
- **Everyday file management:** list, read, write, copy, move, and delete files or directories through a consistent command grammar.
- **Inspection and maintenance:** examine filesystem metadata and prepare cleanup operations.
- **Automation:** use **--json** for structured output and **--dry-run** to preview supported changes before applying them.

## Command model

The interface follows this structure:

~~~text
bro [global-options] <command> [resource] [arguments] [options]
~~~

The main command groups planned for the first stable interface are:

~~~text
bro
├── create
│   ├── file
│   └── dir
├── find
├── list
├── read
│   └── file
├── write
│   └── file
├── copy
│   ├── file
│   └── dir
├── move
│   ├── file
│   └── dir
├── delete
│   ├── file
│   └── dir
├── info
└── config
    ├── show
    ├── path
    ├── init
    └── set
~~~

A few examples illustrate the intended workflow:

~~~bash
# Create files and directories, including missing parent directories
bro create file workspace/src/main.rs
bro create dir workspace/config

# Find resources by name or text content
bro find -n "main" workspace
bro find -c "TODO" workspace/src

# Inspect and manage resources
bro list workspace/src --long
bro read file workspace/src/main.rs
bro write file notes.txt "Review filesystem behavior"

# Copy, move, and remove resources
bro copy dir workspace backup
bro move file notes.txt archive/
bro delete dir workspace/cache --recursive
~~~

Creating a file or directory automatically creates any missing parent directories. Recursive directory deletion is explicit: **--recursive** is required, and that flag is sufficient. It does not require **--yes**.

## Output and automation

Human-readable terminal output is the default. Commands that return structured results will also support JSON through the global **--json** option.

Common options such as **--force**, **--recursive**, **--verbose**, **--cwd**, and **--dry-run** are designed to behave consistently across the commands where they apply. Global options can be placed before or after the command.

See the [CLI reference](docs/CLI.md) for the complete command grammar, option behavior, path resolution rules, and examples.

## Project status

bro is in early development. The current repository contains the initial Rust project structure and a basic command-line scaffold. The README and CLI reference describe the intended first-version interface; they are a design specification, not a claim that every documented command or option is already available in the current binary.

Implementation will proceed incrementally against that documented interface. The initial scope is deliberately limited to core filesystem operations and configuration. Broader features such as directory trees, duplicate detection, filesystem statistics, batch operations, and filesystem watching can be considered after the core behavior is established.

## Development

The project uses Cargo.

~~~bash
cargo check
cargo test
cargo fmt --check
cargo build --release
~~~

The executable is produced under **target/release/** after a successful release build.

## Documentation

- [CLI reference](docs/CLI.md): command syntax, resources, options, global flags, and behavior.
