# write file (pipeline action)

Write the same UTF-8 content to every file emitted by the preceding stage.

## Syntax and examples
```bash
bro find file . ./generated/ and write file "generated"
bro list file ./templates/ and write file "reviewed" --force
```

## Where it applies
- Pipeline action requiring file input.
- Writes the same content to each selected file.
- Existing files require `--force`.

## Where it does not apply
- It is not the same as top-level `bro write PATH... --content TEXT`.
- Directory inputs are rejected.
- Parent directories are not created by the write stage.
