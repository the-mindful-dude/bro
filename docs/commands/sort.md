# sort (pipeline stage)

Sort resources by their final path component or full path.

## Syntax and examples
```bash
bro list . -r and sort name
bro find file . ./src/ and sort path desc
bro list . -r and sort name asc and take 20
```

## Where it applies
- Pipeline stage only.
- Fields are `name` and `path`.
- Directions are `asc` and `desc`; ascending is the default.
- Sorting is case-sensitive.

## Where it does not apply
- It is not a standalone command.
- It does not sort file contents or metadata values.
