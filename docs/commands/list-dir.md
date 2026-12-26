# list dir

List directories below a root directory. See [list](list.md) for shared traversal, exclusion and output behavior.

## Syntax

```bash
bro list dir [PATH]
```

## Examples

```bash
bro list dir
bro list dir ./packages/
bro list dir . -r
bro list dir . -r where name starts-with test
```

## Where it applies

- Lists directory resources only.
- Defaults to the current working directory.
- `-r/--recursive` includes nested directories.
- Can be followed by `where` and pipeline actions.

## Where it does not apply

- The root path must be a directory.
- Files are not emitted as result resources.
- Symbolic links are skipped.
