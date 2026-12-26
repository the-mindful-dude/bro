# Command reference

This directory contains the reference for every top-level command and every nested command exposed by `bro`.

## Top-level commands

| Command | Purpose | Reference |
|---|---|---|
| `create` | Create files and directories | [create.md](create.md) |
| `copy` | Copy files and directories | [copy.md](copy.md) |
| `move` | Move files and directories | [move.md](move.md) |
| `delete` | Delete files and directories | [delete.md](delete.md) |
| `find` | Search for files, directories, and file content | [find.md](find.md) |
| `list` | List directory contents | [list.md](list.md) |
| `write` | Write UTF-8 content to files | [write.md](write.md) |
| `config` | Manage persistent global settings | [config.md](config.md) |
| `env` | Manage persistent bro-managed named values | [env.md](env.md) |

## Nested commands

- [create file](create-file.md), [create dir](create-dir.md)
- [copy file](copy-file.md), [copy dir](copy-dir.md)
- [delete file](delete-file.md), [delete dir](delete-dir.md)
- [list file](list-file.md), [list dir](list-dir.md)
- [config set](config-set.md), [config get](config-get.md), [config list](config-list.md), [config unset](config-unset.md)
- [env set](env-set.md), [env get](env-get.md), [env list](env-list.md), [env unset](env-unset.md)

## Shared syntax

The global options and pipeline grammar are documented in the [CLI overview](../CLI.md). The overview also defines the typed output contract, pipeline execution and error behavior.

A pipeline is written with `and` between stages. A `where` clause filters resources from the immediately preceding resource-producing command or stage. Inside a `where` expression, `and` and `or` are boolean operators; `and` binds more tightly than `or`. Parentheses group conditions. Since parentheses have special meaning to common shells, quote them as separate arguments, for example:

```bash
bro list . where '(' type = file or name contains README ')' and extension = rs
```

Use `and copy to backup/` after a filter to begin a pipeline action stage. A filter does not independently search the filesystem.
