# Bro Language Specification — Design Baseline

**Status:** Proposed language contract for review; not implemented by the current general-purpose frontend. This document is the canonical design baseline for the first general-purpose Bro edition. The CLI command language remains a separate, currently supported product surface.

**Design objective:** Rust-class static guarantees and predictable performance, with a smaller and more consistent source surface. Bro should not imitate Rust syntax indiscriminately. It should adopt concepts that materially improve correctness, memory safety, concurrency, and maintainability.

## 1. Decisions at a glance

The first general-purpose edition is designed around these decisions:

1. Bro is statically and strongly typed. Every expression has one compile-time type. Local types may be inferred from statically known expressions; inference never introduces dynamic typing.
2. Variable declarations use the identifier itself. The @ prefix is reserved for references to an existing value or callable symbol; it never appears in a declaration.
3. There is one declaration form for each language construct: fn, struct, class, enum, trait, impl, mod, and use. No aliases such as let/function/define/func or alternate class/struct spellings.
4. Public interfaces have explicit types and visibility. Bindings are immutable by default; mut marks a binding that may be reassigned.
5. There is no null value, nullable reference, or null pointer in safe Bro. Absence is represented with Option<T>; fallible work is represented with Result<T, E>.
6. Bro uses ownership, moves, borrowing, and lifetime checking to prevent use-after-free, double-free, and data races in safe code. There is no tracing garbage collector in the core memory model.
7. Async work is expressed with async fn and await. Concurrent child tasks are structured, scoped, cancellable, and joined; detached tasks are not the default.
8. Channels are typed and bounded. Backpressure is explicit. Shared mutable state requires synchronization.
9. Compiler, program engine, scheduler, allocator, and host capabilities are replaceable behind versioned contracts. They are not selected by source keywords.
10. Extensions can add syntax and implementation strategies. Core semantics can only be changed through an explicitly selected, versioned language profile; extensions cannot silently weaken type, ownership, or security verification.

These are design decisions, not claims about features already implemented in the repository.

## 2. Source conventions

Bro source files use the .bro extension, UTF-8 encoding, braces for blocks, and semicolons for statements. The formatter owns whitespace and line wrapping. The grammar is deterministic; arbitrary English sentences are not executable source.

Identifiers use snake_case for values and functions, PascalCase for types and traits, and SCREAMING_SNAKE_CASE for constants. These are formatting and lint conventions, not separate identifier grammars.

### 2.1 Variables and references

A declaration is written with the name first. A type annotation is optional when the initializer has one unambiguous static type.

~~~bro
# Each declaration example is independent.
user = @load_user(@user_id)?;
typed_user: User = @load_user(@user_id)?;
later_user: User;
@later_user = @load_user(@user_id)?;

mut retries: U32 = 0;
@retries = (@retries + 1)?;
~~~

The three user binding forms are the same declaration grammar:

- A name with an initializer and inferred static type.
- A name with an explicit type and initializer.
- A name with an explicit type and no initializer.

An uninitialized binding must have an explicit type and must be assigned exactly once on every control-flow path before it is read. The compiler performs definite-initialization analysis. A failed path cannot expose an uninitialized value.

Bindings are immutable by default. The mut modifier is required for reassignment. An immutable binding may be initialized once after its declaration, but never reassigned after initialization.

Assignment to an existing binding uses its reference:

~~~bro
mut user: User = @load_user(@user_id)?;
@user = @replacement_user;
mut retries: U32 = 0;
@retries = 0;
~~~

The @ prefix marks a reference to an existing value, function, or value member. It is not a declaration marker. Apply it once to the root of a value path (`@user.name`, `@service.method()`, `@company::billing::calculate()`); subsequent members do not repeat it. The @ token is the source-level name-reference operator; `&T` and `&mut T` are type-level borrowing forms, and `&@value` creates a borrow of an existing value. These concepts are distinct.

~~~bro
@user.name
@users[@index]
@service.create_user(@input)
@orders.filter(|order| @order.total > 100)
@company::billing::calculate(@amount)
~~~

Declaration names, function parameters, pattern bindings, type names, and module names are written without @. A parser must reject @ on a declaration.

The only declaration grammar is:

~~~text
visibility := "public" | "internal" | "private"
binding := "mut"? identifier (":" type)? ("=" expression)? ";"
function := visibility "async"? "fn" identifier generic_params? parameters "->" type effect_set? (block | ";")
generic_params := "<" generic_param ("," generic_param)* ","? ">"
generic_param := identifier (":" trait_bound)?
trait_bound := type ("+" type)*
effect_set := "!" "{" (effect ("," effect)* ","?)? "}"
struct := visibility "struct" identifier generic_params? "{" fields "}"
class := visibility "class" identifier generic_params? "{" fields "}"
enum := visibility "enum" identifier generic_params? "{" variants "}"
trait := visibility "trait" identifier generic_params? "{" signatures "}"
implementation := "impl" generic_params? type "{" methods "}"
trait_implementation := "impl" generic_params? type "for" type "{" methods "}"
type_alias := visibility "type" identifier generic_params? "=" type ";"
constant := visibility "const" identifier ":" type "=" expression ";"
module := "mod" identifier ";"
parameters := "(" (receiver ("," parameter_list)?)? ")"
parameter_list := parameter ("," parameter)* ","?
receiver := "self" | "&" "self" | "&" "mut" "self"
parameter := identifier ":" type
pattern := "_" | identifier | path ("{" field_pattern ("," field_pattern)* ","? "}")? | path "(" pattern_list? ")" | "(" pattern_list ")"
field_pattern := identifier (":" pattern)?
pattern_list := pattern ("," pattern)* ","?
import := "use" path ("as" identifier)? ";"
reference := "@" value_path
await_expression := postfix_expression ".await"
if_expression := "if" expression block ("else" block)?
for_statement := "for" identifier "in" expression block
loop_statement := "loop" block
match_expression := "match" expression "{" match_arm+ "}"
match_arm := pattern ("if" expression)? "=>" expression ","?
select_expression := "select" "{" select_arm+ "}"
select_arm := pattern "=" expression "=>" expression ","?
task_group := "task_group" block
spawn_expression := "spawn" expression
constraint: a binding must have a type or initializer; public signatures have explicit types; receiver is valid only in trait signatures and impl methods
~~~

There is no let, var, const-as-a-local-variable, set, or alternate declaration spelling. const is reserved for compile-time constants and static immutable data.

### 2.2 Types are always static

Bro is not dynamically typed. After name resolution and type checking, every value, expression, function call, field, and control-flow edge has a concrete static type or a statically checked generic type.

Local inference is a compile-time convenience, not a runtime type system. For example, the inferred type of user in the first example is the declared return type of load_user after error propagation. The compiler must reject ambiguous inference rather than silently choose a dynamic type.

Function parameters, public fields, public constants, trait contracts, foreign interfaces, and function return types require explicit types. Generic parameters and trait bounds must be declared where they form part of a public contract.

There is no implicit conversion that can lose information. Numeric conversions are explicit and checked. There is no universal Any type in ordinary safe code. Dynamic foreign data must be represented by an explicit boundary type and validated before it enters typed application logic.

### 2.3 Core types

The built-in type set should remain small and explicit:

- Bool, Char, Text, Bytes, and Unit.
- Signed and unsigned integers with fixed widths: I8, I16, I32, I64, I128 and U8, U16, U32, U64, U128.
- F32 and F64 for IEEE-754 floating-point work.
- Decimal for fixed-precision business and financial values.
- Generic collections and containers: growable sequences [T], fixed arrays [T; N], Map<K, V>, Set<T>, and tuples.
- Option<T> and Result<T, E>.
- References and ownership-qualified types: &T, &mut T, Box<T>, Arc<T>, and Weak<T>.

The exact collection library and Decimal scale/rounding policy must be versioned and specified before the first frontend ships. Array/list indexing must be bounds-safe: a potentially out-of-range index produces an Option rather than an unchecked read or implicit panic.

Integer and Decimal arithmetic operators use checked semantics and produce Result<T, ArithmeticError>; postfix ? propagates a failure. Explicit wrapping and saturating arithmetic use named methods. F32 and F64 follow IEEE-754 semantics, including their defined non-finite values. Debug and release builds must not have different integer/Decimal arithmetic semantics. Integer/Decimal division by zero and invalid numeric conversions are typed failures.

## 3. Declarations, functions, and visibility

### 3.1 One keyword for each declaration kind

Bro uses these canonical declaration keywords:

| Construct | Only declaration form | Responsibility |
|---|---|---|
| Function | fn | Callable behavior |
| Value type | struct | Data with value semantics |
| Identity type | class | Data with stable object identity |
| Sum type | enum | Closed set of variants |
| Contract | trait | Shared behavior and type constraints |
| Implementation | impl | Methods and trait implementations |
| Module declaration | mod | Source/module tree |
| Import | use | Bring selected names into scope |
| Alias | type | Name an existing type |
| Constant | const | Compile-time constant |

A type alias and constant use the same single declaration forms:

~~~bro
public type UserId = U64;
public const MAX_RETRIES: U32 = 5;
~~~

There is no second function keyword, no function declaration through a class-specific syntax, and no free-form define statement. A class does not contain an alternate method-declaration grammar; methods are defined only in impl blocks.

### 3.2 Function declarations

Every function uses fn and one parameter/return signature form. Return types are mandatory, including Unit for functions that return no value.

~~~bro
public fn line_total(item: &OrderItem) -> Result<Money, ArithmeticError> {
    (@item.unit_price * @item.quantity)
}

public async fn find_user(
    id: UserId,
    repository: &dyn UserRepository
) -> Result<Option<User>, RepositoryError> !{storage} {
    @repository.find(@id).await
}
~~~

A block's final expression is its result. A semicolon turns an expression into a statement. return is allowed for early exits, but the final expression is the normal return form.

Parameters are immutable by default. An explicit mutable borrow is required to mutate caller-owned data. A function's name is declared without @ and called by referencing it with @. A value such as `dyn UserRepository` is still statically typed as that trait object; dynamic dispatch is an explicit dispatch strategy, not dynamic typing.

### 3.3 Structs, classes, enums, and traits

~~~bro
public struct User {
    public id: UserId,
    public email: Email,
    private password_hash: PasswordHash,
}

public class UserService {
    private repository: Arc<dyn UserRepository>,
}

public enum UserState {
    Pending,
    Active,
    Suspended { reason: Text },
}

public trait UserRepository {
    public async fn find(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage};
}
~~~

The semantic distinction is deliberate. Struct and class construction each use one nominal type literal with named fields; a struct literal creates a value, while a class literal creates a new identity-bearing instance through the selected allocator. Construction does not introduce a second method syntax.

- struct is a value type. Values move by default; a type is Copy only when its fields and declared semantics make bitwise/value copying safe. Copy must never be inferred merely because a struct is small.
- class is an identity type. Two references to the same instance refer to one object identity. Ownership of the instance is still explicit and statically checked; class does not imply garbage collection. A class instance is not automatically thread-safe: cross-thread ownership and shared access still require Send/Sync guarantees.
- enum is a closed, exhaustively matched sum type. Adding a public variant is a compatibility change.
- trait describes behavior and constraints. Implementations are explicit and can be statically or dynamically dispatched.

Bro v1 should prefer composition and traits over class inheritance. The first edition does not need virtual override chains, multiple inheritance, or runtime reflection. If inheritance is added later, it must have a separate dispatch, visibility, constructor, layout, and compatibility design.

### 3.4 impl is the only method implementation form

~~~bro
impl UserService {
    public fn new(repository: Arc<dyn UserRepository>) -> UserService {
        UserService { repository: @repository }
    }

    public async fn get(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        @self.repository.find(@id).await
    }
}

impl UserRepository for SqlUserRepository {
    public async fn find(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        // The database adapter supplies this implementation.
        @self.query_user(@id).await
    }
}
~~~

The example is illustrative; constructor and receiver rules, including the exact form of self, must be finalized in the grammar. There is no second method syntax inside class bodies. impl either provides inherent methods for a type or implements a named trait for a type. Conflicting implementations are compile errors.

### 3.5 Visibility

The initial visibility model uses exactly three access levels:

- public: accessible to dependent packages through the supported public API.
- internal: accessible to all modules in the declaring package, but not to dependent packages.
- private: accessible only in the declaring module or owning type context.

Visibility is explicit on module-level declarations and on externally addressable type members. There is no implicit public exposure. The first edition does not include protected because it does not include class inheritance.

Visibility is an API boundary, not a security sandbox. Runtime secrets and authority are controlled by host capabilities, never by access modifiers.

### 3.6 Generics, receivers, and patterns

Generic constraints appear only beside the generic parameter. Edition 1 has no second `where` clause spelling:

~~~bro
public fn clone_value<T: Clone + Send>(value: &T) -> T {
    @value.clone()
}
~~~

Methods use one receiver convention: `&self` for shared borrowing, `&mut self` for exclusive borrowing, or `self` to consume the receiver. The receiver is the first parameter of an impl method. A constructor is an ordinary associated function, conventionally named `new`; there is no separate constructor declaration keyword or constructor block.

~~~bro
impl UserService {
    public fn new(repository: Arc<dyn UserRepository>) -> Self {
        Self { repository: @repository }
    }

    public async fn get(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        @self.repository.find(@id).await
    }

    public fn replace_repository(&mut self, repository: Arc<dyn UserRepository>) -> Unit {
        @self.repository = @repository;
    }
}
~~~

Lifetimes are inferred where possible. A public signature that returns a borrow tied to an input names that lifetime with the Rust-style `'name` syntax:

~~~bro
public fn first_user<'a>(users: &'a [User]) -> Option<&'a User> {
    @users.get(0)
}
~~~

Pattern matching is performed with `match`; destructuring is allowed in match arms, not as an alternate variable-declaration syntax. Pattern bindings are declarations and do not use @; later references to those bindings do:

~~~bro
match @user.state {
    UserState::Active if @user.enabled => @activate(@user),
    UserState::Suspended { reason } => @report(@reason),
    _ => Unit,
}
~~~

The guard form is `pattern if condition => expression`. Match must be exhaustive for closed enums. Edition 1 does not add a separate `if let` construct or tuple-destructuring declaration form.

## 4. No null, typed absence, and typed errors

Bro has no null literal, null reference, nil alias, or nullable pointer in safe code.

Option<T> represents a value that may be absent:

~~~bro
user: Option<User> = @repository.find(@id).await?;

match @user {
    Some(user) => @send_welcome(@user).await?,
    None => @log_missing_user(@id),
}
~~~

Result<T, E> represents success or a typed failure:

~~~bro
public async fn create_user(
    input: CreateUser,
    repository: &dyn UserRepository
) -> Result<User, CreateUserError> !{storage} {
    @input.validate()?;
    @repository.insert(@input).await
}
~~~

The question-mark operator propagates Result errors or Option absence only when the enclosing function's return type supports that propagation. Error conversion must be explicit through a declared conversion contract; arbitrary exception conversion is not allowed.

Recoverable failures are represented by Result. Bro does not use unchecked exceptions as its primary error model. Process termination, memory corruption in unsafe code, operating-system failure, hardware faults, and remote-system failure cannot be eliminated by a type system; they must be isolated, diagnosed, or surfaced through the appropriate host boundary.

## 5. Ownership, borrowing, and memory

Bro should adopt an ownership model with compile-time move, borrow, and lifetime checking.

1. Every owned value has one owner unless it is explicitly placed in a shared-ownership container.
2. Moving a value transfers ownership and makes the old binding unusable.
3. Immutable borrows may be shared. Mutable borrows are exclusive for their duration.
4. References cannot outlive the value they refer to. The compiler infers local lifetimes and requires explicit lifetime parameters only when a public signature needs them.
5. Safe code cannot create dangling references, use-after-free, double-free, data races, or aliasing violations.
6. Copy is opt-in through a compiler-checked trait. Clone is explicit and may allocate.
7. Shared ownership uses explicit containers such as Arc<T>; shared mutation requires a synchronization type such as Mutex<T>, RwLock<T>, or an atomic primitive.
8. Send marks values whose ownership can safely move between scheduler threads. Sync marks values whose shared references can safely cross threads. The compiler derives these properties only when the complete type and its invariants permit it; an unsafe manual implementation is an audited unsafe boundary.
9. Raw pointers and operations that can violate memory invariants require an unsafe block and an auditable unsafe boundary.

The core model does not require a tracing garbage collector. Owned values are dropped deterministically when their ownership scope ends, subject to explicit moves and borrows. Allocation placement and allocator choice are implementation details unless a type explicitly declares a stable layout/ABI contract. The language must not promise that a value lives on the stack merely because it is a struct. Struct and class field layout is not a stable cross-engine ABI by default; foreign interfaces require an explicit, versioned layout contract.

Allocators and memory pools are replaceable host services. Changing an allocator may change performance and allocation behavior, but it must not invalidate ownership, drop, aliasing, or observable-value semantics. Fallible allocation APIs must return typed failures where recovery is meaningful; unrecoverable process-wide memory exhaustion remains a host limitation.

## 6. Async and structured concurrency

### 6.1 Async functions

Async work uses one source form: async fn. Calling an async function creates a typed future; await suspends the current task until that future completes.

~~~bro
public async fn load_profile(
    id: UserId,
    users: &dyn UserRepository,
    settings: &dyn SettingsRepository
) -> Result<Profile, ProfileError> !{storage} {
    user = @users.find(@id).await?.ok_or(ProfileError::UserMissing)?;
    preferences = @settings.load(@id).await?;
    Profile {
        user: @user,
        preferences: @preferences,
    }
}
~~~

Await uses one spelling only: postfix `.await` on a future, for example `@task.await`. Prefix `await @task` is not part of the grammar. It is legal only in an async function or an explicitly async task scope. Async does not imply a new operating-system thread. The host-selected scheduler decides how tasks are polled and mapped onto execution resources.

The future contract must define cancellation safety, drop behavior, wakeups, deadlines, and how panics or host failures are translated. Async cancellation is cooperative and must be observed at defined suspension points; dropping a future must not silently claim that external side effects were rolled back. A cancelled future is not automatically a rolled-back transaction; external operations need their own idempotency or compensation contract.

### 6.2 Structured task groups

Bro uses scoped child tasks rather than unmanaged goroutines or implicit background work.

~~~bro
public async fn load_dashboard(id: UserId) -> Result<Dashboard, DashboardError> !{storage} {
    task_group {
        user_task = spawn @load_user(@id);
        orders_task = spawn @load_orders(@id);

        user = @user_task.await?;
        orders = @orders_task.await?;

        Dashboard {
            user: @user,
            orders: @orders,
        }
    }
}
~~~

A task_group owns every child spawned inside it. The group joins children before leaving scope. Parent cancellation propagates to children. A child failure cancels siblings according to the group's fail-fast policy, and the group does not return while children are still accessing scoped data. Detached work requires an explicitly granted host capability and is not part of ordinary safe concurrency.

Every task spawned into a task_group must be Send so a compatible scheduler may run it on another worker thread. Values shared by reference across threads must be Sync. Arc<T> is shareable across threads only when T satisfies Sync. A scheduler cannot bypass these compile-time requirements. Child tasks are joined by the owning group and cannot outlive borrowed values from that group.

The exact aggregate error rules and failure precedence must be defined so that different schedulers return the same observable result.

### 6.3 Channels and coordination

Channels are typed, multi-producer/multi-consumer communication primitives. A channel has a finite capacity; capacity zero means rendezvous. There is no implicit unbounded queue. Channel::new(capacity) creates the channel; sender() and receiver() return typed endpoints. Capacity zero creates a rendezvous channel. Cloned endpoints participate in the same bounded channel. Receiving returns Option<T> and becomes None only after all senders close or are dropped.

~~~bro
public fn make_job_channel() -> (Sender<Job>, Receiver<Job>) {
    channel = @Channel::new(128);
    (@channel.sender(), @channel.receiver())
}

public async fn submit_job(job: Job, sender: &Sender<Job>) -> Result<Unit, SendError> {
    @sender.send(@job).await?;
    Unit
}
~~~

~~~bro
public async fn worker(receiver: Receiver<Job>) -> Result<Unit, WorkerError> {
    loop {
        match @receiver.receive().await {
            Some(job) => @process(@job).await?,
            None => break,
        }
    }

    Unit
}
~~~

Send and receive are asynchronous and apply backpressure. Closing a channel produces an explicit end-of-stream value. Sending after close returns a typed error. Channel ownership and sender/receiver capabilities must be separate so a receiver cannot accidentally send and a sender cannot consume.

A select expression is the one canonical construct for waiting on multiple channels, timers, or cancellation notifications:

~~~bro
select {
    message = @receiver.receive() => @handle_message(@message).await?,
    _ = @shutdown.cancelled() => break,
}
~~~

Each arm owns one future. The select scope cancels losing futures when one arm completes. If multiple arms are ready at the same observation point, source order is the specified tie-break. It must not permit two simultaneous mutable borrows of the same endpoint.

The concurrency model should include cancellation tokens, deadlines, bounded task groups, and synchronization primitives. It should not promise that scheduling order is deterministic; it must guarantee memory safety and documented synchronization behavior.

## 7. Files, modules, packages, and imports

### 7.1 One file-to-module rule

Source files use .bro. A package has one root:

- src/main.bro is the executable root.
- src/lib.bro is the library root.
- A module declaration mod name; resolves to exactly src/name.bro relative to the declaring module's directory.
- A child module declared inside src/name.bro resolves to src/name/child.bro.

There is no second mod.bro/index.bro convention. The filesystem mapping is deterministic and case-sensitive according to the language's canonical module naming rules.

Example layout:

~~~text
billing/
├── bro.toml
├── bro.lock
├── src/
│   ├── main.bro
│   ├── lib.bro
│   ├── users.bro
│   └── users/
│       ├── repository.bro
│       └── service.bro
└── tests/
    └── users_test.bro
~~~

### 7.2 Module declarations and imports

mod declares a source module. use imports selected names. They have separate jobs and are not interchangeable.

~~~bro
// src/main.bro
mod users;

use users::User;
use users::UserService;
use users::repository::SqlUserRepository;

public fn main() -> Result<Unit, AppError> {
    service = @UserService::new(@SqlUserRepository::connect()?);
    @service.start()
}
~~~

Inside users.bro:

~~~bro
mod repository;
mod service;

public struct User {
    public id: UserId,
    public email: Email,
}
~~~

Imports are static and resolved at build time. The first edition uses explicit imports; wildcard imports are excluded to keep name provenance and API review clear. An import alias has one form: `use path as alias;`. Runtime dynamic module loading is a host facility, not source import syntax.

Module declarations form the source tree. Symbol visibility is checked independently. Cyclic module initialization is not supported; modules should contain declarations and explicit functions, not side-effectful top-level execution.

### 7.3 Package manifest and dependency lock

~~~toml
[package]
name = "billing"
version = "0.1.0"
edition = "1"

[dependencies]
http = "2"
database = "1"
~~~

bro.toml describes package identity, language edition, direct dependencies, and declared extension/profile requirements. bro.lock records exact resolved package and extension versions, integrity digests, and source identities. Builds must resolve from the lockfile in reproducible mode.

The first edition must specify registry trust, dependency source policy, supply-chain verification, and permitted build-time execution. A dependency declaration must not silently execute arbitrary code during parsing or type checking.

## 8. Effects, capabilities, and security

Type correctness does not imply authority to access a network, filesystem, process, secret store, or clock. Bro separates effect declarations from host permission grants.

- Functions declare the effects they may perform through an explicit effect set in their typed signature, for example `public async fn fetch_user(id: UserId) -> Result<User, NetworkError> !{network}`. Core effect labels are `filesystem`, `network`, `storage`, `process`, `terminal`, `clock`, `randomness`, `environment`, `secrets`, and `unsafe`; extensions may contribute namespaced effects through a pinned profile. An omitted effect set means the function has no externally observable host effects; calling a function with effects requires the caller to declare a compatible upper bound.
- Effects propagate through calls and are checked against the caller and selected program profile.
- The host grants capabilities using trusted deployment configuration. Source code cannot grant itself permissions.
- File and network access use injected capability-bearing interfaces rather than ambient global APIs.
- Unsafe memory access and foreign-function calls are visibly marked and isolated.
- Dependency and extension code is subject to the same build provenance and runtime capability policy as the application.
- Safe code must not depend on hidden process-global mutable state.

A source declaration may state that network access is required; only the host can grant access to named destinations. The `network` effect does not grant arbitrary network access: the injected client and host capability policy constrain destinations and operations. A company extension cannot bypass the host's policy by adding a keyword.

## 9. Replaceable language rules, compilers, and engines

This is a defining Bro feature. Source meaning, language frontend, compiler, and execution engine are separate contracts.

### 9.1 Replaceable implementations with preserved semantics

A compatible compiler or engine may be replaced without rewriting source. A replacement must declare the exact language edition/profile, IR schema, dialects, target ABI, async contract, capability model, and artifact formats it supports. Bro is intended for command-line tools, servers, desktop applications, distributed services, data processing, and systems software; the current resource-oriented CLI is one use case, not the language's limit.

The selection is made by the build/deployment host, not by adding vendor names to .bro files. A compiler produces an artifact; it does not execute or deploy it. A ProgramEngine interprets a supported verified IR or runs a supported artifact. The resource-plan ExecutionEngine remains separate from the general-purpose ProgramEngine.

Conformance suites must compare successful results, typed errors, state changes, cancellation behavior, effect boundaries, serialization, and concurrency guarantees. Passing tests is evidence of compatibility, not a mathematical proof for every program. Unsupported features must fail closed before execution.

### 9.2 Safe extension points

Extensions are versioned and registered through an immutable compilation profile. The supported extension points are:

1. Syntax extensions: add non-conflicting keywords or grammar productions and produce a declared AST extension node.
2. Semantic adapters: lower a declared syntax or declaration form into verified Bro semantic IR.
3. Type and dialect extensions: add namespaced types, operations, attributes, verifiers, and conversion contracts.
4. Compiler backends: transform supported verified IR into target artifacts.
5. Program engines: interpret supported IR or execute compatible artifacts.
6. Host services: provide schedulers, allocators, capability-bearing I/O, clocks, and platform integrations.

Extensions may add company-specific syntax after it has been declared and version-pinned. A syntax extension is loaded before parsing from the resolved package profile; it is not discovered by executing source text. Keyword collisions are errors, never last-registration-wins behavior.

For example, a company can add a `workflow` construct without changing Bro's default grammar for other projects:

~~~toml
[language]
edition = "1"
profile = "company.acme@2"
syntax_extensions = ["company.workflow@1"]
~~~

~~~bro
workflow {
    for job in @jobs {
        @queue.dispatch(@job).await?;
    }
}
~~~

The extension package owns the grammar contribution, AST node, diagnostics, and verified IR lowering. The same profile identifier and extension versions must be used by the compiler, editor, build, and execution host. The TOML keys above are a proposed manifest shape, not a currently implemented configuration schema.

### 9.3 Overriding an existing construct

Bro distinguishes an implementation replacement from a semantic override:

- An implementation replacement changes the compiler, allocator, scheduler, storage representation, or engine while preserving the language contract. Existing source keeps the same specified meaning.
- A semantic override changes what an existing construct means. It must select a different named and versioned language profile. The profile is recorded in the build identity and lockfile, and its compiler/engine must advertise support for it. The program is not assumed portable to the default Bro profile.

A company may replace the default binding-lowering policy, class object layout, struct representation, or selected standard implementation through a versioned adapter. The adapter must still pass the core verifier for type correctness, ownership, effects, and safety. If the company wants different source meaning, that is a new profile rather than a hidden global patch.

A custom profile may deliberately provide a different declaration or object model while leaving the source text unchanged. For example, the same `user = @load_user(@user_id)?;` source may use a company binding policy, while `class UserService { ... }` may use a company object-layout adapter:

~~~toml
[language.semantic_overrides]
binding = "company.binding-policy@2"
struct = "company.struct-layout@1"
class = "company.class-runtime@3"
~~~

This is an illustrative profile declaration, not an implemented manifest schema. The profile must pin those adapters and declare which semantics they preserve or replace. An implementation-only replacement must keep the selected source semantics. A semantic change requires a new named profile and explicit compatibility boundary.

The active profile must be visible in IDEs, diagnostics, builds, artifacts, and deployment records. An engine must never guess which override was intended.

There is no monkey-patching of already compiled symbols, no mutable global parser registry, and no silent replacement based on load order. Conflicting extension providers require an explicit override mapping or fail resolution.

### 9.4 Extension execution and trust

The initial in-process extension contract may use native Rust packages compiled into a host. Bro must not promise a stable native dynamic-library ABI prematurely. A later out-of-process or WebAssembly extension protocol should define sandboxing, memory limits, capability grants, version negotiation, cancellation, and resource quotas before it is accepted.

The parser and type checker must not run arbitrary untrusted extension code with unrestricted host privileges. Extensions must declare build-time and runtime effects.

### 9.5 Host configuration example

The source program does not change when a host chooses another compiler or engine. Host-specific choices belong in a separate, trusted host configuration:

~~~toml
[compiler]
provider = "bro.native"
version = "1"

[program_engine]
provider = "company.runtime"
version = "3"

[scheduler]
provider = "company.scheduler"
version = "2"

[allocator]
provider = "system"
~~~

This is illustrative configuration, not an existing supported file format or CLI command. The final host schema must validate every provider against its declared compatibility and trust policy. A host may choose a different scheduler or allocator without changing application source, provided it preserves the selected semantic contract.

## 10. Compilation and execution pipeline

The expected general-purpose pipeline is:

~~~text
.bro source files
      |
      v
edition + locked extension profile
      |
      v
lexer / parser / AST
      |
      v
name resolution + static type checking
      |
      v
ownership / borrow / effect / capability verification
      |
      v
verified Bro ProgramIR
      |
      v
verified IR optimization and target lowering
      |
      v
replaceable compiler backend
      |
      v
identified artifact + provenance
      |
      v
host-selected ProgramEngine
~~~

An interpreter may consume verified ProgramIR directly when its declared contract supports it. It must not bypass verification. Compilation and execution remain distinct operations even when a host offers a convenient run command.

The current repository already has a typed ProgramIR subset, verifier, versioned dialect operation registry, effect upper-bound checks, and deterministic verified pass manager. It does not yet have the complete source frontend, ownership/type/effect model, ProgramIR compiler bridge, production backend, or general-purpose ProgramEngine needed to implement this specification. The current resource-plan ExecutionEngine is not that program runtime.

## 11. What Bro should guarantee — and what it cannot

The language and toolchain should prevent or make statically visible:

- use of a value before initialization;
- type mismatches and implicit lossy conversions;
- null dereferences and unchecked absence;
- use-after-move and invalid borrowing;
- data races in safe code;
- non-exhaustive enum handling;
- undeclared effects and host capabilities;
- invalid module paths, ambiguous imports, and unpinned extension behavior;
- unsupported IR, ABI, or runtime features being silently ignored.

The language cannot guarantee that a remote server is available, a disk does not fail, a process is never terminated, a dependency is free of defects, or hardware never corrupts data. These are modeled as typed errors, timeouts, cancellation, resource limits, isolation, observability, and recovery policies. The engineering goal is to remove entire classes of defects and make remaining failures explicit, bounded, and diagnosable—not to claim zero runtime failures.

Performance should come from static types, explicit ownership, predictable layout contracts, static dispatch by default, optimized generic code, bounded concurrency, and replaceable host services. Dynamic dispatch, shared ownership, synchronization, allocation, and foreign calls should be explicit enough to review.

## 12. First-edition scope and implementation order

The first edition should not attempt every possible feature at once. A production-quality, coherent vertical slice is preferable to a broad but unverifiable grammar.

### Required before the first general-purpose release

1. Lexer, parser, formatter, source maps, and recovery for incomplete editor input.
2. The declaration grammar, module/import rules, visibility, static types, generics, traits, structs, classes, enums, and exhaustive match.
3. Option/Result, checked arithmetic, typed diagnostics, and definite initialization.
4. Ownership, borrowing, moves, drop rules, and safe FFI boundaries.
5. Effects and host capability checking.
6. Async functions, cancellation, structured task groups, typed channels, and scheduler conformance.
7. Lowering into verified ProgramIR, including types, ownership, errors, async state machines, and concurrency operations.
8. At least one production compiler backend and one separate ProgramEngine path.
9. A replaceable compiler and engine demonstration with semantic conformance tests.
10. Package resolution, lockfile integrity, language profiles, syntax extension conflict checks, and host configuration validation.

### Deliberately excluded from the first edition

- Arbitrary natural-language parsing.
- Multiple spellings for the same declaration or operation.
- Null or implicit nullable references.
- Dynamic typing as a general escape hatch.
- Exceptions as the primary recoverable error system.
- Class inheritance and complex virtual override chains.
- Unstructured detached tasks and unbounded default channels.
- Implicit filesystem, network, process, clock, or secret access.
- Runtime reflection that bypasses static visibility or type rules.
- Silent redefinition of core keywords or semantics.
- An unstable native plugin ABI.

### Acceptance criteria

The design is ready to implement only when:

- every syntax form has exactly one grammar production and one semantic rule;
- valid, invalid, and incomplete examples have golden parser and diagnostic fixtures;
- type, ownership, effect, async, and concurrency rules are expressed in verifier-checkable contracts;
- core examples compile through the real frontend and verified ProgramIR path;
- the same conformance suite passes against at least two compatible compiler/engine implementations;
- incompatible or missing extensions fail before program execution;
- changing a compatible host engine does not change specified program results or typed failure behavior.

## 13. Worked examples across different application types

### Service and domain logic

~~~bro
public struct CreateUser {
    public email: Email,
    public password: SecretText,
}

public enum UserError {
    InvalidEmail,
    DuplicateEmail,
    Repository(RepositoryError),
}

public async fn create_user(
    input: CreateUser,
    repository: &dyn UserRepository
) -> Result<User, UserError> !{storage} {
    @input.validate()?;
    existing = @repository.find_by_email(@input.email).await?;

    match @existing {
        Some(_) => return Err(UserError::DuplicateEmail),
        None => Unit,
    }

    password_hash = @hash_password(@input.password)?;
    @repository.insert(@input.email, @password_hash).await
}
~~~

### Command-line program

~~~bro
public async fn main(args: [Text]) -> Result<Unit, CliError> !{terminal} {
    match @args.get(0) {
        Some(command) if @command == "report" => @run_report(@args).await?,
        Some(command) if @command == "sync" => @run_sync(@args).await?,
        _ => @print_usage(),
    }

    Unit
}
~~~

### Concurrent processing

~~~bro
public async fn process_batch(jobs: [Job]) -> Result<[JobResult], BatchError> {
    task_group {
        mut tasks: [Task<Result<JobResult, BatchError>>] = [];

        for job in &@jobs {
            @tasks.push(spawn @process_job(@job));
        }

        mut results: [JobResult] = [];
        for task in @tasks {
            result = @task.await?;
            @results.push(@result);
        }

        @results
    }
}
~~~

These examples illustrate direction and are not currently compilable Bro programs. The exact syntax for guards, collection ownership, channel endpoint construction, and task result aggregation must be resolved in grammar and conformance fixtures before implementation.

## 14. Open decisions that need proof before freezing Edition 1

The following details must be settled through small executable prototypes and semantic tests, not by taste alone:

- Exact static representation and inference rules for [T], maps, sets, tuples, and numeric literals.
- The precise ArithmeticError payload, Decimal scale/rounding policy, and numeric literal inference rules.
- Exact ownership and borrowing rules for class identity, async futures, channel endpoints, and task scopes.
- Async trait object ABI and cancellation-safe foreign interfaces.
- Task-group error aggregation, cancellation, and shutdown semantics.
- Exact extension AST contract, profile override declaration, extension trust model, and compatibility negotiation.
- ProgramIR representation for ownership, generics, traits, async state machines, and concurrency.
- Package registry trust, dependency reproducibility, and build-script policy.

No open decision may be silently settled by a parser implementation. Each must be recorded in the language specification and covered by conformance tests.
