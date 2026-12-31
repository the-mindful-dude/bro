# find dir

Search for directories by name. With no query, list every directory below the search root.

## Syntax and examples
```bash
bro find dir
bro find dir packages .
bro find dir test ./workspace/ --auto
bro find dir cache ./ where name starts-with cache
```

## Where it applies
- Searches directory names recursively.
- Omitted query enumerates all directories.
- `--auto` enables case-insensitive matching.
- Publishes directory resources for `where` and pipeline stages.

## Where it does not apply
- Does not search file names or file contents.
- Symbolic links are not followed.
