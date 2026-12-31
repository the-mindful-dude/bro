# where

Filter typed resources emitted by the immediately preceding resource-producing command or pipeline stage. It is a pipeline selection clause, not an independent search. The predicate engine evaluates resource identity, kind, opaque location, and declared attributes without requiring a filesystem path.

## Syntax and examples

```bash
bro list . where type = file
bro find file . ./src/ where extension = rs
bro list . where type = file and size >= 1KiB
bro list . where type = file or name contains README
bro list . where '(' type = file or name contains README ')' and extension = rs
bro list . where modified > 7d
```

Provider-neutral predicates:

- `type = KIND`: match the resource kind declared by its provider.
- `name`: match the optional `name` attribute.
- `location`: match the opaque resource location. It is not interpreted as a path by the language engine.
- `attribute.KEY`: match a provider-defined string attribute, for example `attribute.status = running`. Supports `=`, `contains`, `starts-with`, and `ends-with`.

Metadata predicates supported by the built-in filesystem provider:

- `extension = EXT`: match a file extension.
- `size =|>|>=|<|<= SIZE`: compare file sizes; supports B, KB, MB, GB, KiB, MiB, GiB.
- `modified =|>|>=|<|<= AGE`: compare relative age using s, m, h, d, or w units.

## Boolean logic

- `and` binds more tightly than `or`.
- Parentheses override precedence and may be nested.
- Quote parentheses as separate shell arguments to prevent shell grouping.
- `and` followed by a pipeline action keyword starts the next stage, not another predicate.

## Where it applies

- After any command or stage that emits the typed resource output contract.
- Selection predicates preserve the original resource identity, provider, location, kind, and attributes.
- Provider-specific execution stages may impose additional requirements. For example, filesystem copy, move, delete, create, and write stages accept only resources provided by the filesystem adapter.

## Where it does not apply

- It cannot precede a resource-producing command as a standalone search.
- It cannot filter arbitrary terminal text or JSON fields outside the typed resource output contract.
- It does not alter the traversal scope or search query of the preceding command.
