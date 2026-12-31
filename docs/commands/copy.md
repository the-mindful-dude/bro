# copy

Copy one or more files or directories to a destination. Shorthand mode can infer and mix file and directory sources.

## Syntax

```bash
bro copy SOURCE DESTINATION
bro copy SOURCE... --to DESTINATION
bro copy file SOURCE... --to DESTINATION
bro copy dir SOURCE --to DESTINATION
```

## Examples

```bash
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro copy file main.ts README.md --to backup/
bro copy dir assets/ --to public/
bro list . -r where type = file and copy to backups/
```

## Where it applies

- One source can use positional source and destination.
- Multiple sources use `--to` or `-t`.
- Shorthand accepts files, directories, or a mixture.
- Existing directory destinations receive each source under its original name.
- `--force` permits replacement of compatible destinations.
- Pipeline `and copy to DESTINATION` consumes typed resources from the previous stage.

## Where it does not apply

- Multiple sources require a directory destination.
- A directory cannot overwrite a regular file, or vice versa.
- Symbolic-link destinations are rejected.
- It does not follow symbolic links as ordinary source files/directories.
- `where` is not a copy flag; put it after a resource-producing command or stage.

## Batch safety

bro validates every source, inferred resource type, resolved destination, and destination conflict before starting a multi-source copy. If any source is missing, a type is incompatible, two sources map to the same destination name, or a file destination conflicts without `--force`, the batch is rejected before any item is copied.

Directory-to-directory copies may merge into an existing directory. File replacement requires `--force`. A batch with two files named `shared.txt` from different source directories is rejected rather than allowing the later item to overwrite the earlier one.

A preflight check prevents known conflicts from causing partial batches; it cannot prevent filesystem changes made concurrently by another process after preflight.


## Transactional destination updates

Copies are built in a temporary sibling path on the destination filesystem. A file destination is replaced only after its staged file is complete. Directory copies build a complete staged tree first, including existing destination contents, then swap that tree into place. This preserves the existing merge behavior: unrelated destination files remain, and source files replace conflicts only when `--force` is supplied.

If staging or merging fails, the live destination is left unchanged and bro removes the incomplete staging tree. If the final rename fails, bro attempts to restore the previous destination from its temporary backup. If automatic restoration or backup cleanup also fails, the error names the backup path and explains what to inspect.

Directory staging temporarily needs space for both the existing destination tree and the staged replacement. Keep sufficient free space available for large directory merges. Temporary `.bro-copy-stage-*` or `.bro-copy-backup-*` paths can remain if the process is forcibly terminated; inspect their contents before removing them. The rename-based commit is local-filesystem atomic where the filesystem provides atomic same-filesystem renames, but it is not a crash-durable transaction against power loss or concurrent external filesystem changes.
