# delete file

Remove files from their original location. By default, deletion is reversible through a hidden sibling recovery path. See [delete](delete.md) for batch safety and permanent deletion.

## Syntax

```bash
bro delete file PATH...
bro delete --permanent file PATH...
```

## Examples

```bash
bro delete file old.log
bro delete file a.tmp b.tmp c.tmp
bro find file . ./build/ and delete file
bro delete --permanent file generated.tmp
```

## Where it applies

- Accepts one or more file paths.
- Enforces file type; symbolic links are treated as links and are not followed.
- Reports a `.bro-trash-*` recovery path for each successful normal deletion.
- Can be used as a pipeline action with `and delete file`.

## Where it does not apply

- Directories are rejected.
- It does not recursively remove a directory tree.
- `--permanent` bypasses recovery and cannot be undone.
