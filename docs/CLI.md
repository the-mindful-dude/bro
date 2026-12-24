# CLI Reference

This document defines the intended first-version command-line interface for bro. It is the reference for command names, argument order, option scope, and expected behavior.

> **Implementation status:** bro is in early development. The current binary is a scaffold, and not every command or option described here is implemented yet. This document specifies the target interface.

## Command syntax

The general syntax is:

~~~text
bro [global-options] <command> [resource] [arguments] [options]
~~~

The command identifies the action. A resource subcommand identifies the kind of filesystem object being acted on. Positional arguments then identify the path, content, or other required values.

For example:

~~~bash
bro create file src/main.rs
bro create dir projects/config
bro copy file main.ts backup.ts
bro copy main.ts /dev/
bro move dir projects archive
bro delete dir cache --recursive
~~~

Global options are available throughout the command tree and may be supplied before or after the command:

~~~bash
bro --verbose create file src/main.rs
bro create file src/main.rs --verbose
bro find -n "main" . --json
~~~

Short options that belong to a specific command remain local to that command. In particular, **-n** means name matching for **find** and line numbering for **read**. Dry-run therefore uses the long option **--dry-run** and has no **-n** alias.

## Global options

These options are shared by commands where their behavior is relevant.

- **-f, --force:** allow an operation to replace an existing compatible destination. It applies to operations such as file creation, writing, copying, moving, and configuration initialization. It does not bypass path-safety checks.
- **-r, --recursive:** enable recursive behavior for commands that expose it. It enables recursive listing and is required to delete a directory and its contents. Copying or moving a directory is recursive by nature and does not require this option.
- **--json:** emit supported command results as JSON instead of human-readable terminal output.
- **-v, --verbose:** include additional operation details.
- **-q, --quiet:** suppress routine status output while preserving errors.
- **--dry-run:** preview a supported operation without applying filesystem changes. This option has no short alias because **-n** is used by command-specific options.
- **-y, --yes:** automatically answer yes to confirmation prompts for commands that request confirmation. It is not required for recursive directory deletion. For deletion, **--recursive** is the explicit authorization to remove a directory and its contents.
- **--no-color:** disable colored terminal output.
- **--cwd <DIR>:** resolve relative filesystem paths from the specified directory without changing the shell's actual working directory.
- **--config <FILE>:** load configuration from the specified file instead of the default configuration file.
- **-h, --help:** display help for the application or a command.
- **-V, --version:** display the application version.

**--verbose** and **--quiet** are mutually exclusive. JSON output is written to standard output without terminal color codes. Diagnostic and error messages are written to standard error so they do not corrupt JSON output.

### Working directory and path resolution

Relative paths are resolved against the directory supplied to **--cwd**. If the option is omitted, paths are resolved against the process working directory.

~~~bash
bro --cwd ./workspace find -n "main.rs"
bro create file src/main.rs --cwd ./workspace
~~~

An absolute path is used as provided and is not prefixed with the selected working directory. **--cwd** does not change the working directory of the parent shell.

## Commands

### create

Create a file or directory.

~~~text
bro create <file|dir> <PATH>
~~~

Examples:

~~~bash
bro create file main.ts
bro create file src/lib.rs package.json README.md
bro create dir projects packages tools
bro create dir projects/config
bro create file workspace/src/main.rs
~~~

Behavior:

- Creating a file creates any missing parent directories automatically.
- Creating a directory also creates any missing parent directories automatically.
- An existing file is not replaced unless **--force** is supplied.
- With **--force**, an existing file is replaced with a new empty file.
- If the requested directory already exists, it is left unchanged and reported as existing.
- If a path exists with an incompatible resource type, the operation fails.

There is no **--parents** option. Parent directories are always created when needed.

### find

Search for files and directories by name, or search file contents for text.

~~~text
bro find (--name <VALUE> | --content <VALUE>) [DIRECTORY] [OPTIONS]
~~~

The search directory defaults to the current working directory.

Find by name:

~~~bash
bro find -n "main"
bro find --name "config" ./projects
bro find -n "*.rs" ./src --glob
bro find -n "config" . --type dir
~~~

Find by content:

~~~bash
bro find -c "TODO" .
bro find --content "fn main" ./src
bro find -c "use std::fs" ./src --max-depth 3
bro find -c "todo" . --ignore-case
~~~

Options:

- **-n, --name <VALUE>:** match resource names. This option is mutually exclusive with **--content**.
- **-c, --content <TEXT>:** search text inside files. This option is mutually exclusive with **--name**.
- **-i, --ignore-case:** perform case-insensitive matching.
- **-g, --glob:** interpret a name value as a glob pattern. This applies to name searches.
- **-t, --type <TYPE>:** restrict name-search results to **file** or **dir**. Without this option, name searches can return both.
- **--hidden:** include hidden files and directories.
- **--no-ignore:** include paths excluded by the default ignore rules.
- **--max-depth <DEPTH>:** limit how deeply the search traverses from the starting directory.

Matching behavior:

- Name matching uses substring matching by default. For example, **main** can match **main.rs**, **main.ts**, and **main.py**.
- With **--glob**, the supplied value is treated as a filename pattern, such as ***.rs**.
- Name searches traverse directories recursively. **--max-depth** can limit that traversal.
- Content searches operate on files and report the matching file path, line number, and matching line.
- The default search excludes hidden paths and paths covered by supported ignore rules. **--hidden** and **--no-ignore** opt into those results.

A content search should produce output in this form:

~~~text
Found 2 matches

src/main.rs:12    // TODO: improve error handling
src/lib.rs:28     // TODO: implement this
~~~

### list

List the contents of a directory.

~~~text
bro list [DIRECTORY] [OPTIONS]
~~~

The directory defaults to the current working directory.

~~~bash
bro list
bro list .
bro list ./src
bro list ./projects
bro list . --all
bro list ./src --recursive
bro list . --long
bro list . --sort size
~~~

Options:

- **-a, --all:** include hidden entries.
- **-r, --recursive:** list entries in nested directories. This is the command-specific behavior of the global recursive option.
- **-l, --long:** include additional metadata for each entry.
- **--dirs-only:** show directories only.
- **--files-only:** show files only. The two type filters are mutually exclusive.
- **--sort <FIELD>:** sort by **name**, **size**, or **modified**. Name ascending is the default.

Listing is non-recursive unless **--recursive** is supplied.

### read

Read the contents of a file.

~~~text
bro read file <PATH> [OPTIONS]
~~~

Examples:

~~~bash
bro read file main.rs
bro read file ./config/settings.toml
bro read file main.rs --number
bro read file main.rs --lines 10:30
bro read file main.rs --limit 50
~~~

Options:

- **-n, --number:** display line numbers.
- **--lines <START:END>:** display an inclusive, one-based line range. For example, **10:30** includes lines 10 through 30.
- **--limit <COUNT>:** display at most the specified number of lines from the beginning of the file.

**--lines** and **--limit** are mutually exclusive.

### write

Write content to a file or append content to it.

~~~text
bro write file <PATH> <CONTENT> [OPTIONS]
~~~

Examples:

~~~bash
bro write file notes.txt "Hello Rust"
bro write file notes.txt "Another line" --append
bro write file src/config/settings.toml "enabled = true"
bro write file notes.txt "Replace the file contents" --force
~~~

Options:

- **-a, --append:** append content instead of replacing the file.
- **-f, --force:** replace an existing file.

Behavior:

- If the target file does not exist, **write** creates it and any missing parent directories.
- If the target already exists, the default behavior is to fail rather than replace its contents silently.
- **--append** appends to an existing file. If the file does not exist, it is created.
- **--force** replaces the existing file contents.
- **--append** and **--force** cannot be used together.

Content is passed as one shell argument. Quote values containing spaces or shell-special characters.

### copy

Copy a file or directory.

~~~text
bro copy <file|dir> <SOURCE> <DESTINATION>
~~~

Examples:

~~~bash
bro copy file main.ts backup.ts
bro copy file main.ts ./backup/
bro copy dir projects/ backup/
~~~

Behavior:

- Copying a directory includes its contents recursively by default.
- If the destination is an existing directory, the source is copied into it using the source name.
- If the destination does not exist, it is treated as the new path for the copied resource.
- Existing destinations are not replaced unless **--force** is supplied.
- **--force** does not permit incompatible resource types to be replaced.
- The operation rejects attempts to copy a directory into itself or one of its descendants.

Directory copying is inherently recursive, so it does not require **--recursive**.

### move

Move a file or directory. Moving a resource to a different name in the same directory is also a rename.

~~~text
bro move <file|dir> <SOURCE> <DESTINATION>
~~~

Examples:

~~~bash
bro move file main.ts ./archive/
bro move file main.ts new-main.ts
bro move dir projects/ archive/
~~~

Behavior:

- If the destination is an existing directory, the source is moved into it using the source name.
- If the destination does not exist, it is treated as the new path for the moved resource.
- Existing destinations are not replaced unless **--force** is supplied.
- **--force** does not permit incompatible resource types to be replaced.
- Moving a directory moves the directory and its contents as a single resource.

### delete

Delete a file or directory.

~~~text
bro delete <file|dir> <PATH> [OPTIONS]
~~~

Examples:

~~~bash
bro delete file main.ts
bro delete dir projects/
bro delete dir projects/ --recursive
bro --dry-run delete dir projects/ --recursive
~~~

Behavior:

- Deleting a file does not require recursive mode.
- An empty directory can be deleted without recursive mode.
- A non-empty directory requires **--recursive**.
- Recursive directory deletion removes the directory and its contents immediately. It does not prompt for confirmation, and **--yes** is not required.
- The command refuses to delete filesystem roots and other paths protected by the application's safety checks.
- **--dry-run** previews the deletion without removing anything.

The recursive flag is the explicit opt-in for deleting a directory tree. The force flag does not bypass deletion safety checks.

### info

Display metadata about a file or directory.

~~~text
bro info <PATH>
~~~

Examples:

~~~bash
bro info main.rs
bro info ./projects
~~~

For files, the output is intended to include the name, resource type, size, extension, and available timestamps. For directories, it reports directory-specific metadata. Creation timestamps are shown only when the operating system and filesystem provide them.

Metadata availability and timestamp precision can vary between operating systems and filesystems.

### config

Inspect and manage the application configuration.

~~~text
bro config <show|path|init|set> [ARGUMENTS]
~~~

Commands:

- **bro config show:** display the active configuration.
- **bro config path:** display the path of the active configuration file.
- **bro config init:** create a default configuration file.
- **bro config set <KEY> <VALUE>:** set a configuration value.

The default configuration location is platform-specific. Use **bro config path** to inspect the resolved path. **--config <FILE>** selects an alternative configuration file. Configuration keys and supported values will be documented as the configuration schema is established.

## Output formats

Human-readable output is the default. Use the global **--json** option to request JSON from commands that return structured results.

~~~bash
bro list ./src --json
bro find -n "main" . --json
bro info Cargo.toml --json
~~~

JSON is intended for scripts and other tools. It is emitted on standard output without terminal styling. Human-readable diagnostics and errors are sent to standard error.

The exact JSON field schema will be finalized alongside the command implementations. Scripts should treat the JSON structure as part of the CLI contract once that schema is published.

## Operation previews

Use **--dry-run** with supported mutating commands to inspect the planned effect without changing the filesystem.

~~~bash
bro --dry-run copy dir projects backup/
bro delete dir cache --recursive --dry-run
~~~

A dry run must not create, replace, move, or delete filesystem resources.

## Features outside the initial interface

The following ideas are candidates for later releases. They are not part of the first-version command contract:

- **tree:** display a directory hierarchy.
- **size:** calculate file and directory sizes.
- **empty:** remove the contents of a directory while keeping the directory itself.
- **batch:** execute a sequence of operations from a file.
- **watch:** monitor filesystem changes.
- **duplicate:** identify duplicate files.
- **stats:** summarize filesystem information.

These commands will be specified separately if and when they are selected for implementation.
