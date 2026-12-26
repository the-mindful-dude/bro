# delete dir

Delete directories only. See [delete](delete.md) for shorthand and file deletion.

## Syntax

```bash
bro delete dir PATH...
```

## Examples

```bash
bro delete dir empty-cache/
bro delete dir build/ target/ --recursive
bro find dir cache ./ and delete dir
```

## Where it applies

- Accepts one or more directory paths.
- Empty directories can be removed directly.
- `--recursive` is required for non-empty directories.
- Can be used as a pipeline action with `and delete dir`.

## Where it does not apply

- Files are rejected.
- Without `--recursive`, non-empty directories remain untouched.
