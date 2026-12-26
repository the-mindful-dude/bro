# where

Filter typed filesystem resources emitted by the immediately preceding resource-producing command or pipeline stage. It is a pipeline selection clause, not an independent filesystem search.

## Syntax and examples
```bash
bro list . where type = file
bro find file . ./src/ where extension = rs
bro list . where type = file and size >= 1KiB
bro list . where type = file or name contains README
bro list . where '(' type = file or name contains README ')' and extension = rs
bro list . where modified > 7d
```

## Predicates
- `type = file|dir`
- `name` and `path`: `=`, `contains`, `starts-with`, `ends-with`
- `extension = EXT`: files only
- `size =|>|>=|<|<= SIZE`: files only; B, KB, MB, GB, KiB, MiB, GiB
- `modified =|>|>=|<|<= AGE`: relative age with s, m, h, d, w units

## Boolean logic
- `and` binds more tightly than `or`.
- Parentheses override precedence and may be nested.
- Quote parentheses as separate shell arguments to prevent shell grouping.
- `and` followed by a pipeline action keyword starts the next stage, not another predicate.

## Where it applies
- After `list`, `find`, `create`, or another stage that emits typed filesystem resources.
- Before pipeline actions such as copy, move, delete, create, write, take, skip, reverse or sort.

## Where it does not apply
- It cannot precede a resource-producing command as a standalone search.
- It cannot filter arbitrary terminal text or JSON fields outside the typed filesystem output contract.
- It does not alter the traversal scope or search query of the preceding command.
