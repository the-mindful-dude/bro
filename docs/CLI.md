# CLI Reference

This document describes the command syntax and behavior for creating, copying, moving, deleting, finding, listing, writing, and chaining filesystem operations.

## Command structure

```text
bro [global-options] <command> [resource] [arguments] [options]
```

The resource word is optional for operations that infer type from an existing path. For a new create path, a trailing directory separator means directory; otherwise means file. Supplying `file` or `dir` makes the type explicit and strict.

```bash
bro create main.ts packages/
bro create file main.ts
bro create dir packages/
bro copy src/ resource/
bro copy src/ packages/ -t project/
bro delete old-notes.txt
bro restore "$RECOVERY_PATH" old-notes.txt
bro delete --permanent file generated.tmp
bro delete dir cache/ --recursive
bro move src/ resource/
bro move file main.ts README.md --to backup/
bro find file README.md ./src/
bro find dir packages ./
bro find file rust --auto
bro list .
bro list file
bro list dir .
bro list dir . -r
bro list file ./src -r --verbose
bro list dir . -r -e node_modules -e docs
bro find file hello . --exclude-defaults
bro find dir packages/ ~/Desktop/projects/ and copy to new-packages/
bro find dir docs/ . and create file README.md and write file "Hello" --force
bro list . where type = file and copy to file-backups/
bro list . -r where modified > 7d and extension = rs
bro find file . ./src/ where size >= 10KiB or name contains README
bro find file . ./src/ where name ends-with .rs and copy to rust-backups/
bro list . -r where path contains /docs/ and name contains README
```


## Command pipelines

A `where` clause can follow the initial resource-producing command directly. It filters only the typed resources returned by that command or the preceding pipeline stage. It does not perform a new search. The initial command is commonly `list` or `find`; commands such as `create` can also be a pipeline source when they publish typed resources.

Inside `where`, use `and` and `or` as SQL-style boolean connectors. `and` binds more tightly than `or`, so `A and B or C` means `(A AND B) OR C`. Parentheses override the default precedence and can be nested. Because parentheses are shell metacharacters, pass them as quoted standalone arguments (or escape them for your shell). For example, `where '(' type = file or name contains README ')' and extension = rs` means `(type = file OR name contains README) AND extension = rs`. A pipeline action starts a new stage when `and` is followed by an action keyword such as `copy`, `move`, `delete`, `create`, `write`, `take`, `skip`, `reverse`, or `sort`. For example, `where type = file and extension = rs and copy to backup/` filters first, then copies the selected files. Each action stage receives the previous stage's structured resource results, not its terminal text.

```bash
bro find dir packages/ ~/Desktop/projects/ and copy to new-packages/
bro find dir docs/ . and create file README.md and write file "Hello" --force
```

Pipeline stages currently support:

- `where type = file|dir`: restrict the result to files or directories.
- `where name OPERATOR VALUE`: match the final path component. Operators are `=`, `contains`, `starts-with`, and `ends-with`.
- `where location OPERATOR VALUE`: match the opaque resource location without interpreting it as a filesystem path. `path` remains an alias for compatibility.
- `where attribute.KEY OPERATOR VALUE`: match provider-defined string attributes, for example `where attribute.status = running`.
- `where extension = EXT`: match a file extension, with or without the leading dot.
- `where size COMPARISON SIZE`: compare file sizes. Comparisons are `=`, `>`, `>=`, `<`, and `<=`. Units are B, KB, MB, GB, KiB, MiB, and GiB. Directories do not match a size predicate.
- `where modified COMPARISON AGE`: compare a resource's last-modified timestamp with a relative cutoff. Ages use `s` (seconds), `m` (minutes), `h` (hours), `d` (days), or `w` (weeks), for example `7d` or `24h`. `modified > 7d` selects resources modified within the last seven days; `modified < 7d` selects resources older than seven days. The comparison is against the current time when the filter runs.
- Combine conditions with `and` and `or`. As in SQL, `and` has higher precedence than `or`; matching is case-sensitive. For example, `type = file and extension = rs or name contains README` means `(type = file AND extension = rs) OR (name contains README)`. Parentheses group expressions and may be nested. Quote them as separate shell arguments: `where '(' type = file or name contains README ')' and extension = rs`.
- Extension predicates only match files, even if a directory name ends in the requested extension.

- `take COUNT`: keep only the first COUNT resources in the current result order. Zero selects no resources.
- `skip COUNT`: discard the first COUNT resources and pass the remainder onward. Counts must be non-negative integers.
- `reverse`: reverse the current resource order. This affects later stages such as multi-source copy and move.
- `sort name [asc|desc]` or `sort path [asc|desc]`: sort resources by their final path component or full resolved path. The default direction is ascending; matching is case-sensitive.
- `copy to DESTINATION` and `move to DESTINATION`: consume file or directory paths.
- `delete`, `delete file`, or `delete dir`: consume paths, optionally enforcing a resource type.
- `create file NAME` or `create dir NAME`: create a child with that name inside each input directory. NAME must be a single path component.
- `write file CONTENT`: write UTF-8 content to each input file. Existing files require `--force`.

Selection stages preserve resource identity, provider, kind, location, and attributes while operating on the ordered typed result sequence. The language engine supports provider-neutral predicates for kind, name, opaque location, and provider-defined string attributes. The built-in filesystem provider additionally supplies extension, size, and modified-age metadata. It filters the resources emitted by the command immediately before it; it does not independently search the filesystem. Therefore, use it after a resource-producing command such as `list` or `find`. Boolean `and` binds more tightly than `or`. `take`, `skip`, and `reverse` do not mutate the filesystem; they only change which resources, and in what order, are passed to the next stage.

A pipeline runs left to right. All stage syntax is validated before execution. Where the initial command and preceding stages expose statically known resource types, bro validates the complete type chain before the first command runs. Any remaining dynamic type compatibility is checked before the affected stage performs work. If a stage reports any failure, later stages are not run. Earlier successful items are not rolled back, so a failed multi-item stage can leave its successful changes in place. If a stage receives no resources, later stages are skipped without making changes. In `--dry-run` mode, planned resources are passed through the same typed contract, allowing later stages to be validated and previewed without creating intermediate files or directories. Global options may appear anywhere in the pipeline and apply to the entire pipeline. Within a `where` clause, `and` and `or` are boolean connectors. Outside a `where` clause, `and` followed by a pipeline action starts the next stage. The word `where` is reserved to start a filter clause; use an explicit path such as `./where` for a path with that name.

Pipeline JSON output uses the standard response envelope. Its `data.stages` array contains each stage's status, command-specific data, and typed output. `data.result` contains the last executed stage's command-specific data.

## Per-command reference

Every top-level command and nested command has its own page under [docs/commands](commands/README.md). Those pages document syntax, examples, supported inputs, restrictions, and whether the command can be used as a pipeline source or action.

## Command output contract

Commands publish a versioned, provider-neutral output alongside their command-specific data. The JSON response exposes it in the top-level `output` field. The output schema is independent from the outer response envelope and command-specific data.

Version 2 uses an `items` array. Each item has an opaque `id`, an extensible `kind`, an optional opaque `location`, and provider-defined structured `attributes`. The contract does not require a local path or assume that every resource is a file or directory.

```json
{
  "schema_version": 2,
  "items": [
    {
      "id": "users/42",
      "kind": "database_row",
      "location": "db://users/42",
      "attributes": { "table": "users", "primary_key": 42 }
    },
    {
      "id": "job-17",
      "kind": "background_job",
      "attributes": { "state": "running" }
    }
  ]
}
```

Built-in filesystem commands publish the same generic item shape. They place an absolute adapter path in the provider-defined `filesystem_path` attribute so filesystem stages can act on those resources. Version 1 filesystem output remains readable and is normalized into version 2 descriptors when decoded; new producers should emit version 2 and `items` only.

The pipeline consumes `items` as its canonical resource sequence. Selection and ordering stages such as `where`, `take`, `skip`, `reverse`, and `sort` operate on provider-neutral descriptors. Filesystem mutation stages such as `copy`, `move`, `delete`, `create`, and `write` require a filesystem adapter path and return an actionable error when a resource has no filesystem location. Unknown resource kinds are preserved rather than coerced to files or directories.

Find and list publish discovered resources. Create publishes successfully created, replaced, already-existing, or planned resources. Copy and move publish successful or planned destination resources. Write publishes successful or planned file targets. Delete publishes an empty resource set because the deleted resources no longer exist.

Unknown output schema versions are rejected rather than guessed. The existing command-specific `data` field and outer response schema remain available for compatibility.

## Language and execution architecture

The command language parser lives in `src/language/`. It tokenizes pipeline boundaries, parses stages and `where` expressions, and performs resource-kind inference without invoking command managers. Pipeline execution lives in `src/cli/execution.rs`, where parsed stages are validated and dispatched through filesystem adapters. `src/cli/command.rs` is the Clap and process entry point that assembles application context and coordinates the two layers.

## Shell completion

Generate shell integration with **bro completions bash|zsh|fish|powershell**, then add the output to the shell's startup configuration. Tab completion covers commands, nested selectors, flags, filesystem paths, **where** fields and operators, and pipeline stages. Fuzzy matching also suggests a likely command for a small typo, such as **bro copu<TAB>** suggesting **copy**. See the [shell completion guide](commands/completions.md) for installation steps.

## Global options

- `-f, --force`: replace conflicting destinations for copy and move; for create, replace an existing regular file with an empty file; for write, replace existing file content.
- `-r, --recursive`: remove non-empty directories during delete; include nested directories when listing.
- `-v, --verbose`: show additional diagnostics. For `list`, show direct-child file/directory counts for each directory and human-readable sizes.
- `-q, --quiet`: suppress routine human-readable messages. Errors remain visible.
- `-e, --exclude <PATTERN>`: exclude a file or directory by basename or root-relative path. Supports `*` (within one path segment), `?` (one character), and `**` (across directories). Repeat the option for multiple patterns.
- `--exclude-defaults`: exclude common generated or dependency directories such as `node_modules`, `target`, `obj`, `bin`, `dist`, `.git`, and caches. Applies to both `find` and `list`.
- `-y, --yes`: reserved for commands that require confirmation; current filesystem commands do not prompt.
- `--json`: emit the shared JSON response envelope for all implemented commands.
- `--dry-run`: report planned operations without changing the filesystem.
- `--cwd <DIR>`: resolve relative paths from this directory.
- `--config <FILE>`: select a configuration file path instead of the global configuration file.
## Global configuration and named values

bro stores user-wide settings in `$XDG_CONFIG_HOME/bro/config.json`, or `~/.config/bro/config.json` when `XDG_CONFIG_HOME` is not set. On Windows it uses `%APPDATA%/bro/config.json`. Set `BRO_CONFIG` or pass `--config <FILE>` to select another file.

```bash
bro config set recursive true
bro config set force false
bro config set excludes '["node_modules", "target"]'
bro config get recursive
bro config list
bro config unset force

bro env set API_ENDPOINT "https://example.test"
bro env set RETRY_LIMIT 5
bro env set FEATURE_ENABLED true
bro env set LABEL '"123"'
bro env get RETRY_LIMIT
bro env list
bro env unset API_ENDPOINT
```

Values are parsed as JSON when valid, otherwise stored as strings. This supports booleans, numbers, null, arrays, objects, and strings. To store a numeric-looking string, pass a JSON-quoted value such as `'"123"'`. Dotted keys are supported by `config set`.

The global settings `verbose`, `quiet`, `force`, `recursive`, `yes`, `exclude_defaults`, and `excludes` provide defaults for the corresponding command options. Explicit command-line flags take precedence. `bro env set` stores persistent bro-managed named values in the same file; they are exposed through `AppContext.env_value(name)` and are not exported into the parent shell process.

- `-h, --help`: display help.
- `-V, --version`: display the application version.

`--verbose` and `--quiet` cannot be used together. Relative paths resolve against `--cwd`, or the process working directory when it is omitted.

## Create

```text
bro create <PATH>...
bro create file <PATH>...
bro create dir <PATH>...
```

Shorthand paths are inferred independently, so files and directories can be created together. Existing regular files are not replaced unless `--force` is supplied. Missing parent directories are created automatically. Explicit type forms reject conflicting existing resource types.

## Copy

```text
bro copy <SOURCE> <DESTINATION>
bro copy <SOURCE>... --to <DESTINATION>
bro copy file <SOURCE>... --to <DESTINATION>
bro copy dir <SOURCE> --to <DESTINATION>
```

An existing directory or destination ending in a directory separator receives the source under its original name. Otherwise, a single source is copied to the exact destination path. A multi-source destination must be a directory. File and directory sources may be mixed in shorthand mode. Use `--force` to overwrite compatible existing destinations.

## Move

Move follows the same source and destination grammar as copy. Moves use the filesystem rename operation. A move across filesystem boundaries may fail; bro reports that failure rather than silently switching to copy-and-delete semantics.

## Delete

```text
bro delete <PATH>...
bro delete file <PATH>...
bro delete dir <PATH>...
```

Shorthand mode inspects each existing path. Explicit forms enforce the requested type. Deleting a non-empty directory requires `--recursive`; empty directories can be deleted without it. Symbolic links are removed as links rather than followed.

## Find

Find searches recursively from the supplied directory. If no directory is supplied, it searches from the configured working directory.

```text
bro find <QUERY> [SEARCH_FROM]
bro find file [QUERY] [SEARCH_FROM] [--auto]
bro find dir [QUERY] [SEARCH_FROM] [--auto]
```

Omitting the query from a typed form lists every resource of that type. Without a resource type, find requires a query and searches both files and directories. File searches match file names and file contents. Directory searches match directory names only. By default, matching is case-sensitive. Use `--auto` for case-insensitive matching. Symbolic links are not followed. Use `-e` repeatedly or `--exclude-defaults` to skip unwanted paths. Matches are printed as they are found in small batches.

## List

```text
bro list [PATH]
bro list file [PATH]
bro list dir [PATH]
```

The shorthand form lists both files and directories. All forms default to the current working directory when the path is omitted. Without `-r`, only direct children are listed. Add `-r` or `--recursive` to include nested directories. File listings show files, with directories rendered as tree branches when needed to show nested files. Directory listings show directories only. Output is sorted, uses compact tree indentation, and renders file names in light blue.

Use `--verbose` to show the direct file and directory counts for the root and every displayed directory. Counts include only immediate children, not descendants. Verbose output also shows the size of each file and the recursive aggregate size of each directory.

List and find share `-e, --exclude` and `--exclude-defaults`. Exclusions support shell-style glob patterns: `*.log` matches log files by name, `src/**/*.generated.ts` matches generated TypeScript files below `src`, and `**/cache/**` matches cache trees (including the cache directory itself). `*` and `?` do not cross path separators; `**` does. Path patterns can match at any directory boundary. The default exclusion set skips common generated/dependency directories, including `node_modules`, `target`, `obj`, `bin`, `dist`, and cache folders.

Traversal uses a live spinner and emits results incrementally in batches. `--json` suppresses the interactive display and emits the final structured response instead.

## Write

```text
bro write <PATH>... --content <TEXT>
```

Write UTF-8 text to one or more files. New files are created, but parent directories must already exist. Existing files are never truncated unless `--force` is supplied. Symbolic links and non-regular filesystem entries are rejected. `--dry-run` reports the planned writes without changing files.

## Results and exit codes

All implemented commands return the same JSON envelope when `--json` is used. The `data` field contains structured results, totals, paths, sizes, and errors where relevant. A command continues processing remaining paths after an item fails.

Exit code `0` means all requested items succeeded or were planned. Exit code `1` means one or more items failed or the command could not run. Clap handles invalid syntax and help output before command execution.

## Development scripts

- `scripts/install-dev.sh` builds the current checkout and links it from `~/.local/bin`.
- `scripts/uninstall-dev.sh` removes only the development link and binary owned by the current checkout.
- `scripts/script.sh` runs compilation checks, Clippy, and tests locally.


## Error messages and recovery guidance

Errors include a short `help:` line when bro can identify a likely cause and a safe next step. The original failure remains visible; the guidance does not silently retry, change permissions, overwrite data, or remove resources.

Common recovery patterns:

- **Missing path:** verify the path relative to the active working directory, inspect its parent with `bro list <PARENT>`, or create the missing resource with `bro create file <PATH>` / `bro create dir <PATH>`. Use `--cwd <DIR>` when relative paths should resolve elsewhere.
- **Permission denied:** check permissions on the source, destination, and parent directories. Prefer a destination you can write to rather than immediately running with elevated privileges.
- **Destination conflict:** choose another destination, or use `--force` only when replacing the existing compatible resource is intentional. Use `--dry-run` to review the plan first.
- **Multiple sources:** provide a directory destination with `--to` / `-t`, for example `bro copy a.txt b.txt --to backup/`.
- **Cross-filesystem move:** use `bro copy SOURCE DESTINATION`, verify the copied result, then use `bro delete SOURCE`. bro does not automatically delete the source after a failed rename.
- **Pipeline or `where` syntax:** check the stage order and predicate grammar. Parentheses must be quoted as standalone shell arguments.

Guidance is best-effort and depends on the error category bro can identify. It is not a substitute for checking the exact paths and intended effects. Item-level copy, move, and list traversal errors include the same guidance in their error details and JSON data.


## Deletion safety and recovery

Normal `bro delete` operations move resources to a hidden sibling path named `.bro-trash-*` instead of immediately destroying their contents. The exact recovery path is included in command data and JSON output. Recovery entries are hidden from normal `find` and `list` discovery and cannot be deleted again without the explicit `--permanent` flag. Restore the resource with `bro restore RECOVERY_PATH ORIGINAL_PATH`, provided the original destination does not already exist. Use `bro delete --permanent ...` only when irreversible removal is intended. Permanent deletion bypasses the recovery rename.

Before a delete batch starts, bro checks every path, explicit resource type, duplicate and overlapping targets, the current working directory boundary, and the recursive requirement. A known invalid item rejects the entire batch before any resource is moved. Each successful item is then quarantined independently, so an external filesystem change during execution can still cause a later item to fail; successful recovery paths remain available in the report.


## Recovery lifecycle

Use `bro recover list [DIR]` to inspect quarantined resources recursively. Use `bro recover purge [DIR] --older-than 30d --yes` to permanently remove entries older than a selected age, or `bro recover purge --all --yes` to purge all entries under the selected directory. Purge is explicit, requires confirmation, and supports `--dry-run`. See [recover](commands/recover.md).


## Recovery lifecycle

Restore current quarantine entries directly to their original sibling path:

```bash
bro restore .bro-trash-123-456-0-notes.txt
bro restore "$RECOVERY_PATH" ./archive/restored-notes.txt
```

For legacy recovery names without an encoded original basename, provide the destination explicitly. Their timestamps remain available for age-based retention cleanup. To configure a retention threshold and apply it only when requested:

```bash
bro config set recovery.retention_days 30
bro recover purge --retention --yes --dry-run
bro recover purge --retention --yes
```

Retention cleanup is never automatic. Every permanent purge requires explicit scope and `--yes`.
