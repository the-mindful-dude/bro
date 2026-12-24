# CLI Reference

This document describes bro's command syntax and current behavior for file creation, file copying, directory copying, and the existing delete command.

## Command structure

```text
bro [global-options] <command> [resource] [arguments] [options]
```

Commands use an action followed by a resource type. Paths and command-specific options follow that structure.

```bash
bro create file src/main.rs
bro create dir src/commands
bro copy file main.rs README.md --to backup/
bro copy dir src --to backup/
bro delete file old-notes.txt
```

## Global options

Global options can be supplied before or after the command.

- `-f, --force`: allow supported operations to replace existing files. For create, this replaces an existing regular file with an empty file. For copy, it permits overwriting conflicting destination files.
- `-r, --recursive`: enable recursive behavior for commands that use it. Directory deletion requires this option when the directory is not empty.
- `-v, --verbose`: show additional diagnostic information.
- `-q, --quiet`: suppress routine human-readable messages. Errors remain visible.
- `-y, --yes`: automatically confirm prompts in commands that use confirmation prompts.
- `--json`: emit the shared JSON response envelope. Structured JSON output is currently supported by `create` and `copy`.
- `--dry-run`: report what a supported operation would do without changing the filesystem.
- `--cwd <DIR>`: resolve relative paths from the supplied directory without changing the parent shell's working directory.
- `--config <FILE>`: select a configuration file path.
- `-h, --help`: display help.
- `-V, --version`: display the application version.

`--verbose` and `--quiet` cannot be used together. The `--force` and `--recursive` options are global so their meaning can be shared by commands that support them. A global option does not automatically change the behavior of commands where it is not relevant.

### Working directory

Relative paths are resolved against `--cwd` when supplied. Otherwise, bro uses the process working directory. Absolute paths are used as provided.

```bash
bro --cwd ./workspace create file src/main.rs
bro copy file src/main.rs --to backup/ --cwd ./workspace
```

## Create

Create one or more files or directories.

### Create files

```text
bro create file <PATH>...
```

```bash
bro create file main.ts
bro create file src/main.rs src/lib.rs README.md
```

Behavior:

- One or more file paths are required.
- Missing parent directories are created automatically.
- An existing regular file is not replaced unless `--force` is supplied.
- With `--force`, an existing regular file is truncated and replaced with an empty file.
- Existing directories and symbolic links are not replaced by file creation.
- If one path fails, bro continues processing the remaining paths. The overall process exits with code `1` if any path fails.

### Create directories

```text
bro create dir <PATH>...
```

```bash
bro create dir projects
bro create dir src/commands src/services tests
```

Behavior:

- One or more directory paths are required.
- Missing parent directories are created automatically.
- An existing directory is left unchanged.
- A path that already exists as a non-directory causes that item to fail.
- bro continues processing the remaining paths after an individual failure.

There is no automatic file-versus-directory inference. The resource is explicit in the command, so a path without an extension can still be created as a file:

```bash
bro create file Dockerfile
bro create dir archive
```

### Create dry run

```bash
bro --dry-run create file src/main.rs README.md
bro create dir src/modules --dry-run
```

A dry run reports planned operations without creating files or directories.

## Copy

Copy files or directories to an explicit destination.

### Copy one file

```text
bro copy file <SOURCE> --to <DESTINATION>
```

```bash
bro copy file main.ts --to backup.ts
bro copy file main.ts --to backup/
```

For a single source file:

- If the destination already exists as a directory, the source file is copied into it using its original filename.
- If the destination ends with a directory separator, it is treated as a directory, even when it does not exist yet.
- Otherwise, the destination is treated as the new file path.
- Missing parent directories are created automatically.

For example, `--to backup/` copies `main.ts` to `backup/main.ts`, while `--to backup.ts` copies it to a file named `backup.ts`.

### Copy multiple files

```text
bro copy file <SOURCE>... --to <DESTINATION>
```

```bash
bro copy file main.ts lib.ts README.md --to backup/
bro copy file src/main.rs src/lib.rs --to ./archive
```

When more than one source is provided, `--to` or `-t` is required and always represents a destination directory. The directory is created when it does not exist. Each source is copied into it using the source filename.

The explicit destination option prevents the parser from confusing the last source path with the destination.

### Copy a directory

```text
bro copy dir <SOURCE> --to <DESTINATION>
```

```bash
bro copy dir src --to backup/
bro copy dir projects --to archive/projects
```

Directory copying includes nested contents.

- If the destination already exists as a directory, or ends with a directory separator, bro creates a child directory using the source directory's name.
- Otherwise, the destination is treated as the new path for the copied directory.
- The contents are copied into that target directory.
- bro rejects copying a directory into itself or one of its descendants.
- Conflicting files are not overwritten unless `--force` is supplied.

Directory copying is recursive by definition. It does not require `--recursive`.

### Copy behavior and partial failures

Every source is processed independently. If one source fails, bro continues with the remaining sources and records the failure. Successful copies are not rolled back.

The command exits with code `0` when all requested copies succeed, or code `1` when one or more copies fail.

### Copy progress

bro uses the copy library's byte-progress callbacks. A progress bar is displayed when the reported workload reaches approximately 4 MiB. Small copies do not display a progress bar.

### Copy dry run

```bash
bro --dry-run copy file main.ts README.md --to backup/
bro copy dir src --to backup/ --dry-run
```

A dry run validates the source and reports the planned destination without creating or modifying filesystem resources.

## Delete

The current delete command supports one path at a time.

```bash
bro delete file main.ts
bro delete dir cache
bro delete dir cache --recursive
```

A non-empty directory requires `--recursive`. The recursive flag is the explicit authorization to remove the directory and its contents; `--yes` is not required.

The delete command does not currently support the shared JSON response format.

## JSON response format

Use `--json` with `create` and `copy` to receive one JSON object on standard output.

The response envelope is consistent across both commands:

```json
{
  "schema_version": 1,
  "exit_code": 0,
  "stdout": [
    "Copied main.ts to backup/main.ts"
  ],
  "stderr": [],
  "data": {
    "resource_type": "file",
    "total": 1,
    "succeeded": 1,
    "failed": 0,
    "items": [
      {
        "source": "main.ts",
        "destination": "backup/main.ts",
        "bytes_copied": 2048,
        "status": "copied",
        "error": null
      }
    ]
  },
  "metadata": {
    "command": "copy",
    "cwd": "/workspace",
    "started_at_unix_ms": 1798120000000,
    "finished_at_unix_ms": 1798120000015,
    "duration_ms": 15
  }
}
```

The envelope contains:

- `schema_version`: version of the response contract.
- `exit_code`: process exit code. Zero indicates success. One indicates an operation or command failure.
- `stdout`: informational and success messages.
- `stderr`: error messages.
- `data`: command-specific structured results.
- `metadata`: command name, resolved working directory, start time, finish time, and elapsed duration.

Timestamps use Unix time in milliseconds and are expressed in UTC. Duration is measured with a monotonic clock.

Create data contains a summary and one result per requested path. Its item statuses are `created`, `replaced`, `already_exists`, `planned`, or `failed`.

Copy data contains a summary and one result per source. Its item statuses are `copied`, `planned`, or `failed`. Each copy item includes the source, destination when resolved, bytes copied when available, and an error when the operation failed.

When processing multiple paths, successful and failed items are both included. The process exit code is non-zero if at least one item failed.

JSON mode suppresses terminal spinners and human-readable UI messages. Use the JSON envelope's `stdout` and `stderr` fields instead.

## Exit codes

- `0`: all requested operations completed, or a dry run was successfully prepared.
- `1`: the command failed or at least one requested path failed.
- Other codes may be used by the command-line parser for invalid arguments and help/version handling.
