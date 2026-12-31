# copy file

Copy one or more files. This is the strict file-only form of [copy](copy.md).

## Syntax

```bash
bro copy file SOURCE... --to DESTINATION
```

## Examples

```bash
bro copy file main.ts --to backup/
bro copy file README.md Cargo.toml -t project-meta/
bro copy file src/main.rs --to snapshot/main.rs --force
```

## Where it applies

- Every source must be a regular file.
- Multiple file sources can be copied to a directory.
- `--force` allows replacement of an existing regular-file destination.
- The destination may be an existing directory or an exact file path for one source.

## Where it does not apply

- Directory sources are rejected.
- Multiple sources cannot target one exact file path.
- A directory destination is required for multiple sources.
