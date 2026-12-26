# reverse (pipeline stage)

Reverse the order of resources from the preceding stage.

## Syntax and examples
```bash
bro list . -r and reverse
bro find file . ./src/ and sort name asc and reverse
```

## Where it applies
- Pipeline stage only.
- Changes order without changing resource paths or types.
- Affects the order consumed by later copy and move stages.

## Where it does not apply
- It is not a standalone command.
- It does not reverse file contents or directory structures.
