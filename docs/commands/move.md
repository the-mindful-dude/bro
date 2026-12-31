# move

Move files or directories. The source and destination grammar follows [copy](copy.md), including shorthand inference and multi-source `--to`.

## Syntax

```bash
bro move SOURCE DESTINATION
bro move SOURCE... --to DESTINATION
bro move file SOURCE... --to DESTINATION
bro move dir SOURCE --to DESTINATION
```

## Examples

```bash
bro move src/ resource/
bro move src/ packages/ -t project/
bro move file main.ts README.md --to backup/
bro move dir old-assets/ --to assets/
bro move file main.ts --to archive/main.ts --force
```

## Where it applies

- Shorthand mode can move files, directories, or mixed sources.
- Multiple sources require a directory destination.
- `--force` permits compatible destination replacement.
- Pipeline `and move to DESTINATION` consumes resources from the preceding stage.

## Where it does not apply

- Moves use filesystem rename semantics.
- A move across filesystem boundaries may fail; bro does not silently emulate it with copy-and-delete.
- Multiple sources cannot target one exact file path.
- Symbolic-link destinations are rejected.

## Batch safety

bro validates all sources and resolved destinations before moving the first item. Known conflicts, missing sources, incompatible types, duplicate destination names, and attempts to target another source in the same batch reject the whole batch without moving any source.

With `--force`, an existing compatible destination is first renamed to a temporary sibling backup. bro then renames the source into place. If that move fails, bro attempts to restore the previous destination before returning the error. This is especially important for cross-filesystem rename failures: the old destination is not deliberately deleted before the move is attempted.

A successful replacement removes the temporary backup. If the process is forcibly terminated between staging and completion, a hidden `.bro-backup-*` sibling may remain; inspect it before removing it. Batch preflight cannot prevent filesystem changes made concurrently by another process after validation.
