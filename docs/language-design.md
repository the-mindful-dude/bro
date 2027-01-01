# Bro language design

**Status:** The canonical design baseline is [Bro Language Specification](language-specification.md). The general-purpose language is proposed and is not yet implemented by the current frontend. The existing resource-oriented command parser is a separate CLI application surface; it is not the general-purpose Bro grammar and is not the starting AST or semantic model for that frontend. Its separation is tracked in [issue #15](https://github.com/the-mindful-dude/bro/issues/15).

Bro should provide Rust-class static guarantees with less source ceremony. Names should read like names: variables, methods, functions, fields, and sequences are referenced directly. The @ character is reserved for declaration attributes, not ordinary references.

## 1. Ordinary source should stay ordinary

Variables are declared by name. Local types may be inferred; public contracts remain explicit.

~~~bro
user = load_user(user_id)?;
typed_user: User = load_user(user_id)?;

later_user: User;
later_user = load_user(user_id)?;

mut retries: U32 = 0;
retries = (retries + 1)?;
~~~

Functions and members use normal references:

~~~bro
public fn calculate_total(items: [Item]) -> Result<Money, Error> {
    total = items.iter().map(|item| item.price).sum()?;
    total
}

service.create_user(input);
user.email;
billing::calculate(amount);
~~~

The only declaration keywords are `fn`, `struct`, `class`, `enum`, `trait`, `impl`, `mod`, `use`, `type`, and `const`. There is no second spelling for declaring functions, classes, or variables.

## 2. @ is only for declaration attributes

The @ character introduces compile-time metadata attached to a declaration. It does not reference a value, function, or sequence.

~~~bro
@xiron::durable(store = "orders", key = "order_id")
public async fn process_order(
    order_id: OrderId
) -> Result<Receipt, OrderError> !{storage} {
    order = load_order(order_id).await?;
    save_receipt(order).await
}
~~~

Bro core does not provide durability by default. The Xiron integration can provide this attribute when its package is installed. Without that dependency, the compiler reports an unknown attribute rather than silently ignoring it.

Companies can add declaration-specific behavior in the same way:

~~~bro
@company::tracked
mut retries: U32 = 0;

@company::managed
public class Session {
    private id: SessionId,
}
~~~

Attributes are namespaced, versioned, type-checked, and valid only on declared target kinds. Package-provided attributes may contribute verified lowering or implementation strategies, but cannot bypass Bro's type, ownership, effect, or memory-safety checks. A package cannot silently redefine core keywords for every file.

Bro reserves a small set of core-defined attributes for language and host contracts that must not depend on an optional package. One proposed example is `@bro::isolate(profile = "untrusted")` on an explicit asynchronous execution unit. It requests a host-defined minimum isolation profile; it does not select Docker, a particular OCI image, WASM, or another vendor backend, and it does not grant filesystem, network, process, or secret capabilities. The host must enforce the requirement or reject execution. The detailed semantics and execution-boundary restrictions are specified in [Section 8 of the language specification](language-specification.md#84-isolated-execution-boundaries); the syntax remains a design proposal until the frontend and ProgramEngine contracts exist.

For collections, ordinary operations are sufficient:

~~~bro
user = users[index]?;
first = users.get(0)?;
for user in &users {
    print(user.name);
}
for user in &mut users {
    user.refresh();
}

updated_user = users.get(index)?.with_email(new_email)?;
users.set(index, updated_user)?;
~~~

An indexed read returns an optional reference. Checked writes use methods such as `set(index, value)`; no special sequence-reference sigil is needed.

## 3. One package workflow

A normal project has one manifest and one automatically maintained lockfile:

~~~toml
[package]
name = "billing"
version = "0.1.0"
edition = "1"

[dependencies]
http = "1"
xiron = "1"
~~~

Developers use one command surface:

~~~sh
bro new billing
cd billing
bro add xiron
bro add http
bro remove http
bro update
bro check
bro build
bro run
~~~

There is no separate extension manifest, plugin registry, language-profile file, or second lockfile. A package may provide ordinary libraries, compiler integrations, host services, or declaration attributes. The package manager resolves all of them through the same dependency graph. `bro.lock` is generated and maintained by Bro; developers do not edit it manually.

The manifest and commands above are the proposed user experience. They are not a claim that the general-purpose package manager is already implemented.

## 4. Imports and files

Source files use `.bro`. Module declarations map to deterministic paths; imports select names.

~~~text
billing/
├── bro.toml
├── bro.lock
└── src/
    ├── main.bro
    ├── lib.bro
    ├── users.bro
    └── users/
        ├── repository.bro
        └── service.bro
~~~

~~~bro
// src/main.bro
mod users;

use users::User;
use users::UserService;
use users::repository::SqlUserRepository;

public fn main() -> Result<Unit, AppError> {
    service = UserService::new(SqlUserRepository::connect()?);
    service.start()
}
~~~

`mod users;` in `src/main.bro` resolves to `src/users.bro`. `mod repository;` in `src/users.bro` resolves to `src/users/repository.bro`. There is no alternative `index.bro` or `mod.bro` convention.

## 5. Replaceable implementation, stable source

The .bro source program must not need to know which compiler implementation or vendor will build it. Bro should define a standard [Compiler Engine Protocol](architecture/compiler-engine-protocol.md) so independent teams can implement compiler providers in other languages, package and install them, and select them through the project manifest, build command, or trusted host configuration. Compatible replacement preserves source-language semantics and requires no application-source rewrite.

A compiler provider produces artifacts; a ProgramEngine executes compatible IR or artifacts. They are distinct contracts and must be selected and validated separately. The host must not run an artifact with an incompatible ABI or runtime.

Extensions should normally opt declarations into behavior with attributes or implement public traits. Changing the meaning of core syntax globally is a language fork, not a normal package install. That boundary prevents one dependency from unexpectedly changing every variable, class, or function in a project.

Bro is intended for general-purpose software: command-line applications, servers, desktop applications, distributed systems, data processing, and systems programming. The resource-oriented CLI is one current application, not the language's scope.

## 6. Reliability without compulsory ceremony

Bro should treat reliability as a language-level concern without forcing every user to adopt formal methods or extra runtime machinery. The normal safe-code rules remain mandatory: static type correctness, definite initialization, ownership and borrowing, safe resource lifetimes, explicit effects, and structured task semantics. Stronger contracts and assurance are opt-in and should be applied at the boundaries where they provide value.

### Optional contracts and assurance

Developers should be able to state preconditions, postconditions, invariants, and selected state-transition requirements on important declarations. Tooling should distinguish a statically established property from a runtime assertion and from a property it could not establish. No annotation must not be interpreted as proof, and Bro should not require contracts on every function.

An illustrative contract sketch—not frozen grammar—is:

~~~text
public fn withdraw(account: &mut Account, amount: Money) -> Result<Unit, Error>
    requires amount > 0
    ensures account.balance >= 0
~~~

### Resource and protocol lifecycle

Ownership and deterministic scope cleanup should cover more than heap memory. File handles, sockets, locks, database connections, and other owned resources need explicit lifecycle rules. Libraries should be able to encode legal state transitions in types, so a closed connection or committed transaction cannot be used as though it were still open.

External cleanup is not magic: a destructor must not be treated as an asynchronous remote commit, guaranteed rollback, or a place to hide fallible I/O. Operations that can fail or require confirmation need explicit methods and typed results. Cancellation and process termination must not be described as proof that external side effects were undone.

### Failure, uncertainty, and recovery

Fallible operations should expose typed errors. Distributed operations additionally need to distinguish a known failure from an outcome that is unknown because the request may have committed while its response was lost. Retry permission is separate from the error type and must be supported by idempotency, an idempotency key, conditional semantics, or provider reconciliation. Bro should not automatically retry arbitrary mutations or promise exactly-once external side effects.

Recovery may involve status reconciliation, compensation, or application-level intervention. Bro should make these paths expressible and diagnosable; an optional runtime such as Xiron may own durable scheduling, checkpointing, retry delivery, and restart recovery.

### Time, concurrency, and operability

Structured task scopes should define child ownership, joining, failure propagation, and cooperative cancellation. Optional deadlines should use monotonic time and propagate through task boundaries according to explicit rules. A cancellation request must not be represented as proof that a blocking foreign operation stopped immediately.

The platform should preserve source provenance and task/operation relationships so diagnostics and optional instrumentation can explain where work originated and how it crossed boundaries. It should interoperate with established tracing conventions rather than forcing a vendor or exporter. Test interfaces should allow clocks, random sources, schedulers, and external dependencies to be controlled where a host supports deterministic testing. These facilities are opt-in; ordinary applications should not require a telemetry backend or deterministic runtime.

### Security and cost visibility

Effects should describe what a function may do, while the host separately grants the authority to do it. Dependencies must not grant themselves permissions. Compiler and runtime tools should make important costs—allocations, copies, task creation, blocking, locking, and foreign calls—inspectable without promising that all abstractions are free.

These are design goals, not implemented features. The [Bro Vision](VISION.md) explains the principles, boundaries, prior art, non-goals, and unresolved design questions. The specification remains the place to settle exact language semantics and syntax.

## 7. What is implemented today

The current CLI product surface includes a resource-oriented command language. These are supported CLI examples, not general-purpose Bro application source. The command syntax remains a separate application concern and is not the canonical source grammar:

~~~sh
bro create file notes/today.txt
bro write notes/today.txt --content "Review the release plan"
bro find file README.md .
bro list . where type = file and extension = rs and sort name asc and take 10
bro copy notes/today.txt archive/today.txt
bro move archive/today.txt archive/old/today.txt
bro delete archive/old/today.txt
bro recover list
~~~

The general-purpose syntax and package behavior above remain design targets. The existing command frontend does not compile these general-purpose programs to ProgramIR; a separate general-purpose lexer, parser, AST, semantic analysis, and lowering path is required.

## Related architecture

- [Bro Vision](VISION.md)
- [Bro Compiler Engine Protocol](architecture/compiler-engine-protocol.md)
- [Language Specification](language-specification.md)
- [Language packages and frontends](architecture/language-packages.md)
- [Common Intermediate Representation](architecture/common-ir.md)
- [Compiler backends and artifacts](architecture/compiler-backends.md)
- [Execution engines and host capabilities](architecture/execution-engines.md)
