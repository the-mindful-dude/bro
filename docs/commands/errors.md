# Errors and recovery

bro keeps the original error and adds a `help:` suggestion when it recognizes a common cause. Suggestions are advisory: bro does not automatically retry, change permissions, overwrite data, or delete a source to make an error disappear.

## Missing source or parent path

Check the path spelling and the directory from which relative paths are resolved. Use `--cwd DIR` to select another base directory.

```bash
bro list ./src/
bro create dir ./build/output/
bro create file ./build/output/report.txt
```

If a path is expected to exist already, inspect its parent rather than creating a replacement blindly.

## Permission denied

Check read/write/execute permissions for the source, destination, and parent directories. Prefer a destination owned by the current user. Do not use elevated privileges unless the operation is trusted and genuinely requires them.

## Destination already exists

Choose a new destination or pass `--force` only when replacing a compatible existing resource is intended.

```bash
bro copy report.txt backup/report.txt
bro copy report.txt backup/report.txt --force
bro copy report.txt backup/report.txt --dry-run
```

The dry run previews the requested operation. It does not guarantee that permissions or filesystem state will remain unchanged before a later real execution.

## Multiple sources need a directory destination

```bash
bro copy a.txt b.txt --to backup/
bro move a.txt b.txt -t archive/
```

A multi-source operation preserves each source's basename under the destination directory. It cannot map several sources onto one exact file path.

## Cross-filesystem move

A rename can fail when source and destination are on different filesystem mounts. bro does not silently switch to copy-and-delete.

```bash
bro copy data/ /mnt/archive/data/
bro list /mnt/archive/data/ -r
bro delete data/ --recursive
```

Verify the copy before deleting the original. If the copy reports any failures, keep the source and resolve those failures first.

## Symbolic-link destination

bro rejects symbolic-link destinations to avoid unexpectedly writing through a link. Resolve the intended target path yourself and pass that real path, or choose a new destination.

## Copying or moving a directory into itself

Choose a destination outside the source directory. For example, copy `src/` to `backup/src/`, not to `src/backup/`.

## Pipeline and filter syntax

Use the documented order for stages and predicates:

```bash
bro list . -r where type = file and extension = rs
bro list . where '(' type = file or name contains README ')' and copy to backup/
```

The `and` before a predicate joins conditions inside `where`. An `and` followed by an action keyword such as `copy`, `move`, `delete`, `create`, `write`, `take`, `skip`, `reverse`, or `sort` starts a pipeline stage. Quote parentheses as separate arguments so the shell passes them to bro.

## JSON output

When `--json` is enabled, recovery guidance is included in error message text and item-level error details. Consumers should display the full message rather than discarding lines after the original operating-system error.
