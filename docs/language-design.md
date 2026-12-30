# Bro language design

**Status:** The canonical syntax and semantic direction is defined in [Language Specification — Design Baseline](language-specification.md). The general-purpose language described there is proposed and is not yet implemented by the current CLI parser.

Bro should feel familiar to developers of statically typed systems languages while removing ceremony that does not improve clarity. It should use a small, consistent Rust-inspired core: explicit declaration kinds, ownership and borrowing, typed errors, structured concurrency, and replaceable implementation contracts.

## Core source shape

Variable declarations use the variable name, not a declaration keyword. The @ prefix is reserved for references to existing values and callable symbols.

~~~bro
# Each declaration example is independent.
user = @load_user(@user_id)?;
typed_user: User = @load_user(@user_id)?;
later_user: User;
@later_user = @load_user(@user_id)?;

mut retries: U32 = 0;
@retries = (@retries + 1)?;
~~~

There is one declaration form for each named construct:

~~~bro
public fn calculate_total(items: [Item]) -> Result<Money, Error> {
    total = @items.iter().map(|item| @item.price).sum()?;
    @total
}

public struct User {
    public id: UserId,
    private password_hash: PasswordHash,
}

public class UserService {
    private repository: Arc<dyn UserRepository>,
}

public enum UserState {
    Pending,
    Active,
    Suspended,
}

public trait UserRepository {
    public async fn find(&self, id: UserId) -> Result<Option<User>, RepositoryError> !{storage};
}
~~~

The language is fully statically typed. Local inference is permitted only when the compiler can establish one concrete type. Public signatures and API contracts are explicit. There is no null; Option<T> represents absence and Result<T, E> represents failure.

## Async and concurrency

Async operations use async fn and await. Concurrent child work runs in structured task groups, with cancellation and joining rather than unmanaged background tasks. Communication uses typed channels with bounded capacity and backpressure.

~~~bro
public async fn load_dashboard(id: UserId) -> Result<Dashboard, Error> !{storage} {
    task_group {
        user_task = spawn @load_user(@id);
        orders_task = spawn @load_orders(@id);

        user = @user_task.await?;
        orders = @orders_task.await?;

        Dashboard { user: @user, orders: @orders }
    }
}
~~~

## Files and imports

Source files use .bro. A module declaration maps to one deterministic file path, while use imports selected symbols.

~~~bro
mod users;
use users::User;
use users::UserService;
use users::repository::SqlUserRepository;

public fn main() -> Result<Unit, AppError> {
    service = @UserService::new(@SqlUserRepository::connect()?);
    @service.start()
}
~~~

The package root is src/main.bro for an executable or src/lib.bro for a library. A declared child module users resolves to src/users.bro; a child module declared inside users.bro resolves below src/users/. There is no alternative index or mod file convention. Package dependencies and exact versions are recorded in bro.toml and bro.lock.

## Extensibility and replacement

A source file does not select a compiler, runtime, scheduler, allocator, or deployment engine. Those are host-selected implementations behind versioned contracts.

A company can register syntax extensions, semantic adapters, custom IR dialects, compiler backends, program engines, schedulers, and allocators through a pinned language profile and host configuration. Core declaration meaning can be overridden only through an explicitly named and versioned profile. A compatible implementation replacement preserves program semantics; a semantic override is an intentional compatibility boundary.

Extensions cannot silently weaken static typing, ownership, effect verification, or host capability enforcement. Conflicting syntax providers fail resolution rather than winning by load order.

## What is supported today

The current product surface is Bro's resource-oriented CLI command language. These are supported command examples, not general-purpose application source:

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

The general-purpose syntax and examples above are design targets. The current command frontend does not compile these general-purpose programs to ProgramIR. The language specification records the required grammar, semantics, module model, memory model, async/concurrency model, extension contract, and implementation acceptance criteria.

## Related architecture

- [Language Specification — Design Baseline](language-specification.md)
- [Language packages and frontends](architecture/language-packages.md)
- [Common Intermediate Representation](architecture/common-ir.md)
- [Compiler backends and artifacts](architecture/compiler-backends.md)
- [Execution engines and host capabilities](architecture/execution-engines.md)
