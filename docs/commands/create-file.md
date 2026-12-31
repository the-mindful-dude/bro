# create file

Create one or more regular files. This is the strict file-only form of [create](create.md).

## Syntax

```bash
bro create file PATH...
```

## Examples

```bash
bro create file main.ts
bro create file src/main.rs src/lib.rs
bro create file README.md --force
bro create file main.ts and write file "fn main() {}"
```

## Where it applies

- Every supplied path must resolve to a regular file.
- Multiple files can be created in one command.
- Missing parent directories are created.
- In pipelines, it can be used as a create action against each input directory: `and create file NAME`.

## Where it does not apply

- Directory paths are rejected.
- Existing file content is only replaced with `--force`.
- Pipeline `create file NAME` takes one child name per input directory; it is not the same grammar as the top-level command.
