# Bro Language Specification — Design Baseline

See [Bro Vision](VISION.md) for the intended purpose, reliability principles, non-goals, prior art, and unresolved design questions.

**Status:** Proposed language contract for review; not implemented by the current general-purpose frontend. This document is the canonical design baseline for the first general-purpose Bro edition. The resource-oriented CLI command language remains a separate, currently supported application surface; its command catalog, invocation schemas, and pipeline syntax are not part of this specification.

**Design objective:** a compact, statically typed general-purpose language with explicit semantics, predictable performance, and reliability features that developers can adopt where needed. Bro should not imitate another language indiscriminately. It should integrate useful ideas for correctness, resource lifecycle, concurrency, failure handling, security, testing, and operability without requiring every application to use the strictest assurance mode.

## 1. Decisions at a glance

The first general-purpose edition is designed around these decisions:

1. Bro is statically and strongly typed. Every expression has one compile-time type. Local types may be inferred from statically known expressions; inference never introduces dynamic typing.
2. Variable and function references use ordinary identifiers. The @ prefix is reserved exclusively for declaration attributes; it is never a value-reference operator.
3. There is one declaration form for each language construct: fn, struct, class, enum, trait, impl, mod, and use. No aliases such as let/function/define/func or alternate class/struct spellings.
4. Public interfaces have explicit types and visibility. Bindings are immutable by default; mut marks a binding that may be reassigned.
5. There is no null value, nullable reference, or null pointer in safe Bro. Absence is represented with Option<T>; fallible work is represented with Result<T, E>.
6. Bro uses ownership, moves, borrowing, and lifetime checking to prevent use-after-free, double-free, and data races in safe code. There is no tracing garbage collector in the core memory model.
7. Async work is expressed with async fn and await. Concurrent child tasks are structured, scoped, cancellable, and joined; detached tasks are not the default.
8. Channels are typed and bounded. Backpressure is explicit. Shared mutable state requires synchronization.
9. Compiler, program engine, scheduler, allocator, and host capabilities are replaceable behind versioned contracts. They are not selected by source keywords.
10. Extensions are ordinary packages that provide namespaced declaration attributes. Core semantics cannot be silently redefined; attributes opt individual declarations into verified extension behavior.
11. Reliability is a language-level concern, but stronger contracts, runtime assertions, deterministic test controls, instrumentation, and durable execution are opt-in. Core safe-language rules remain mandatory; optional assurance must not be presented as proof unless it has actually been established.

These are design decisions, not claims about features already implemented in the repository. The CLI command parser and its resource-operation schemas are documented separately in [the command execution flow](architecture/command-flow.md); they must not be reused as the general-purpose language grammar or semantic AST.

## 2. Source conventions

Bro source files use the .bro extension, UTF-8 encoding, braces for blocks, and semicolons for statements. The formatter owns whitespace and line wrapping. The grammar is deterministic; arbitrary English sentences are not executable source.

Identifiers use snake_case for values and functions, PascalCase for types and traits, and SCREAMING_SNAKE_CASE for constants. These are formatting and lint conventions, not separate identifier grammars.

### 2.1 Variables, values, and references

Declarations use the identifier itself. There is no variable-reference sigil and no function-call sigil. Values, functions, methods, fields, modules, and collection elements are referenced with ordinary identifiers and paths.

A declaration is written with the name first. A type annotation is optional when the initializer has one unambiguous static type.

~~~bro
# Each declaration example is independent.
user = load_user(user_id)?;
typed_user: User = load_user(user_id)?;
later_user: User;
later_user = load_user(user_id)?;

mut retries: U32 = 0;
retries = (retries + 1)?;
~~~

The three user binding forms are the same declaration grammar:

- A name with an initializer and inferred static type.
- A name with an explicit type and initializer.
- A name with an explicit type and no initializer.

An uninitialized binding must have an explicit type and must be assigned exactly once on every control-flow path before it is read. The compiler performs definite-initialization analysis. A failed path cannot expose an uninitialized value.

Bindings are immutable by default. The mut modifier is required for reassignment. An immutable binding may be initialized once after its declaration, but never reassigned after initialization.

Assignment to an existing binding uses its reference:

~~~bro
mut user: User = load_user(user_id)?;
user = replacement_user;
mut retries: U32 = 0;
retries = 0;
~~~

Bro has no @ reference operator. The @ character is reserved for declaration attributes: compile-time metadata attached to a function, type, field, method, module, or binding. It is not valid before an ordinary value, function call, field access, or collection index.

Borrowing uses the type and expression operators `&value` and `&mut value`. Sequence access uses ordinary indexing and collection methods. No special reference syntax is needed for arrays or other collections.

~~~bro
user.name
users[index]?.email
service.create_user(input)
orders.filter(|order| order.total > 100)
company::billing::calculate(amount)
~~~

A bare identifier in a binding position declares a new value when that name is not already declared in the current scope. A later assignment to an existing binding updates that binding only when it is mutable; assignment to an immutable binding is a compile error. Name resolution is part of semantic analysis, so a typo that creates an unused binding is diagnosed by the compiler's unused-binding lint.

An attribute is the only construct introduced by @. Attributes are described in Section 9 and must be attached to a declaration, never used as an expression.

The only declaration grammar is:

~~~text
visibility := "public" | "internal" | "private"
binding := "mut"? identifier (":" type)? ("=" expression)? ";"
function := visibility "async"? "fn" identifier generic_params? parameters "->" type effect_set? (block | ";")
attribute := "@" path ("(" attribute_arguments ")")?
attributed_declaration := attribute* declaration
declaration := binding | function | struct | class | enum | trait | implementation | type_alias | constant | module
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

There is no let, var, set, or alternate declaration spelling. const is reserved for compile-time constants and static immutable data.

### 2.1.1 Declaration attributes

The @ character introduces a declaration attribute and has no other source-language role. An attribute appears immediately before the declaration or binding it modifies:

~~~bro
@xiron::durable(store = "orders", key = "order_id")
public async fn process_order(
    order_id: OrderId
) -> Result<Receipt, OrderError> !{storage} {
    order = load_order(order_id).await?;
    save_receipt(order).await
}

@company::tracked
mut retries: U32 = 0;

@company::managed
public class Session {
    private id: SessionId,
}
~~~

Package-provided attributes are namespaced, statically resolved, and validated at compile time. The provider declares which declaration kinds it accepts, its typed arguments, the semantic/IR transformation it contributes, and the effects or capabilities it requires. Unknown attributes, invalid targets, invalid arguments, and incompatible provider versions are compile errors. Bro may reserve a small set of core-defined attributes for security-sensitive language/host contracts; those are specified by Bro itself, cannot be supplied or redefined by packages, and must never be silently ignored.

An attribute is not arbitrary runtime code and cannot grant itself host permissions. Its implementation is supplied by an explicitly installed package or by the Bro toolchain. The compiler validates the attribute's output through the normal type, ownership, effect, and safety verifiers.

Bro core does not include durability or workflow persistence by default. `@xiron::durable` is available only when the Xiron integration package is installed as an ordinary dependency. The `xiron` namespace belongs to that extension; `@bro::...` is reserved for attributes deliberately shipped by the Bro toolchain.

For durability, the Xiron provider is responsible for converting the annotated async function into its supported durable execution/state-machine representation. It must validate that values crossing suspension points can be serialized, define checkpoint and replay behavior, enforce idempotency or recorded outcomes for external effects, and declare the persistence capability it needs. The `store` and `key` arguments identify host-configured durability state; they do not grant storage access themselves. If a function cannot satisfy the provider's durable contract, compilation must fail with a source-located diagnostic. Bro verifies the provider's typed IR contribution and effects; Xiron supplies the actual durability engine and recovery implementation.

Attributes are the preferred first-edition extension mechanism. They let a package add declaration-specific behavior without adding ambiguous new grammar keywords or changing every project. A future grammar-extension API may add truly necessary syntax, but it is not part of the simple first-edition package workflow.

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

The exact collection library and Decimal scale/rounding policy must be versioned and specified before the first frontend ships. Array/list indexing must be bounds-safe: a potentially out-of-range indexed read produces Option<&T>; checked writes use set(index, value) -> Result<Unit, BoundsError>.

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
    (item.unit_price * item.quantity)
}

public async fn find_user(
    id: UserId,
    repository: &dyn UserRepository
) -> Result<Option<User>, RepositoryError> !{storage} {
    repository.find(id).await
}
~~~

A block's final expression is its result. A semicolon turns an expression into a statement. return is allowed for early exits, but the final expression is the normal return form.

Parameters are immutable by default. An explicit mutable borrow is required to mutate caller-owned data. A function's name is declared and called using its ordinary identifier. A value such as `dyn UserRepository` is still statically typed as that trait object; dynamic dispatch is an explicit dispatch strategy, not dynamic typing.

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
        UserService { repository: repository }
    }

    public async fn get(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        self.repository.find(id).await
    }
}

impl UserRepository for SqlUserRepository {
    public async fn find(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        // The database adapter supplies this implementation.
        self.query_user(id).await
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
    value.clone()
}
~~~

Methods use one receiver convention: `&self` for shared borrowing, `&mut self` for exclusive borrowing, or `self` to consume the receiver. The receiver is the first parameter of an impl method. A constructor is an ordinary associated function, conventionally named `new`; there is no separate constructor declaration keyword or constructor block.

~~~bro
impl UserService {
    public fn new(repository: Arc<dyn UserRepository>) -> Self {
        Self { repository: repository }
    }

    public async fn get(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage} {
        self.repository.find(id).await
    }

    public fn replace_repository(&mut self, repository: Arc<dyn UserRepository>) -> Unit {
        self.repository = repository;
    }
}
~~~

Lifetimes are inferred where possible. A public signature that returns a borrow tied to an input names that lifetime with the Rust-style `'name` syntax:

~~~bro
public fn first_user<'a>(users: &'a [User]) -> Option<&'a User> {
    users.get(0)
}
~~~

Pattern matching is performed with `match`; destructuring is allowed in match arms, not as an alternate variable-declaration syntax. Pattern bindings are declarations and later references use ordinary identifiers:

~~~bro
match user.state {
    UserState::Active if user.enabled => activate(user),
    UserState::Suspended { reason } => report(reason),
    _ => Unit,
}
~~~

The guard form is `pattern if condition => expression`. Match must be exhaustive for closed enums. Edition 1 does not add a separate `if let` construct or tuple-destructuring declaration form.

## 4. No null, typed absence, and typed errors

Bro has no null literal, null reference, nil alias, or nullable pointer in safe code.

Option<T> represents a value that may be absent:

~~~bro
user: Option<User> = repository.find(id).await?;

match user {
    Some(user) => send_welcome(user).await?,
    None => log_missing_user(id),
}
~~~

Result<T, E> represents success or a typed failure:

~~~bro
public async fn create_user(
    input: CreateUser,
    repository: &dyn UserRepository
) -> Result<User, CreateUserError> !{storage} {
    input.validate()?;
    repository.insert(input).await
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

### Resource and protocol lifecycle

Ownership and drop semantics should cover owned resources, not only memory. An owned file, socket, lock guard, connection, or other local resource must have a documented scope-exit cleanup rule. The language must define cleanup behavior for early returns, typed failures, partial initialization, and cancellation. The exact destruction order must be part of the semantics where it is observable.

External resource protocols require more than lexical drop. A database transaction's commit, rollback, or status check can fail and must return an explicit outcome. A destructor must not be required to await network I/O, confirm remote cleanup, or guarantee rollback. Asynchronous or fallible cleanup must use an explicit operation; scope cleanup is a fallback, not a claim that an external service accepted the request. Libraries should be able to represent protocol states through ordinary types and ownership-consuming transitions, such as exposing commit only on an open transaction. Bro should reject invalid transitions when the selected type model makes them statically visible. Stronger state-machine contracts may be opt-in; the language should not require every user-defined type to implement a formal protocol.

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
    user = users.find(id).await?.ok_or(ProfileError::UserMissing)?;
    preferences = settings.load(id).await?;
    Profile {
        user: user,
        preferences: preferences,
    }
}
~~~

Await uses one spelling only: postfix `.await` on a future, for example `task.await`. Prefix `await task` is not part of the grammar. It is legal only in an async function or an explicitly async task scope. Async does not imply a new operating-system thread. The host-selected scheduler decides how tasks are polled and mapped onto execution resources.

The future contract must define cancellation safety, drop behavior, wakeups, deadlines, and how panics or host failures are translated. Async cancellation is cooperative and must be observed at defined suspension points; dropping a future must not silently claim that external side effects were rolled back. A cancelled future is not automatically a rolled-back transaction; external operations need their own idempotency or compensation contract.

### 6.2 Structured task groups

Bro uses scoped child tasks rather than unmanaged goroutines or implicit background work.

~~~bro
public async fn load_dashboard(id: UserId) -> Result<Dashboard, DashboardError> !{storage} {
    task_group {
        user_task = spawn load_user(id);
        orders_task = spawn load_orders(id);

        user = user_task.await?;
        orders = orders_task.await?;

        Dashboard {
            user: user,
            orders: orders,
        }
    }
}
~~~

A task_group owns every child spawned inside it. The group uses fail-fast behavior: when an uncaught child failure is observed, it requests cancellation of the other children. The group still joins every child before leaving scope and does not return while children are accessing scoped data. All actual child failures are retained and reported in deterministic spawn order; cancellation caused only by sibling failure does not replace the originating failure. Parent cancellation is a distinct outcome. Detached work requires an explicitly granted host capability and is not part of ordinary safe concurrency.

Every task spawned into a task_group must be Send so a compatible scheduler may run it on another worker thread. Values shared by reference across threads must be Sync. Arc<T> is shareable across threads only when T satisfies Sync. A scheduler cannot bypass these compile-time requirements. Child tasks are joined by the owning group and cannot outlive borrowed values from that group.

The exact aggregate error rules and failure precedence must be defined so that different schedulers return the same observable result.

### 6.3 Channels and coordination

Channels are typed, multi-producer/multi-consumer communication primitives. A channel has a finite capacity; capacity zero means rendezvous. There is no implicit unbounded queue. Channel::new(capacity) creates the channel; sender() and receiver() return typed endpoints. Capacity zero creates a rendezvous channel. Cloned endpoints participate in the same bounded channel. Receiving returns Option<T> and becomes None only after all senders close or are dropped.

~~~bro
public fn make_job_channel() -> (Sender<Job>, Receiver<Job>) {
    channel = Channel::new(128);
    (channel.sender(), channel.receiver())
}

public async fn submit_job(job: Job, sender: &Sender<Job>) -> Result<Unit, SendError> {
    sender.send(job).await?;
    Unit
}
~~~

~~~bro
public async fn worker(receiver: Receiver<Job>) -> Result<Unit, WorkerError> {
    loop {
        match receiver.receive().await {
            Some(job) => process(job).await?,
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
    message = receiver.receive() => handle_message(message).await?,
    _ = shutdown.cancelled() => break,
}
~~~

Each arm owns one future. The select scope cancels losing futures when one arm completes. If multiple arms are ready at the same observation point, source order is the specified tie-break. It must not permit two simultaneous mutable borrows of the same endpoint.

The concurrency model should include cancellation tokens, deadlines, bounded task groups, and synchronization primitives. It should not promise that scheduling order is deterministic; it must guarantee memory safety and documented synchronization behavior.

### 6.4 Cancellation, deadlines, and time

Cancellation is cooperative. The language and ProgramEngine contract must define cancellation observation points, propagation to child tasks, scope-exit behavior, and the treatment of unfinished children. A cancellation request does not prove that arbitrary blocking foreign code has stopped, and it does not prove that an external side effect was rolled back.

An optional deadline constrains how long an operation may continue. Deadline measurement must use a monotonic clock, not wall-clock time. Child operations inherit the parent's remaining deadline unless an explicit rule narrows or otherwise transforms it; they must not silently extend the caller's deadline. Timeout and cancellation are distinct outcomes. If an external mutation may have committed before cancellation or timeout, the operation outcome remains indeterminate until reconciled.

The language must not introduce a hidden global timeout or require every operation to have one. Deadline and cancellation policies are explicit inputs or scope settings, and hosts must declare the degree to which their scheduler and providers cooperate with them.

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
    service = UserService::new(SqlUserRepository::connect()?);
    service.start()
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

### 7.3 Simple package management

A project has one small manifest, one generated lockfile, and one dependency command surface.

~~~toml
[package]
name = "billing"
version = "0.1.0"
edition = "1"

[dependencies]
http = "1"
xiron = "1"
~~~

The manifest contains only package identity, the Bro edition, and direct dependencies. Most projects need no additional configuration. Dependencies are all ordinary packages; a package may expose libraries, declaration attributes, compiler adapters, or host integrations through its package metadata.

Typical commands:

~~~sh
bro new billing
cd billing
bro add http
bro add xiron
bro remove http
bro update
bro check
bro build
bro run
~~~

These are the intended package-manager commands, not a claim that the complete package manager is implemented today. `bro add` and `bro remove` update the manifest. Bro resolves exact transitive versions and integrity digests into `bro.lock`; the lockfile is generated and maintained by Bro and is not hand-edited. `bro update` refreshes resolution and writes the new lockfile.

There is no separate `extensions.toml`, manually maintained plugin registry, language-profile manifest, or duplicate extension lockfile. A package-provided attribute such as `@xiron::durable` is discovered through the normal dependency graph. The compiler rejects attributes from undeclared packages.

For reproducible builds, CI and release builds use the checked-in lockfile in frozen mode. Registry trust, package integrity, dependency source policy, signing, and build-time execution restrictions are enforced by the package manager and host, not added as routine syntax to every project.

## 8. Effects, capabilities, and security

Type correctness does not imply authority to access a network, filesystem, process, secret store, or clock. Bro separates effect declarations from host permission grants.

- Functions declare the effects they may perform through an explicit effect set in their typed signature, for example `public async fn fetch_user(id: UserId) -> Result<User, NetworkError> !{network}`. Core effect labels are `filesystem`, `network`, `storage`, `process`, `terminal`, `clock`, `randomness`, `environment`, `secrets`, and `unsafe`; installed packages may contribute namespaced effects; the compiler records the package identity and version in the generated lockfile and build provenance. An omitted effect set means the function has no externally observable host effects; calling a function with effects requires the caller to declare a compatible upper bound.
- Effects propagate through calls and are checked against the caller's declared effect set and the host's granted capabilities.
- The host grants capabilities using trusted deployment configuration. Source code cannot grant itself permissions.
- File and network access use injected capability-bearing interfaces rather than ambient global APIs.
- Unsafe memory access and foreign-function calls are visibly marked and isolated.
- Dependency and extension code is subject to the same build provenance and runtime capability policy as the application.
- Safe code must not depend on hidden process-global mutable state.

A source declaration may state that network access is required; only the host can grant access to named destinations. The `network` effect does not grant arbitrary network access: the injected client and host capability policy constrain destinations and operations. A company extension cannot bypass the host's policy by adding a keyword.

### 8.1 Optional contracts and assurance

Bro should support declaration-level preconditions, postconditions, and invariants for APIs and types whose authors choose to state stronger guarantees. These contracts are optional; the language must not require every function or type to carry them. A contract is an obligation to callers, implementers, or maintainers, not evidence that the property has been verified.

The compiler and tools should distinguish a contract accepted as well-formed; a contract dynamically checked in a selected build or runtime mode; a contract statically established by an analysis that supports the claim; and a contract that remains unproven or unverifiable. Runtime checking and static proof are different assurances. Failure to prove a contract must not silently become success, and the tool must not claim a proof when it only inserted an assertion.

Contracts use dedicated declaration clauses such as requires and ensures, with type invariants attached to the type declaration. They are not declaration attributes: @ remains reserved for package-provided declaration metadata. Contract clauses are optional and use a pure, side-effect-free expression subset. The first practical enforcement mode is opt-in runtime checking. Tooling may report static establishment only when an analysis actually proves the property under documented assumptions; otherwise it reports runtime-checked, declared-but-unchecked, or unproven status. No full theorem prover is required for the first general-purpose release. Contract checks are selected per declaration and controlled by explicit build/test policy; project-wide defaults belong in the existing bro.toml/build configuration, not a separate profile manifest. The normal type, ownership, effect, and capability rules remain mandatory for safe code regardless of whether additional contracts are declared.

### 8.2 Explicit operation outcomes and retry safety

Result<T, E> represents ordinary success or a typed failure. It is not sufficient by itself to describe every distributed operation: a request may have reached a remote system and committed even though the caller lost the response. Bro should provide a standard OperationOutcome<T, E> concept with three states: Completed(T), NotCommitted(E), and Indeterminate(OperationId, E). NotCommitted may be returned only when the provider can establish that the side effect did not commit. Indeterminate preserves the operation identity and cause so an OperationReconciler capability can query the provider later. A provider that cannot establish the result must not convert uncertainty into a definite failure.

Retry permission is represented separately from failure classification. An operation may be retried only when its idempotency contract, idempotency key, conditional request, or provider reconciliation behavior makes the retry safe under the selected policy. The standard library should provide an explicit RetryPolicy value/API for attempt limits, deadlines, backoff, and jitter; executing retries is opt-in and belongs to the calling library or host. Bro must not retry arbitrary mutations automatically or promise exactly-once external side effects.

Recovery is a policy decision and may involve read-only status reconciliation, compensation, or application intervention. Cancellation and timeout must not be interpreted as proof that a side effect did not commit. Durable workflow scheduling, checkpointing, and restart recovery may be supplied by an optional host integration such as Xiron; they are not mandatory Bro core services.

### 8.3 Optional operability and deterministic testing

The typed IR and runtime contracts should preserve source provenance and task/operation relationships needed for diagnostics and optional instrumentation. Instrumentation should be vendor-neutral at the semantic boundary and able to interoperate with established trace-context conventions. Telemetry collection and export are opt-in; secrets and sensitive payloads must not be captured by default.

Test interfaces should allow a host to substitute clocks, random sources, schedulers, and external service adapters. A test engine may provide deterministic scheduling, fault injection, and replay. These are testing capabilities, not a claim that production execution or all external systems are deterministic. The exact test interfaces may be standard-library or host services and remain open.


### 8.4 Isolated execution boundaries

Bro should provide a portable, host-enforced isolation contract for selected functions or task execution units. Isolation is a first-class execution capability, but it is not the same as a container, and it is not implemented by the current resource-plan engine or compiler-provider supervisor. The existing compiler-host policies protect supervised BCEP compiler processes only; they do not sandbox general-purpose Bro functions.

A proposed core declaration attribute is:

~~~bro
@bro::isolate(profile = "untrusted")
public async fn evaluate_code(input: CodeInput) -> Result<CodeResult, ExecutionError> !{compute} {
    // The host runs this execution unit under at least the named isolation profile.
}
~~~

This is an illustrative design candidate, not frozen syntax or an implemented feature. `bro::isolate` is intended to be a reserved core-defined attribute because its meaning is security-sensitive and must not be supplied, redefined, or silently ignored by an optional package. It applies to an explicit asynchronous execution boundary, not arbitrary synchronous functions or every nested call by implication.

The attribute requests a minimum isolation profile from trusted host configuration. Profile names and their concrete guarantees are host/deployment-defined and versioned; examples such as `restricted` or `untrusted` are illustrative, not universal built-in profiles. A host may strengthen the requested boundary but must not weaken it. If no configured provider can meet the required profile on the current platform, execution is rejected before user code runs. The runtime must never silently fall back to in-process execution.

Keep four independent declarations/policies:

- **Isolation profile:** minimum security boundary for this execution unit.
- **Effects and capabilities:** what operations the function may request. The host grants concrete capabilities separately; the isolation attribute grants none.
- **Resource budgets:** CPU, memory, wall-clock time, process/thread count, workspace disk, output size, and other quotas. These are host-enforced policies, not implied by the profile name.
- **Execution backend:** the mechanism selected by trusted host policy, such as a native OS sandbox, WASM runtime, OCI-compatible container runtime, microVM, or remote isolation service. Source code does not select a vendor or image.

The execution boundary must have explicit input/output and lifecycle semantics. Initially, values crossing the boundary must implement a versioned serialization/ABI contract. Borrowed references, stack addresses, implicit shared mutable state, arbitrary closures/captures, and process-local FFI handles cannot cross unless a later explicit contract defines their safe transfer. Capabilities are passed explicitly and attenuated by host policy. The ProgramEngine contract must define typed failure mapping, cancellation and deadline propagation, child-task joining, resource-budget inheritance, observable effects, cleanup, and nested isolation behavior.

A container provides packaging and process/environment separation; it is not by itself proof of a strong security boundary. Bro should define the policy and adapter contracts and may ship reference providers, but should not embed a mandatory Docker daemon or implement an OCI runtime. Third-party OCI, WASM, OS-sandbox, and microVM providers remain replaceable and must advertise only guarantees they can enforce. Xiron may schedule and durably orchestrate isolated workloads, but it is not required for local isolation and does not own Bro's language semantics.

## 9. Replaceable language rules, compilers, and engines

This is a defining Bro feature. Source meaning, language frontend, compiler, and execution engine are separate contracts.

### 9.1 Replaceable implementations with preserved semantics

A compatible compiler or engine may be replaced without rewriting source. A replacement must declare the exact Bro edition, required attribute-provider contracts, IR schema, dialects, target ABI, async contract, capability model, and artifact formats it supports. Bro is intended for command-line tools, servers, desktop applications, distributed services, data processing, and systems software; the current resource-oriented CLI is one use case, not the language's limit.

The selection is made by the build/deployment host, not by adding vendor names to .bro files. A compiler produces an artifact; it does not execute or deploy it. A ProgramEngine interprets a supported verified IR or runs a supported artifact. The resource-plan ExecutionEngine remains separate from the general-purpose ProgramEngine.

Conformance suites must compare successful results, typed errors, state changes, cancellation behavior, effect boundaries, serialization, and concurrency guarantees. Passing tests is evidence of compatibility, not a mathematical proof for every program. Unsupported features must fail closed before execution.

### 9.2 Package-provided attributes and extensions

The first-edition extension model uses ordinary Bro packages. There is no separate extension registry file, syntax-extension list, language-profile file, or manually curated plugin lockfile for routine projects.

An extension package declares the attributes it provides in its package metadata. Adding the package as a dependency makes its namespaced attributes available to the compiler. Ordinary exported types and functions are imported with `use`; declaration attributes are written using the provider namespace, such as `@xiron::durable`.

Example project manifest:

~~~toml
[package]
name = "billing"
version = "0.1.0"
edition = "1"

[dependencies]
xiron = "1"
~~~

Install it through the normal package command:

~~~sh
bro add xiron
~~~

Then use the extension in source:

~~~bro
@xiron::durable(store = "orders", key = "order_id")
public async fn process_order(
    order_id: OrderId
) -> Result<Receipt, OrderError> !{storage} {
    order = load_order(order_id).await?;
    save_receipt(order).await
}
~~~

The example is illustrative; it does not claim an existing Xiron durability package or command is implemented. Without the dependency, `@xiron::durable` is an unknown-attribute error. Bro does not silently ignore it or substitute a default durability implementation.

Package attributes are versioned with their package. The compiler checks the package's declared Bro edition, attribute contract version, accepted declaration targets, typed arguments, IR contribution, and required capabilities before compiling the annotated declaration. One package manager resolves normal libraries and compiler/host extensions; users do not maintain a second extension dependency system.

### 9.3 Replacing behavior without forking the language

Bro separates three kinds of customization:

1. **Implementation replacement:** a host chooses another compiler, scheduler, allocator, storage adapter, or ProgramEngine that implements the same Bro contract. Source remains unchanged and keeps the same meaning.
2. **Declaration-scoped extension:** an attribute opts one declaration into behavior supplied by a package. For example, `@company::managed` may select a company class allocator or `@company::tracked` may attach approved change-tracking behavior to a binding. The choice is visible at the declaration and does not change unrelated declarations.
3. **Language-semantic fork:** changing the meaning or safety guarantees of core syntax globally is not an ordinary extension. It requires a separately identified language implementation/edition and is intentionally outside the normal package workflow. A dependency must never silently redefine `fn`, `struct`, `class`, bindings, ownership, or type checking for every source file.

A company can therefore replace the implementation strategy for a specific class, struct, field, or binding by applying a namespaced attribute or implementing a public trait contract. It cannot globally rewrite the meaning of all declarations merely by installing a package.

An attribute may replace layout, storage, persistence, tracking, or generated implementation details only within its declared contract. The normal verifier remains authoritative for static typing, ownership, borrowing, effects, and memory safety. Any attribute that changes observable behavior must document that behavior and record its package/version in build provenance.

No monkey-patching of compiled symbols, mutable global parser registry, registration-order override, or implicit semantic replacement is allowed.

### 9.4 Extension execution and trust

The initial in-process extension contract may use native Rust packages compiled into a host. Bro must not promise a stable native dynamic-library ABI prematurely. A later out-of-process or WebAssembly extension protocol should define sandboxing, memory limits, capability grants, version negotiation, cancellation, and resource quotas before it is accepted.

The parser and type checker must not run arbitrary untrusted extension code with unrestricted host privileges. Extensions must declare build-time and runtime effects.

### 9.5 Installable compiler engines and standard provider protocol

A compiler engine is a replaceable implementation of Bro's verified-IR-to-artifact contract. It may be developed independently, implemented in another programming language, packaged, installed, and selected without changing the application's .bro source.

The Bro Compiler Engine Protocol (BCEP) is the standard external provider contract. It defines capability discovery and negotiation, versioned compile requests, diagnostics, artifact transfer, cancellation, health, provenance, and conformance. Its first normative wire binding should use Protocol Buffers and gRPC. The provider consumes verified ProgramIR and returns artifacts; it does not define Bro source semantics, parse around the frontend, execute the artifact, or grant itself host permissions. See [the compiler-engine protocol](architecture/compiler-engine-protocol.md).

Provider packages are ordinary dependencies resolved by the existing package manager and pinned by bro.lock. A project may select a preferred compiler provider in bro.toml, or a build/host may override it. The exact manifest fields and CLI commands remain to be implemented. There is no second plugin manifest or provider lockfile. Compiler selection is never a vendor-specific .bro keyword or declaration attribute.

The host preflights the provider's BCEP version, Bro semantic edition, ProgramIR schema, dialects, required features and attributes, target, ABI, artifact format, and runtime requirements. An incompatible provider is rejected before compilation. Build provenance and cache identity include provider identity, version, protocol version, package digest, toolchain identity, and compilation inputs.

Compiler-provider selection and ProgramEngine selection are separate. A compatible compiler may emit artifacts for a target/runtime pair that the current host cannot execute. The host must validate artifact compatibility; changing compilers does not automatically change the runtime.

The trusted host owns provider launch, isolation, resource limits, build-time capabilities, and process lifecycle. The provider may be implemented in any language that can implement the published BCEP binding. Bro must not require a stable native Rust plugin ABI. An embedded adapter may be supported, but the out-of-process protocol is the portable provider boundary.

A replacement is accepted only when it supports the program's Bro edition, semantic contract, IR and dialect versions, required attributes, effects, ABI, target, and artifact/runtime requirements. Conformance is tested against the required language semantics, typed failures, resource lifecycle, cancellation, effects, and concurrency behavior.

## 10. Compilation and execution pipeline

The expected general-purpose pipeline is:

~~~text
.bro source files
      |
      v
Bro edition + resolved package dependencies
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
Bro Compiler Engine Protocol (BCEP)
      |
      v
selected compiler engine provider
      |
      v
identified artifact + provider provenance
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

Bro should also distinguish facts from assurances. A successful type check is not a proof of a postcondition; a runtime assertion is not a static proof; a cancellation request is not a confirmed rollback; and an unknown remote outcome is not a definite failure. Tooling must state which guarantee was checked and which assumptions remain.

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
8. A published BCEP schema, provider host/registry, at least one production compiler provider, and one separate ProgramEngine path.
9. A second independent provider in a different implementation language that passes the same protocol/semantic conformance suite.
10. A replaceable compiler and engine demonstration with semantic conformance tests.
10. Package resolution, lockfile integrity, package-provided attribute validation, extension trust, and host capability checks.
11. Explicit resource cleanup and failure semantics, including the distinction between a definite operation failure and an indeterminate external outcome.
12. Defined structured cancellation, child-task joining, and optional monotonic deadlines across scheduler and host boundaries.
13. An opt-in contract mechanism with precise diagnostics that distinguish runtime checking from static establishment.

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
- Mandatory preconditions, postconditions, or formal proofs on every declaration.
- Automatic retries of arbitrary failed mutations or an exactly-once guarantee for external side effects.
- Destructors that are required to perform fallible asynchronous I/O or guarantee remote rollback.

### Acceptance criteria

The design is ready to implement only when:

- every syntax form has exactly one grammar production and one semantic rule;
- valid, invalid, and incomplete examples have golden parser and diagnostic fixtures;
- type, ownership, effect, async, and concurrency rules are expressed in verifier-checkable contracts;
- core examples compile through the real frontend and verified ProgramIR path;
- the same conformance suite passes against at least two compatible compiler/engine implementations;
- incompatible or missing extensions fail before program execution;
- changing a compatible host engine does not change specified program results or typed failure behavior;
- contracts, when declared, report whether they were checked dynamically, established statically, or left unproven;
- a cancelled or timed-out remote mutation is not misreported as definitely uncommitted; and
- no backend silently changes resource-lifecycle, cancellation, or failure semantics.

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
    input.validate()?;
    existing = repository.find_by_email(input.email).await?;

    match existing {
        Some(_) => return Err(UserError::DuplicateEmail),
        None => Unit,
    }

    password_hash = hash_password(input.password)?;
    repository.insert(input.email, password_hash).await
}
~~~

### Command-line program

~~~bro
public async fn main(args: [Text]) -> Result<Unit, CliError> !{terminal} {
    match args.get(0) {
        Some(command) if command == "report" => run_report(args).await?,
        Some(command) if command == "sync" => run_sync(args).await?,
        _ => print_usage(),
    }

    Unit
}
~~~

### Concurrent processing

~~~bro
public async fn process_batch(jobs: [Job]) -> Result<[JobResult], BatchError> {
    task_group {
        mut tasks: [Task<Result<JobResult, BatchError>>] = [];

        for job in &jobs {
            tasks.push(spawn process_job(job));
        }

        mut results: [JobResult] = [];
        for task in tasks {
            result = task.await?;
            results.push(result);
        }

        results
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
- Exact attribute-provider contract, allowed declaration targets, extension trust model, and package/compiler compatibility negotiation.
- ProgramIR representation for ownership, generics, traits, async state machines, and concurrency.
- Package registry trust, dependency reproducibility, and build-script policy.

No open decision may be silently settled by a parser implementation. Each must be recorded in the language specification and covered by conformance tests.
