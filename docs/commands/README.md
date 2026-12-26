# Command reference

This directory contains dedicated documentation for every top-level command, nested command and pipeline stage.

## Top-level commands

| Command | Purpose | Reference |
|---|---|---|
| `create` | Create files and directories | [create.md](create.md) |
| `copy` | Copy files and directories | [copy.md](copy.md) |
| `move` | Move files and directories | [move.md](move.md) |
| `delete` | Delete files and directories with recovery | [delete.md](delete.md) |
| `restore` | Restore a quarantined deletion | [restore.md](restore.md) |
| `recover` | Inspect and purge quarantined deletions | [recover.md](recover.md) |
| `find` | Search names and file content | [find.md](find.md) |
| `list` | List directory contents | [list.md](list.md) |
| `write` | Write UTF-8 content | [write.md](write.md) |
| `config` | Manage global settings | [config.md](config.md) |
| `env` | Manage bro-managed named values | [env.md](env.md) |
| `completions` | Generate shell Tab-completion integration | [completions.md](completions.md) |

## Nested commands

- [create file](create-file.md), [create dir](create-dir.md)
- [copy file](copy-file.md), [copy dir](copy-dir.md)
- [delete file](delete-file.md), [delete dir](delete-dir.md)
- [find file](find-file.md), [find dir](find-dir.md)
- [list file](list-file.md), [list dir](list-dir.md)
- [config set](config-set.md), [config get](config-get.md), [config list](config-list.md), [config unset](config-unset.md)
- [env set](env-set.md), [env get](env-get.md), [env list](env-list.md), [env unset](env-unset.md)

## Pipeline stages

- [Pipeline overview](pipeline.md)
- [where](where.md): filter typed resources.
- [copy to](copy-to.md), [move to](move-to.md): copy or move selected resources.
- [delete](delete-stage.md), [create](create-stage.md), [write file](write-stage.md): mutate selected resources.
- [take](take.md), [skip](skip.md), [reverse](reverse.md), [sort](sort.md): transform the ordered result sequence.

## Diagnostics\n\n- [Error messages and recovery](errors.md): common causes, safe recovery steps, and examples.\n\n## Shared syntax

The [CLI overview](../CLI.md) documents global flags, output contracts, pipeline execution, errors and all supported predicates.

A `where` clause filters resources from the immediately preceding resource-producing command or stage. It does not search the filesystem independently. Inside `where`, `and` and `or` are SQL-like boolean operators; `and` binds more tightly than `or`. Parentheses group and may nest. Quote parentheses as separate arguments so the shell passes them literally:

```bash
bro list . where type = file and extension = rs or name contains README
bro list . where '(' type = file or name contains README ')' and extension = rs
bro list . where type = file and extension = rs and copy to backup/
```

In the final example, the first `and` combines predicates; `and copy` starts the next pipeline action stage.


## Shell completion

- [completions](completions.md): generate and install contextual Tab completion for Bash, Zsh, Fish, and PowerShell, including fuzzy command suggestions. This is also a top-level bro command.
