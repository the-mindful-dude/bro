# copy to (pipeline action)

Copy every resource emitted by the preceding stage into one destination directory.

## Syntax and examples
```bash
bro list . -r where type = file and copy to backup/
bro find file . ./src/ and copy to snapshot/
```

## Where it applies
- Pipeline action after a typed resource-producing stage.
- Consumes both file and directory resources.
- Uses the same destination and overwrite rules as [copy](copy.md).

## Where it does not apply
- It is not a standalone command.
- It does not accept a source argument; source paths come from the preceding stage.
