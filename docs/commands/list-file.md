# list file

List files below a directory. See [list](list.md) for shared traversal, exclusion and output behavior.

## Syntax

```bash
bro list file [PATH]
```

## Examples

```bash
bro list file
bro list file ./src/
bro list file ./src/ -r
bro list file . -r where extension = rs
```

## Where it applies

- Lists regular files only.
- Defaults to the current working directory.
- `-r/--recursive` includes files in nested directories.
- Directory entries may be displayed as tree branches to show nested files.
- Can be followed by `where` and pipeline actions.

## Where it does not apply

- The root path must be a directory.
- It does not list directories as result resources.
- Symbolic links are skipped.
