# list

List the direct children of a directory as a tree. Use `-r/--recursive` to include nested resources.

## Syntax

```bash
bro list [PATH]
bro list file [PATH]
bro list dir [PATH]
```

## Examples

```bash
bro list .
bro list . -r
bro list file ./src/ -r
bro list dir . --verbose
bro list . -r -e node_modules -e target
bro list . -r -e '**/cache/**'
bro list . -r where type = file and extension = rs
```

## Where it applies

- Defaults to the current working directory.
- Shorthand lists files and directories.
- Typed forms list only files or only directories.
- Without recursion, only direct children are traversed.
- `--verbose` shows direct-child counts and human-readable sizes.
- Supports `-e/--exclude` glob patterns and `--exclude-defaults`.
- Publishes typed resources for filtering and pipelines.

## Where it does not apply

- The path must be a directory.
- Symbolic links are not followed.
- `where` filters the resulting entries; it does not change traversal or cause a separate search.
