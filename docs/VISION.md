# Bro Vision

**Status:** This document defines the intended direction of Bro. It describes what Bro should become, not what the repository currently implements. Every capability described here is a design objective until it is specified, implemented, verified, and documented as supported.

## What Bro is

Bro is intended to be a general-purpose, statically typed programming language and a programming-language infrastructure platform.

The language should let developers express applications, services, libraries, command-line tools, distributed systems, and systems software with a compact and consistent source language. The platform should preserve program meaning through a typed semantic representation, verification, transformations, interchangeable compiler backends, and separately selected execution hosts.

Bro is not intended to be a thin syntax layer over one compiler, a wrapper around one runtime, or a language whose source is coupled to a particular vendor's scheduler, allocator, deployment system, or workflow engine. Bro should own the language and platform contracts that define program meaning. It may integrate external implementations where they satisfy those contracts, but an integration must not become an accidental dependency of the language itself.

The resource-oriented command-line application is one application of the wider project. It is not the definition or limit of the general-purpose language.

## The problem Bro should address

A program can be syntactically valid, type-correct, and still be difficult to trust in production.

Real systems own resources that must be released, coordinate work that can be cancelled, communicate over networks that can fail partway through an operation, and depend on permissions that should not be available to every component. They also need to be debugged while running, tested under failure, and changed without accidentally breaking behavior that other components rely on.

Programming languages and their ecosystems already contain strong ideas for parts of these problems. Ownership systems help control memory and resource lifetimes. Contract systems let authors state obligations and guarantees. Effect systems describe classes of side effects. Structured concurrency gives related tasks a bounded lifetime. Distributed-systems guidance explains why retries require idempotency and backoff. Tracing standards connect work across process boundaries.

Bro's opportunity is not to claim that these ideas are new. It is to make them fit together as a coherent language and platform, with precise semantics, compiler visibility, usable tooling, and replaceable implementations.

The goal is to help developers reason about important properties of a program before deployment, while it is running, and when something goes wrong.

## Reliability should be available, not imposed

Reliability is a design priority, not a mandatory programming style.

Bro should provide a strong baseline in safe code. The compiler must enforce the language's type, initialization, ownership, borrowing, memory-safety, and concurrency rules. Those rules define what a valid safe Bro program means; they are not optional warnings that a backend may ignore.

Stronger assurances must remain under the developer's control. A developer should be able to add contracts to a payment calculation, a public API, a security boundary, or a critical state transition without being required to annotate every function in a small utility. A team should be able to request more static analysis or runtime checking for a critical subsystem without imposing that cost on every package in the application.

Bro should support a spectrum of assurance:

- The language's normal static rules apply to all safe code.
- A developer may state additional preconditions, postconditions, invariants, and state-transition requirements where they matter.
- Tooling may check a declared condition statically when it can, report when it cannot establish the condition, or offer runtime checking when that mode is selected.
- Specialized analysis, deterministic test controls, instrumentation, and durable execution may be enabled through explicit tools, libraries, host policy, or package-provided declaration attributes.

A runtime assertion is not a mathematical proof. A static-analysis result is not a proof unless the analysis actually establishes the stated property under its documented assumptions. Bro's diagnostics and build results must distinguish these outcomes. The absence of a declared contract must never be presented as evidence that a function has been formally verified.

Bro must not force users to write contracts for every declaration, require formal proof for ordinary applications, emit telemetry by default, impose a durable runtime, or silently add retries. Stronger guarantees should be explicit and proportionate to risk.

The exact syntax and control surface for selecting assurance levels remain design decisions to settle with prototypes. This vision does not introduce a separate user-managed language-profile or extension manifest.

## A simple language with explicit meaning

The general-purpose language should remain compact. One construct should have one spelling and one semantic rule. Values, functions, methods, fields, and collection elements should use ordinary identifiers and paths.

The @ character should remain reserved for declaration attributes. It should not be used as a normal reference operator. An optional package may use a namespaced attribute to opt a particular declaration into specialized behavior, but a package must not silently redefine Bro's core keywords or change the meaning of every declaration in a project.

The language should favor static types, explicit visibility, ownership and borrowing, exhaustive handling of closed variants, Option for absence, and Result for fallible operations. Conversions that can lose information should be explicit. Unsafe operations and foreign boundaries should be visible and auditable.

Conciseness must not come from hidden control flow, implicit host access, ambiguous conversions, or surprising runtime behavior. Bro should be approachable without weakening the semantic rules needed to reason about larger programs.

## Contracts and optional assurance

Bro should let developers describe properties that ordinary types cannot fully express.

Contracts may include preconditions that describe what callers must establish; postconditions that describe what an implementation promises on successful completion; invariants that must hold at selected boundaries or throughout a type's valid states; state-transition rules that describe which operations are permitted in a given state; and effect and capability requirements that describe what a function may access or change.

These contracts should be attached to the smallest useful boundary: a function, method, type, operation, or module interface. They should be visible to callers and tools, rather than buried only inside implementation comments.

When a contract is selected for checking, Bro should use the strongest available mechanism without overstating its result. Some expressions may be statically provable; some may be checked at runtime; some may remain unproven because they depend on external state or unsupported reasoning. Tooling should explain which case applies.

Contract enforcement should preserve normal debugging and release choices. Teams may decide that selected assertions remain enabled in production, while other checks are development-only. That policy should be explicit. Disabling an optional assertion must not disable the language's core memory-safety or type rules.

A contract is a declaration of an obligation, not a guarantee that the real world will cooperate. A postcondition can describe the result of an operation under its stated assumptions; it cannot prove that a remote server will always be available.

## Resource lifecycle and protocol correctness

Resource correctness should extend beyond memory.

Programs use files, sockets, database connections, locks, transactions, temporary storage, child processes, and external sessions. Each resource has a lifecycle. Some resources must be released; others have protocols that allow only certain operations in certain states.

Bro should build on ownership, borrowing, and deterministic destruction to make resource ownership visible. Owned resources should have clear cleanup behavior when a scope ends, including on ordinary early returns and typed failures. Shared access should require explicit sharing and synchronization.

However, Bro must distinguish local cleanup from external work. A destructor should not be treated as a place to perform an awaited network request, guarantee a remote rollback, or perform other fallible work that cannot be reported to the caller. Operations such as committing a transaction, flushing durable data, closing a protocol session, or confirming a remote resource deletion should have explicit APIs and typed outcomes. Scope cleanup can provide a safe fallback, but it cannot promise that an unavailable service accepted a cleanup request.

Libraries should model resource protocols through types and consuming state transitions. A transaction, for example, may expose commit and rollback only while it is open. A connection may distinguish connected, closing, and closed states. The compiler should reject invalid transitions when the type and ownership model contains enough information to do so. More advanced protocol checking may be opt-in rather than mandatory for every user-defined type.

The design must cover early returns, errors, cancellation, abnormal termination boundaries, and partial initialization. It must also state what cannot be guaranteed after process termination or machine failure.

## Explicit failure, uncertainty, and recovery

Bro should make failure part of the program's declared behavior.

Ordinary fallible functions should use typed results rather than relying on exceptions as the primary recoverable-error mechanism. A caller should be able to see which failures an operation may return and decide how to handle them. Cancellation, timeout, authorization failure, validation failure, resource exhaustion, and infrastructure failure should not be collapsed into one indistinguishable error.

Distributed systems require an additional distinction: a failed attempt is not always proof that the operation failed.

A client may send a request, the remote system may commit it, and the response may be lost. The client then has an indeterminate outcome. Retrying blindly can repeat a payment, create a duplicate record, or perform another external side effect.

Bro should make it possible to model at least these facts separately:

- The operation is known to have completed.
- The operation is known not to have completed.
- The operation's outcome is unknown and needs reconciliation.

Retry permission must be a separate property or policy, not an automatic consequence of receiving an error. Retrying is safe only when the operation's idempotency contract, idempotency key, conditional request, or provider reconciliation mechanism makes it safe. Retry policy should also state its limit, deadline, backoff, jitter, and failure behavior. The language or standard library must not silently retry arbitrary mutations.

Recovery is not synonymous with retry. Recovery may mean reading the provider's operation status, reconciling a committed result, compensating a completed action, or asking an application owner to resolve an ambiguous outcome. Bro should provide typed interfaces for these choices while leaving domain-specific policy explicit.

Bro must not promise exactly-once external side effects. Exactly-once behavior cannot be inferred merely from a local function signature or from a durable task runner. The guarantees of a remote provider, transaction boundary, idempotency store, and recovery protocol must be stated separately.

## Time, cancellation, and concurrent work

Concurrent work should have visible ownership and bounded lifetimes.

Bro should favor structured task scopes. A parent operation owns the child tasks it starts, joins them before leaving the scope, and has an explicit policy for child failure. Cancellation should propagate through the task structure unless a documented boundary says otherwise. Detached work should require an explicit host capability or service; it should not happen accidentally because a task was spawned.

Cancellation is cooperative. The language and runtime must define where cancellation is observed, what happens to child tasks, and how cancellation interacts with cleanup. A scheduler cannot safely claim that it has stopped arbitrary blocking foreign code simply because a cancellation token was set.

Deadlines should be expressible and should use a monotonic time source for elapsed-time decisions. A wall clock can change because of synchronization or administrative adjustment; deadline measurement should not depend on wall-clock corrections. A parent deadline may be inherited by child operations, with explicit rules for shortening or overriding it. Timeouts should not leave hidden unmanaged work running after the caller believes the operation has ended.

Cancellation, timeout, and external-operation outcome are distinct. Cancelling a task after it has sent a remote mutation does not prove that the mutation was rolled back. That result may still be indeterminate and require reconciliation.

Channels and queues should make capacity and backpressure explicit. The default should not be an unbounded queue that can silently consume memory under load. Scheduler implementations should be replaceable, but they must satisfy the same observable task, cancellation, ordering, and failure contracts.

## Security through effects and explicit authority

Type safety does not establish permission to read a file, open a network connection, spawn a process, access a secret, or inspect an environment variable.

Bro should make effects visible in function contracts and separate those declarations from actual permission grants. A function may state that it requires network access; only the host can provide a capability that authorizes a particular client, destination, or operation. Source code and package attributes must never grant their own authority.

The goal is least-authority composition: a component receives only the capabilities needed for its work. Dependencies should not inherit every permission held by the application merely because they are linked into it. Foreign-function calls, unsafe memory operations, and trusted compiler extensions need explicit boundaries and documented assumptions.

This design should complement operating-system permissions, process isolation, sandboxing, and deployment policy. A compiler-level capability check is not a replacement for those controls.

## Operability and useful diagnostics

Bro should make program behavior easier to inspect without requiring one telemetry vendor or logging framework.

The compiler and runtime should preserve enough source provenance and execution structure to connect diagnostics to the responsible function, task, resource transition, or external operation. Runtime instrumentation should be able to correlate related work across asynchronous tasks and process boundaries. The platform should interoperate with established tracing and metrics conventions rather than inventing an incompatible telemetry ecosystem.

Instrumentation should be opt-in and configurable. A small command-line tool should not need a tracing backend. A production service should be able to enable structured events, traces, metrics, and execution diagnostics without rewriting its business logic. Sensitive values and secrets must not be captured or propagated by default.

Diagnostics should explain more than the final error message. Where the host exposes the necessary information, they should help identify the operation, task ancestry, relevant deadline, cancellation cause, provider or external boundary, and whether an outcome is known or indeterminate. They must distinguish confirmed facts from inferred hypotheses.

## Deterministic testing and reproducible investigation

The language and standard interfaces should make important sources of nondeterminism replaceable in tests.

Applications should be able to inject clocks, random sources, schedulers, and external service interfaces rather than relying on hidden process-global state. Test tooling should support controlled time, deterministic scheduling where an engine provides it, fault injection, repeatable inputs, and replayable diagnostic evidence.

Bro should not claim that all production execution is deterministic. Network services, operating systems, hardware, remote providers, and concurrent events remain external influences. The objective is to make dependencies on those influences explicit and to provide tools for reproducing selected behaviors.

Deterministic simulation, property-based testing, fuzzing, and fault injection should be available as complementary tools. They can explore many failure sequences, but no finite test campaign proves the absence of every possible defect.

## Performance that can be inspected

Bro should aim for predictable performance through static types, explicit ownership, bounded concurrency, and well-defined host contracts. It should not promise that every abstraction is free or that every program is automatically optimal.

Compiler and runtime tools should make important costs easier to see: allocations, copies, ownership transfers, task creation, blocking operations, lock contention, and expensive foreign calls. Optimization explanations should identify the assumptions used. A compatible backend may optimize differently, but it must preserve the language's specified observable behavior.

## Replaceable implementations with preserved meaning

A Bro program should not need to name a compiler vendor, scheduler, allocator, or execution engine in its source.

Bro should own a typed, versioned semantic representation with verifiers and explicit transformation contracts. Frontends should preserve source meaning when lowering into that representation. Compiler engines should consume verified ProgramIR through a standard, versioned, language-neutral provider contract and produce artifacts. A provider may be implemented and maintained by an independent team in another programming language. It must not need to change the user's .bro source or redefine Bro's semantics.

Compiler engines should be independently installable, selectable, replaceable, and testable. A project may prefer a provider package in its normal bro.toml manifest; a host or command-line build may select or override a compatible provider. The exact provider and toolchain are pinned or recorded in build provenance. Compiler selection is never a vendor-specific keyword in application source. The source program remains the same when a compatible compiler provider is changed.

The proposed Bro Compiler Engine Protocol (BCEP) defines discovery, capability negotiation, compilation requests, diagnostics, artifact transfer, cancellation, health, versioning, provenance, and conformance. Its first normative wire binding should use Protocol Buffers and gRPC, allowing independent providers to implement the same typed service contract without sharing a native Rust ABI. Bro owns the protocol and semantic contract; providers own their code-generation strategies and toolchain choices.

A compiler produces an artifact. A separate ProgramEngine or host decides how a compatible artifact or supported semantic representation is executed. Changing a compiler provider does not automatically change the ProgramEngine. The host must verify that the artifact's target, ABI, runtime requirements, and execution engine are compatible. Hosts own deployment, process supervision, isolation, resource limits, and service configuration.

Xiron is an important optional integration for durable execution and workflow orchestration. It should be usable where its guarantees are needed, but Bro must remain useful without it. Bro should describe resource operations and their idempotency or reconciliation requirements; Xiron should own the durable workflow scheduler, checkpointing, leases, retries, timers, and restart recovery that belong to its runtime. Bro must not create a competing Xiron workflow engine or claim that Xiron makes arbitrary external side effects exactly once.

## What should make Bro valuable

Bro should not be marketed as the first language to have ownership, contracts, effects, structured concurrency, typed errors, capabilities, or tracing. Those ideas have established implementations and research histories.

Its intended distinction is the discipline with which they fit together:

- A compact general-purpose language whose ordinary syntax remains readable.
- A strong safe-code baseline, with deeper assurance available when developers choose it.
- Resource lifetimes and stateful protocols treated as part of program correctness, not only as library conventions.
- Failure semantics that distinguish known failure from an unknown external outcome.
- Structured concurrency, cancellation, and deadlines with specified behavior.
- Explicit effects and host-granted authority.
- Tooling that helps test, inspect, and diagnose behavior under failure.
- A Bro-owned semantic IR and standard compiler-provider protocol that let independently implemented compiler engines be installed and switched without rewriting application source.
- Replaceable execution engines behind separate, compatible contracts.
- Optional integrations, including Xiron, without making the language dependent on one runtime.

Bro should make important engineering guarantees understandable and usable without forcing every application to adopt the strictest possible discipline.

## Intended applications

Bro should be suitable for ordinary application development as well as software where reliability and resource control matter: command-line applications, backend services, APIs, distributed workers, developer tools, desktop applications, infrastructure components, storage systems, and systems software.

It should not require a developer to build a distributed system to benefit from the language. A small local program should remain straightforward. The same language should still provide stronger tools when the program grows into a concurrent service with external dependencies and operational risk.

## Non-goals and boundaries

Bro should not:

- Require contracts or formal proofs on every function.
- Force runtime assertions, tracing exporters, deterministic schedulers, or durable execution on every application.
- Retry arbitrary failed operations automatically.
- Promise that network requests, remote mutations, or resource cleanup always succeed.
- Claim exactly-once execution for arbitrary external side effects.
- Hide I/O, authority, allocation, task creation, or synchronization behind surprising global behavior.
- Replace operating-system security, deployment isolation, databases, observability backends, or external workflow engines.
- Allow an installed package to redefine global language syntax or bypass the type, ownership, effect, and capability checks.
- Treat a successful compile as proof that a program is correct in every environment.
- Make persistent-data schema evolution and data migration a defining language-level feature.

The exclusion of data schema evolution does not remove the need for explicit compatibility at compiler, IR, package, ABI, and foreign-interface boundaries. Those contracts are necessary to preserve program meaning and interoperability; they are distinct from making persisted application-data migration a signature language feature.

## What success should look like

Bro is succeeding when a developer can choose the level of assurance appropriate to a component and understand exactly what that choice guarantees.

A developer should be able to state a contract on a critical function and receive a precise account of what was checked, what was proven, and what remains unverified. A resource protocol should make invalid transitions difficult or impossible in safe code. A cancelled task should not leave unowned child work behind. A remote timeout should not be mistaken for proof that a mutation did not happen. Retrying should require a defensible idempotency or reconciliation contract. A host should be able to grant limited authority. A production trace should connect related work without exposing secrets. A failure should be diagnosable from preserved provenance. A compatible compiler provider should be installable from the normal package ecosystem, selected through project/build/host configuration, and replaced without editing .bro source. An independent implementation written in another language should be able to pass BCEP conformance and compile the same ProgramIR without depending on Bro's native implementation language.

These outcomes are design acceptance criteria, not claims about current implementation.

## Research and prior art

The following sources ground the design choices and identify established work that Bro should learn from. They are references, not a claim that Bro will copy any one language or system wholesale.

- [AdaCore: Use Precondition and Postcondition Contracts](https://learn.adacore.com/courses/Guidelines_for_Safe_and_Secure_Ada_SPARK/chapters/guidelines/robust_programming_practice/rpp09_use_precondition_and_postcondition_contracts.html) explains caller obligations and implementation guarantees, including runtime checking in Ada and static verification in SPARK.
- [Rust By Example: Borrowing](https://doc.rust-lang.org/stable/rust-by-example/scope/borrow.html) describes compiler-checked references that cannot outlive the values they borrow. The [Rust Reference: Destructors](https://doc.rust-lang.org/reference/destructors.html) specifies destruction when initialized values leave scope and recursive field destruction.
- [Oracle Java: Structured Concurrency](https://docs.oracle.com/en/java/javase/26/core/structured-concurrency.html) describes task scopes, joining, cancellation, and bounded child-task lifetimes. The cited JDK 26 API is a preview feature; its status must not be represented as a permanent Java guarantee.
- [Google Cloud Storage: Retry Strategy](https://docs.cloud.google.com/storage/docs/retry-strategy) distinguishes transient failures from permanent failures and explains why retry safety depends on idempotency. [AWS: Timeouts, retries, and backoff with jitter](https://builder.aws.com/content/3EumjoZascWd1oZiEgL8ORlv3qE/timeouts-retries-and-backoff-with-jitter) discusses overload, timeouts, idempotent operations, backoff, and jitter.
- [Tübingen Center for Programming Languages: Type- and Effect Systems](https://pl.cs.uni-tuebingen.de/research/effects/) describes how effect systems can support reasoning about side effects, exception safety, data races, and security.
- [Miller, Yee, and Shapiro: Capability Myths Demolished](https://cgi.cse.unsw.edu.au/~cs9242/papers/Miller_YS_03.pdf) analyzes object-capability systems, least privilege, and confused-deputy risks.
- [OpenTelemetry: Context Propagation](https://opentelemetry.io/docs/concepts/context-propagation/) explains how trace context correlates work across services and processes. Bro should interoperate with established telemetry conventions.
- [Antithesis: Deterministic Simulation Testing](https://antithesis.com/docs/resources/deterministic_simulation_testing/) describes deterministic execution/replay, fault injection, and invariant checking as a testing approach.

These sources show that individual elements of Bro's intended design are established ideas. Bro's responsibility is to integrate selected ideas carefully, state their limits, and provide coherent semantics rather than presenting them as inventions.

## Decisions that still require design work

## Decisions adopted for the design baseline

The following choices resolve the major direction questions. They guide prototypes and implementation; exact grammar and wire schemas still require validation.

### Optional contracts

Contracts use dedicated declaration clauses such as requires and ensures, with type invariants attached to the type declaration. They are optional and are not declaration attributes; @ remains reserved for package-provided declaration metadata. Contract clauses use a pure, side-effect-free expression subset. The first practical enforcement mode is opt-in runtime checking. Static analysis may establish properties only where it can justify the result. Bro will not require a theorem prover for ordinary projects, and no tool may report a runtime assertion as a static proof.

Contract checking is selected per declaration and controlled for a build/test invocation by explicit tooling policy. A project-wide default may live in the existing bro.toml/build configuration when needed. Bro will not introduce a second profile manifest or require every declaration to carry contracts.

### Resource protocols

Use ordinary types, traits, ownership, and consuming state transitions as the first mechanism for resource protocols. Do not add dedicated state-machine keywords to Edition 1 unless working prototypes demonstrate an important capability that ordinary types cannot express cleanly. Local drop/cleanup and fallible external cleanup remain distinct.

### Indeterminate operations and retries

Provide a standard typed OperationOutcome concept that distinguishes completed, definitely-not-committed, and indeterminate outcomes. A separate reconciliation capability may query a provider by stable operation identity. Retry policy is an explicit standard-library value/API with limits, deadline, backoff, and jitter; executing retries is opt-in and remains owned by the calling library or host. No arbitrary mutation is retried implicitly. Durable workflow scheduling and delivery retry remain optional runtime responsibilities, including Xiron's.

### Structured task groups

Task groups use fail-fast sibling cancellation when an uncaught child failure is observed. The scope still joins every child before it returns, so no child may outlive borrowed scope data. All actual child failures are retained and reported in deterministic spawn order; cancellation caused by sibling failure is not substituted for the original child failure. Parent cancellation remains a distinct outcome.

### Compiler-engine replacement

Compiler engines are independently installable providers behind the Bro Compiler Engine Protocol. A provider is selected outside .bro source through bro.toml preference, explicit build/CLI override, or trusted host/deployment configuration. Ordinary package dependencies and the single bro.lock pin provider versions and integrity. A compatible provider can be implemented in another programming language and replaced without rewriting application source. Bro ships a first-party default compiler, but it is not privileged: it must implement the same BCEP contract, descriptor, capability negotiation, request/response semantics, artifact validation, and conformance suite as every third-party provider. The initial default target is portable bytecode; this is not a claim that native machine-code compilation or a general ProgramEngine already exists. Compiler-provider selection and ProgramEngine selection are separate decisions.

### Remaining implementation questions

The following details still need prototypes and conformance tests:

- The exact pure expression subset, snapshot rules, and successful/error return semantics for requires, ensures, and type invariants.
- The exact public type signatures and status-reconciliation traits for OperationOutcome.
- The precise retry helper API and how caller cancellation/deadlines interact with it.
- The source/provenance fields and privacy controls required for portable diagnostics and instrumentation.
- The exact BCEP Protocol Buffers messages, gRPC service definition, process launch contract, sandbox policy, and artifact streaming limits.
- How the protocol conformance suite will test optimization correctness and semantic equivalence across independent compiler implementations.

These questions should be resolved through executable prototypes, conformance fixtures, and review of the failure cases they are intended to prevent.