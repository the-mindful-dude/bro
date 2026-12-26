# restore

Restore a resource previously moved by the default `bro delete` operation. A restore moves the resource out of its hidden `.bro-trash-*` recovery path and back to a destination that must not already exist.

## Syntax

```bash
bro restore RECOVERY_PATH DESTINATION
```

## Examples

```bash
bro restore "$RECOVERY_PATH" old-notes.txt
bro restore "$RECOVERY_DIRECTORY" cache/
bro restore .bro-trash-123-456-0 ./src/recovered-file.rs
bro restore "$RECOVERY_PATH" ./archive/restored-item
bro restore "$RECOVERY_PATH" old-notes.txt --dry-run
```

Use the exact recovery path reported by `bro delete` or in its JSON `items[].recovery_path` field. The destination parent directory must already exist, and the destination itself must not exist. Restoring to the original path is the usual operation.

## Behavior and safety

- Only paths whose final component starts with `.bro-trash-` are accepted as recovery sources.
- Restore uses a filesystem rename, so the complete directory tree and symbolic links are preserved without copying their contents.
- The destination must not exist. bro never overwrites an existing destination during restore.
- Recovery entries are excluded from ordinary `find` and `list` discovery and cannot be quarantined again with normal delete.
- The recovery path and destination must be on the same filesystem for the rename to succeed. A recovery path created by delete is a sibling of the original, so restoring to the original location meets this requirement.
- `--dry-run` reports the planned destination without moving anything.
- Successful restores publish the restored destination as typed filesystem output for JSON consumers.

## Where it does not apply

- It does not restore resources permanently deleted with `bro delete --permanent`.
- It does not restore arbitrary paths that were not created by bro's quarantine deletion.
- It does not merge into or overwrite an existing destination.
