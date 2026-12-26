# find file

Search for files by name or file content. With no query, list every file below the search root.

## Syntax and examples
```bash
bro find file
bro find file main ./src/
bro find file TODO ./src/ --auto
bro find file . ./src/ where extension = rs
```

## Where it applies
- Searches regular files recursively.
- Query matches file names and file contents.
- Omitted query enumerates all files.
- `--auto` enables case-insensitive matching.
- Publishes file resources for `where` and pipeline stages.

## Where it does not apply
- Does not search directory names.
- Does not provide regular-expression matching.
- Symbolic links are not followed.
