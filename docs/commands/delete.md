# delete

Remove files or directories from their original location. By default, bro moves each resource to a hidden sibling recovery path instead of destroying it.

## Syntax

```bash
bro delete PATH...
bro delete --permanent PATH...
bro delete file PATH...
bro delete dir PATH... --recursive
```

Use `--permanent` before the optional resource subcommand to bypass recovery and destroy resources. It cannot be undone.

## Examples

```bash
bro delete old-notes.txt
bro delete file old-a.txt old-b.txt
bro delete dir cache/ --recursive
bro delete --permanent file generated.tmp
bro list . -r where name ends-with .tmp and delete
```

## Recovery behavior

A normal delete renames each resource to a unique hidden sibling path named `.bro-trash-*`. This is a same-filesystem rename, so the complete file, directory tree, or symbolic link is retained without copying its contents. The command report and JSON data include the exact `recovery_path`.

Restore a resource with the restore command, using the reported path:

```bash
bro restore "$RECOVERY_PATH" old-notes.txt
```

Choose a destination that does not already exist. For a recovery directory, the same command restores its entire tree. Do not remove a `.bro-trash-*` path until you are certain it is no longer needed. bro excludes these reserved recovery entries from ordinary `find` and `list` discovery; they can still be addressed directly by their reported path. A recovery path cannot be deleted normally again; use `--permanent` to explicitly destroy it.

## Batch safety

bro validates every input before changing any of them. Missing paths, type mismatches, duplicate paths, overlapping directory/file targets, attempts to delete the current working directory or one of its parents, and non-empty directories without `--recursive` reject the whole batch before the first resource is moved.

After preflight, each resource is moved independently. If an external process changes the filesystem between preflight and the rename, a later item can still fail after earlier items have been moved; their recovery paths are included in the report.

## Where it applies

- Accepts multiple paths and infers type in shorthand mode.
- Explicit `file` and `dir` forms enforce resource type.
- Empty directories can be removed without recursion; non-empty directories require `--recursive`.
- Symbolic links are moved as links, not followed.
- Pipeline `and delete [file|dir]` uses recoverable deletion too.

## Where it does not apply

- `--permanent` deletion has no recovery path.
- A non-empty directory is not accepted without `--recursive`.
- Deletion does not follow symbolic links to their targets.


## Recovery lifecycle

Each recovery name now includes the original basename after its unique process/time/sequence prefix. This allows recovery listings to show the original name without sidecar metadata that could become detached from the quarantined resource. Older recovery entries remain restorable and purgeable, but their original name is not available from the filename.

Use `bro recover list [DIR]` to inspect entries recursively, including resource type, approximate size, age and original basename when available. Use `bro recover purge [DIR] --older-than 30d --yes` to permanently remove entries older than the selected age. Use `--all --yes` to purge every recovery entry under the selected directory. Purge supports `--dry-run`; it never runs implicitly during delete or startup.
