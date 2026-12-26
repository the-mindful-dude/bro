# copy dir

Copy a directory and its contents. This is the strict directory-only form of [copy](copy.md).

## Syntax

```bash
bro copy dir SOURCE --to DESTINATION
```

## Examples

```bash
bro copy dir src/ --to backup/
bro copy dir assets/ -t public/assets/
bro copy dir packages/ --to archived-packages/ --force
```

## Where it applies

- The source must be a directory.
- Contents are copied recursively.
- An existing directory destination receives the source directory by name.
- `--force` allows compatible destination replacement.

## Where it does not apply

- File sources are rejected.
- This typed form accepts one source directory.
- It does not provide cross-filesystem move semantics; use [move](move.md) for moving.
