# delete file

Delete regular files only. See [delete](delete.md) for shorthand and directory deletion.

## Syntax

```bash
bro delete file PATH...
```

## Examples

```bash
bro delete file old.log
bro delete file a.tmp b.tmp c.tmp
bro find file . ./build/ and delete file
```

## Where it applies

- Accepts one or more file paths.
- Enforces file type rather than inferring it.
- Can be used as a pipeline action with `and delete file`.

## Where it does not apply

- Directories are rejected.
- It does not recursively remove a directory tree.
