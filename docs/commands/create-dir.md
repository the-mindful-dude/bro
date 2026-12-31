# create dir

Create one or more directories. This is the strict directory-only form of [create](create.md).

## Syntax

```bash
bro create dir PATH...
```

## Examples

```bash
bro create dir packages/
bro create dir src/components/ tests/
bro create dir packages/feature-a packages/feature-b
```

## Where it applies

- Every supplied path must resolve to a directory.
- Multiple directories can be created in one command.
- Missing parent directories are created automatically.
- In a pipeline, `and create dir NAME` creates a child directory in each input directory.

## Where it does not apply

- File paths are rejected.
- Existing directories are reported as already existing, not emptied or replaced.
- Pipeline `create dir NAME` accepts a single child name, not a multi-component path.
