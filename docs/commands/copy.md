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
