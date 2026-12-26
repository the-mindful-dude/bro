# find

Search recursively from a directory. Find can search names and file contents, or enumerate a resource type when a typed form has no query.

## Syntax

```bash
bro find QUERY [SEARCH_FROM]
bro find file [QUERY] [SEARCH_FROM] [--auto]
bro find dir [QUERY] [SEARCH_FROM] [--auto]
```

## Examples

```bash
bro find README .
bro find file rust ./src/
bro find dir packages . --auto
bro find file . ./src/ -e '*.log' -e 'src/**/*.generated.ts'
bro find file
bro find dir
bro find file TODO ./src/ where name ends-with .rs
```

## Where it applies

- Searches recursively from the supplied directory; omitted search root uses the configured working directory.
- Untyped find requires a query and searches files and directories.
- File query matches file names and file contents.
- Directory query matches directory names.
- Typed find without a query lists all resources of that type.
- `--auto` enables case-insensitive matching.
- Supports `-e/--exclude` glob patterns and `--exclude-defaults`.
- Publishes typed resources for `where` and pipeline stages.

## Where it does not apply

- Directory searches do not inspect directory contents.
- File content matching is not a general regular-expression engine.
- Symbolic links are not followed.
- `where` filters the matches returned by find; it does not alter the search query or search root.

## Execution behavior

The CLI translates find syntax into a provider `search` operation and executes it through the configured execution engine. The filesystem provider implements the current filesystem search behavior. Search is an optional provider capability; a provider that does not advertise it is rejected during plan preflight rather than silently falling back to filesystem access.

The language frontend does not perform filesystem traversal or content reads. Embedded hosts may use a different execution engine and provider implementation while retaining the same language and resource contracts.
