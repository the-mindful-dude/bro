# create

Create one or more files or directories. Each shorthand path is inferred independently: an existing directory remains a directory, a new path ending in a separator is a directory, and other new paths are files.

## Syntax

```bash
bro create PATH...
bro create file PATH...
bro create dir PATH...
```

## Examples

```bash
bro create main.ts packages/
bro create file main.ts README.md
bro create dir packages/ resources/
bro create file src/main.rs --force
```

## Where it applies

- Accepts one or more paths.
- Creates missing parent directories automatically.
- Shorthand can create files and directories in the same invocation.
- Can be a pipeline source because it publishes typed resources.
- Explicit `file` or `dir` restricts every path to that resource type.

## Where it does not apply

- Explicit type mode does not accept the other resource type.
- Existing files are not replaced without `--force`.
- A directory path is not replaced with a file, or vice versa.
- It does not create symbolic links.
- A `where` clause can filter its typed results in a pipeline, but create itself does not support a `where` option before execution.

See [create file](create-file.md) and [create dir](create-dir.md).
