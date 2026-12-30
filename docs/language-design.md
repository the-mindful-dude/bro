# Bro language design: simple source, replaceable implementations

**Status:** This is a design direction and worked syntax proposal. The general-purpose examples in this document are illustrative; they are not accepted by the current CLI parser and do not describe an implemented general-purpose compiler.

Bro should make programs easier to read without making their meaning harder to determine. The goal is a small language that feels close to plain English while retaining the precision expected from a programming language.

The key idea is simple: **a program describes intent and meaning; the host selects the implementation that realizes it.** The syntax should not need to change just because a compiler, execution engine, target, or host changes.

## Design principles

1. **Readable first.** Prefer words such as `for each`, `when`, `otherwise`, `is`, `at least`, and `contains` when they make intent clearer than punctuation-heavy alternatives.
2. **A small core.** Start with a compact set of declarations, values, conditions, iteration, functions, calls, and explicit actions. Add syntax only when it earns its place.
3. **Plain-English-like, not free-form English.** Bro source must follow a defined grammar. Do not make the compiler guess what a sentence means or depend on an AI interpretation step.
4. **One meaning.** The same source and semantic-version contract must mean the same thing regardless of which compatible compiler or host is selected.
5. **Visible effects.** File, network, process, clock, and other externally observable actions must be represented in semantics and checked against host permissions. They must not appear as hidden consequences of ordinary-looking expressions.
6. **Types without ceremony.** Infer common types where the meaning is clear; allow explicit types where inference is ambiguous, where an interface is public, or where stability requires it.
7. **Useful diagnostics.** Every error should point to the relevant source range and explain what is wrong. Incomplete editor input should remain analyzable.
8. **No implementation names in source.** A source file should not depend on a compiler brand, runtime, operating system, or vendor-specific execution engine unless it deliberately declares a non-portable extension.

## What users can write today

The current product surface is the resource-oriented CLI command language. These are supported command forms, not examples of the future general-purpose language:

~~~sh
# Create and write a resource.
bro create file notes/today.txt
bro write notes/today.txt --content "Review the release plan"

# Find and filter resources.
bro find file README.md .
bro list . where type = file and extension = rs

# Compose a typed resource pipeline.
bro list . where type = file and extension = rs and sort name asc and take 10

# Copy, move, delete, and recover resources.
bro copy notes/today.txt archive/today.txt
bro move archive/today.txt archive/old/today.txt
bro delete archive/old/today.txt
bro recover list
~~~

The CLI uses a shared language-owned lexer/parser and command validation path, then adapts validated invocations into provider-neutral operations. The filesystem provider is the default host implementation; SQLite is an optional persistent resource provider. This current command language is useful in its own right, but it is not yet a general-purpose application language.

## Proposed general-purpose source shape

The following examples illustrate the intended feel. They are **not implemented syntax** and should not be used as proof that the current CLI can compile or execute these programs.

### Filtering and acting on data

~~~bro
let overdue_orders be orders
    where status is "open"
      and due_date is before today

for each order in overdue_orders:
    send reminder to order.customer
    set order.status to "reminded"
~~~

The intended reading is straightforward:

- `let ... be ...` gives a value a name.
- `where` filters a collection using a structured condition.
- `for each ... in ...` iterates over the selected values.
- `send reminder to ...` is an explicit action with an externally visible effect.
- `set ... to ...` expresses a state change.

The final language must define the types, evaluation order, error behavior, and required effects of each construct. The example does not imply that a network service, database, or `orders` collection is built into the language.

### A small function with a condition

~~~bro
define discount for order:
    when order.total is at least 100:
        return order.total times 0.9
    otherwise:
        return order.total
~~~

This illustrates a word-based condition and block structure without braces or semicolons. The eventual grammar must make precedence, number conversion, decimal behavior, and branch result types explicit. A friendly spelling must not weaken semantic precision.

### Explicit types where they help

A public boundary or a place where inference is not sufficient could use an explicit type:

~~~bro
let retry_limit be 3 as integer
let customer_name be "Ada" as text
~~~

These spellings are provisional. The type system should not force annotations on every local value, but public interfaces and cross-language boundaries need explicit, versioned contracts.

## How implementation replacement should work

The source program and its semantic contract remain unchanged while the host changes the compiler or execution implementation:

~~~text
                     one Bro source program
                              |
                              v
                     language frontend
                              |
                              v
                 verified Bro ProgramIR
                              |
                              v
                 verified IR transformations
                              |
                +-------------+-------------+
                |                           |
                v                           v
          compiler choice A            compiler choice B
                |                           |
                v                           v
          artifact A                    artifact B
                |                           |
                v                           v
          host/engine A                 host/engine B
~~~

A host chooses an implementation using its build and deployment policy. The source does not say `use Rust`, `run on Xiron`, or `compile with vendor X`. A backend is eligible only when it declares support for the required language semantics, dialects, features, target, interfaces, and artifact contract.

Replacing an implementation is not permission to change behavior. Compatibility needs conformance tests over outputs, errors, state changes, effects, and boundary behavior. If an implementation cannot preserve a required feature, Bro must reject the selection or require an explicit adapter.

## How this relates to the current implementation

The repository has several genuine pieces of this design:

- A language frontend contract and deterministic language registry.
- Immutable language profiles with exact language dependency resolution.
- Host-registered, versioned IR dialect descriptors and exact dialect dependency checks.
- A typed, serializable schema-1 ProgramIR with a verifier.
- Function effect upper bounds checked across direct calls and dialect operations.
- A deterministic IR pass manager that verifies each pass result.
- A constant-folding pass for same-block integer and finite floating-point additions.
- A separate, replaceable resource-plan execution engine and provider abstractions.

The complete general-purpose path is not yet implemented:

- The built-in command frontend does not lower general-purpose programs to ProgramIR.
- No independently authored general-purpose frontend has demonstrated end-to-end lowering.
- The current composition compiler interface consumes composition units with source text; it does not consume verified ProgramIR.
- No production compiler backend currently demonstrates real code generation from ProgramIR.
- No general-purpose ProgramEngine currently interprets ProgramIR or runs those artifacts.

Those boundaries must be closed with real implementations and end-to-end tests before the proposed source examples become supported Bro programs.

## Syntax decisions that must be specified before implementation

The first language version should settle:

- Identifiers, modules, imports, values, mutability, and public declarations.
- The core type system, inference limits, numeric rules, strings, collections, and optional values.
- Conditions, boolean precedence, iteration, functions, returns, and error handling.
- Effect names, effect propagation, host permissions, and how declarations map to ProgramIR.
- Source locations, diagnostics, formatter behavior, and incomplete-input recovery.
- Semantic versioning and compatibility rules for standard declarations and interfaces.

Do not start by adding a large keyword catalogue. Implement a small, coherent subset, lower it to verified ProgramIR, and prove that two compatible implementations preserve its observable behavior. Then grow the language from tested use cases.

## Non-goals

- Parsing arbitrary English sentences as executable programs.
- Requiring every user to understand compiler internals or runtime selection.
- Baking one compiler, target, runtime, scheduler, or deployment system into source syntax.
- Claiming arbitrary language interoperability without typed interfaces and an explicit serialization or ABI contract.
- Pretending the current resource CLI is already a general-purpose programming language.
