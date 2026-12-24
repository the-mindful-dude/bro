# CLI Reference

This document describes bro's command syntax and current behavior for file creation, file copying, directory copying, and the existing delete command.

## Command structure

```text
bro [global-options] <command> [resource] [arguments] [options]
```

The resource word is optional for `create` and `copy`. Without it, bro uses the path or source metadata to determine whether it is working with a file or a directory. Supplying `file` or `dir` makes the type explicit and strict.

```bash
bro create main.ts packages/
bro create file main.ts
bro create dir packages/
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro copy file main.ts README.md --to backup/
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
bro copy src/ backup/ --cwd ./workspace
```

## Create

Create one or more files or directories.

### Inferred resource type

```text
bro create <PATH>...
```

When the resource word is omitted, bro checks each path independently:

- An existing directory is treated as a directory.
- An existing file is treated as a file.
- A new path ending in `/` (or the platform's directory separator) is treated as a directory.
- Any other new path is treated as a file.

This lets one command create files and directories together:

```bash
bro create main.ts packages/
bro create Dockerfile src/commands/
bro create README.md LICENSE
```

A path without an extension is treated as a file unless it already exists as a directory or ends with a directory separator. Use an explicit resource word when that inference is not what you intend.

### Explicit resource type

Use `file` or `dir` when you want to require one resource type for every path.

```text
bro create file <PATH>...
bro create dir <PATH>...
```

```bash
bro create file main.ts Dockerfile
bro create dir packages src/commands
```

Explicit type is enforced. For example, `bro create file packages/` does not create a directory, and `bro create dir main.ts` creates a directory named `main.ts`. A conflicting existing resource causes that item to fail.

Behavior:

- One or more paths are required.
- Missing parent directories are created automatically.
- An existing regular file is not replaced unless `--force` is supplied.
- With `--force`, an existing regular file is truncated and replaced with an empty file.
- Existing directories and symbolic links are not replaced by file creation.
- An existing directory is left unchanged by directory creation.
- If one path fails, bro continues processing the remaining paths. The overall process exits with code `1` if any path fails.

### Create dry run

```bash
bro --dry-run create main.ts packages/
bro create dir src/modules --dry-run
```

A dry run reports planned operations without creating files or directories.

## Copy

Copy one or more files or directories.

### Copy one source

```text
bro copy <SOURCE> <DESTINATION>
```

The source type is determined from the filesystem. The destination is interpreted as follows:

- If the destination already exists as a directory, the source is copied into it using its original name.
- If the destination ends with a directory separator, it is treated as a directory, even when it does not exist yet. The source is copied into a child with its original name.
- Otherwise, the destination is treated as the exact path for the copied resource.

Examples:

```bash
bro copy main.ts backup.ts
bro copy main.ts backup/
bro copy src/ resource/
bro copy src packages
```

The first example copies a file to the exact path `backup.ts`. The second copies it to `backup/main.ts`. The third copies the directory contents to `resource/src/`. The last copies the directory to the exact path `packages`.

### Copy multiple sources

```text
bro copy <SOURCE>... --to <DESTINATION>
```

```bash
bro copy main.ts README.md --to backup/
bro copy src/ packages/ -t project/
```

When `--to` or `-t` is present, every positional path is a source. When more than one source is provided, the destination must be a directory or a new directory path. bro copies each source into that destination using its original name. Sources can be files, directories, or a mixture of both.

The destination option removes ambiguity between the final source path and the destination. Multiple sources are not accepted without an explicit `--to` or `-t`.

### Explicit resource type

The `file` and `dir` forms remain available when every source must be a specific type:

```bash
bro copy file main.ts README.md --to backup/
bro copy dir src --to backup/
```

`bro copy file` rejects directory sources. `bro copy dir` rejects file sources. The inferred form accepts either type and determines each source independently.

### Copy behavior and partial failures

Directory copying includes nested contents.

- Directory copies are rejected when the destination is the source directory or one of its descendants.
- Conflicting destination files are not overwritten unless `--force` is supplied.
- Existing symbolic-link destinations are rejected.
- Directory copying is recursive by definition. It does not require `--recursive`.

Every source is processed independently. If one source fails, bro continues with the remaining sources and records the failure. Successful copies are not rolled back.

The command exits with code `0` when all requested copies succeed, or code `1` when one or more copies fail.

### Copy progress

bro uses the copy library's byte-progress callbacks. A progress bar is displayed when the reported workload reaches approximately 4 MiB. Small copies do not display a progress bar.

### Copy dry run

```bash
bro --dry-run copy main.ts backup/
bro copy src/ packages/ -t project/ --dry-run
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
        "resource_type": "file",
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

Copy data contains a summary and one result per source. Its item statuses are `copied`, `planned`, or `failed`. Each copy item includes the source, inferred or explicit resource type, destination when resolved, bytes copied when available, and an error when the operation failed. The summary resource type is `file`, `directory`, `mixed`, or `unknown`.

When processing multiple paths, successful and failed items are both included. The process exit code is non-zero if at least one item failed.

JSON mode suppresses terminal spinners and human-readable UI messages. Use the JSON envelope's `stdout` and `stderr` fields instead.

## Exit codes

- `0`: all requested operations completed, or a dry run was successfully prepared.
- `1`: the command failed or at least one requested path failed.
- Other codes may be used by the command-line parser for invalid arguments and help/version handling.
