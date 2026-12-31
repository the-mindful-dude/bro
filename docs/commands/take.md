# take (pipeline stage)

Keep the first N resources from the preceding stage.

## Syntax and examples
```bash
bro find file . ./src/ and take 10
bro list . -r where type = file and sort name asc and take 5
```

## Where it applies
- Pipeline stage only.
- Preserves the current order and resource types.
- Zero selects an empty result.

## Where it does not apply
- It is not a standalone top-level command.
- It does not limit filesystem traversal performed by the preceding find/list command; it limits the emitted result sequence.
