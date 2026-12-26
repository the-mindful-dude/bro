# restore

Restore a resource previously moved by the default `bro delete` operation.

## Syntax

```bash
bro restore RECOVERY_PATH [DESTINATION]
```

## Examples

```bash
bro restore "$RECOVERY_PATH"
bro restore "$RECOVERY_DIRECTORY"
bro restore "$RECOVERY_PATH" ./archive/restored-item
bro restore "$RECOVERY_PATH" --dry-run
```

For current recovery entries, omitting `DESTINATION` restores the resource to its original sibling path. The original basename is encoded in the recovery filename, so this works for files, directories and symbolic links. Supply an explicit destination to choose a different path. The destination parent must already exist, and the destination itself must not exist.

Older recovery entries created before original basenames were encoded do not contain enough information to infer their original path. Their timestamp is still available for age-based retention purge. For restore, provide `DESTINATION` explicitly.

## Behavior and safety

- Only paths whose final component starts with `.bro-trash-` are accepted as recovery sources.
- Restore uses a filesystem rename, preserving directory trees and symbolic links without copying their contents.
- bro never overwrites an existing destination.
- Recovery entries are excluded from ordinary `find` and `list` discovery.
- Restoring to the original sibling path stays on the same filesystem.
- `--dry-run` reports the planned destination without moving anything.
- Successful restores publish typed filesystem output.

## Where it does not apply

- It cannot restore resources permanently deleted with `bro delete --permanent`.
- It does not restore arbitrary paths that were not created by bro's quarantine deletion.
- It does not merge into or overwrite an existing destination.
