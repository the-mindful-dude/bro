# delete

Delete files or directories. Shorthand inspects each existing path; typed forms enforce a resource type.

## Syntax

```bash
bro delete PATH...
bro delete file PATH...
bro delete dir PATH...
```

## Examples

```bash
bro delete old-notes.txt
bro delete file old-a.txt old-b.txt
bro delete dir cache/ --recursive
bro list . -r where name ends-with .tmp and delete
```

## Where it applies

- Accepts multiple paths.
- Shorthand determines the existing resource type.
- Empty directories can be removed without recursion.
- `--recursive` permits removal of non-empty directories.
- Symbolic links are removed as links, not followed.
- Pipeline `and delete [file|dir]` consumes the preceding typed results.

## Where it does not apply

- A non-empty directory is not removed without `--recursive`.
- Explicit `file` rejects directories; explicit `dir` rejects files.
- It does not provide a recovery/trash mechanism.
