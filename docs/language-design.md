# Bro language design

**Status:** The canonical design baseline is [Bro Language Specification](language-specification.md). The general-purpose language is proposed and is not yet implemented by the current CLI parser.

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

Attributes are namespaced, versioned, type-checked, and valid only on declared target kinds. They may contribute verified lowering or implementation strategies, but cannot bypass Bro's type, ownership, effect, or memory-safety checks. A package cannot silently redefine core keywords for every file.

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

The source program should not need to know which compiler, scheduler, allocator, or program engine will run it. A host can select compatible implementations behind versioned contracts. Compiler and runtime replacement must preserve the selected language semantics.

Extensions should normally opt declarations into behavior with attributes or implement public traits. Changing the meaning of core syntax globally is a language fork, not a normal package install. That boundary prevents one dependency from unexpectedly changing every variable, class, or function in a project.

Bro is intended for general-purpose software: command-line applications, servers, desktop applications, distributed systems, data processing, and systems programming. The resource-oriented CLI is one current application, not the language's scope.

## 6. What is implemented today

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

The general-purpose syntax and package behavior above remain design targets. The current command frontend does not compile these general-purpose programs to ProgramIR.

## Related architecture

- [Language Specification](language-specification.md)
- [Language packages and frontends](architecture/language-packages.md)
- [Common Intermediate Representation](architecture/common-ir.md)
- [Compiler backends and artifacts](architecture/compiler-backends.md)
- [Execution engines and host capabilities](architecture/execution-engines.md)
