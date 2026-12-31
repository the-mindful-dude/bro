# write

Write UTF-8 text to one or more files.

## Syntax

```bash
bro write PATH... --content TEXT
bro write PATH... -c TEXT
```

## Examples

```bash
bro write README.md --content "Project notes"
bro write src/main.rs -c "fn main() {}"
bro find file . ./src/ and write file "reviewed"
bro write generated.txt --content "preview" --dry-run
```

## Where it applies

- Accepts one or more file paths.
- Creates new files when their parent directories already exist.
- `--force` replaces the contents of existing regular files.
- Rejects symbolic links and non-regular entries.
- Pipeline `and write file CONTENT` writes to each input file.
- `--dry-run` reports planned writes without changing files.

## Where it does not apply

- Parent directories are not created automatically.
- Existing files are not truncated without `--force`.
- It does not write to directories or follow symbolic links.
