# move to (pipeline action)

Move every resource emitted by the preceding stage into a destination.

## Syntax and examples
```bash
bro list . -r where name ends-with .tmp and move to temp-archive/
bro find dir old-assets ./ and move to archive/
```

## Where it applies
- Pipeline action consuming typed resources from the preceding stage.
- Uses filesystem rename semantics and the [move](move.md) destination rules.

## Where it does not apply
- It is not a standalone command.
- It does not accept explicit source arguments; resources come from the preceding stage.
- Cross-filesystem rename may fail.
