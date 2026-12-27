# Cargo Workspace and Crate Ownership

<p align="center">
  <img src="assets/workspace.svg" alt="Bro workspace and crate dependency graph" width="100%">
</p>

The root is a Cargo workspace manifest only. Application source belongs under apps/; reusable logic belongs under crates/. Do not restore a root-level src/.

## Repository structure

~~~text
bro/
├── AGENTS.md
├── Cargo.toml
├── Cargo.lock
├── README.md
├── apps/
│   └── bro-cli/
│       ├── Cargo.toml
│       ├── README.md
│       └── src/
│           ├── main.rs
│           ├── app/
│           ├── cli/
│           ├── language/
│           ├── output/
│           └── utils/
├── crates/
│   ├── bro-config/
│   ├── bro-core/
│   ├── bro-diagnostics/
│   ├── bro-execution/
│   ├── bro-filesystem/
│   ├── bro-language/
│   ├── bro-provider/
│   └── bro-resource/
├── docs/architecture/
├── scripts/
└── todos/TODO.md
~~~

Each crate directory contains its own manifest, README, and private source tree. The bro-core directory is the package source for the public crate named bro; it is a deliberately small facade that re-exports the documented APIs from the other crates.

## Crate responsibilities

### bro-language

Owns the source-text lexer, parser, AST and language-service API, source-aware diagnostics, completion and hover, and the initial composition IR and compiler-backend contracts.

It does not own filesystem behavior, providers, CLI parsing, execution engines, compiler toolchains, artifact loading, or runtime lifecycle. Its current domain dependency is the public resource descriptor contract used by resource predicates.

### bro-resource

Owns resource identity, extensible resource kinds, opaque provider-owned locations, attributes, and the versioned typed output contract.

It does not resolve locations, perform provider operations, parse source languages, or execute plans.

### bro-provider

Owns operation kinds, requests, provider capabilities, plan structures, result structures, provider validation, registry preflight, and the reference in-memory provider.

It depends on bro-resource public types. It does not own the CLI, filesystem manager implementation, compiler backend selection, or host execution policy.

### bro-execution

Owns the host-replaceable engine interface and its optional provider-backed implementation for resource-operation plans.

It depends on bro-provider contracts. It does not execute compiler artifacts, define language semantics, implement a scheduler, or supervise worker processes.

### bro-filesystem

Owns low-level filesystem operations, copy/create/delete behavior, path handling, and safety properties.

It does not define generic resource identities, parse Bro syntax, register providers, read global configuration, or render CLI output.

### bro-config

Owns the global configuration model, serialization, path resolution, typed values, and configuration validation.

It does not own command policy, language semantics, provider behavior, or terminal presentation.

### bro-diagnostics

Owns reusable actionable error formatting.

It does not parse source, render terminal UI, decide process exit codes, or execute operations.

### bro-core (public package name bro)

Owns the compatibility facade and public top-level documentation. It re-exports intentionally public modules. It contains no duplicate implementation and must not become a dumping ground for unrelated code.

### apps/bro-cli

Owns Clap types, shell argument compatibility, CLI orchestration, command managers, filesystem provider adapter, human-readable reports, JSON response presentation, terminal UI, and process exit behavior.

It consumes the public workspace APIs. No reusable crate may depend on this application.

## Package README contract

Every package README must explain purpose, owned responsibilities, explicit non-goals, public API, allowed dependency direction, and verification commands. Update it whenever package ownership or public API changes.
