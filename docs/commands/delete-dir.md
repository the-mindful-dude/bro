# delete dir

Remove directories from their original location. By default, bro moves the entire directory tree to a hidden sibling recovery path. See [delete](delete.md) for batch safety and permanent deletion.

## Syntax

```bash
bro delete dir PATH...
bro delete dir PATH... --recursive
bro delete --permanent dir PATH... --recursive
```

## Examples

```bash
bro delete dir empty-cache/
bro delete dir build/ target/ --recursive
bro find dir cache ./ and delete dir
bro delete --permanent dir generated/ --recursive
```

## Where it applies

- Accepts one or more directory paths.
- Empty directories can be removed without recursion.
- `--recursive` is required for non-empty directories.
- Normal deletion preserves the complete tree under a reported `.bro-trash-*` path.
- Can be used as a pipeline action with `and delete dir`.

## Where it does not apply

- Files are rejected.
- Without `--recursive`, non-empty directories remain untouched.
- `--permanent` bypasses recovery and cannot be undone.
