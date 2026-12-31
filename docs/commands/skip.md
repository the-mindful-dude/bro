# skip (pipeline stage)

Discard the first N resources from the preceding stage.

## Syntax and examples
```bash
bro list . -r and skip 5
bro find file . ./src/ and sort path asc and skip 10 and take 10
```

## Where it applies
- Pipeline stage only.
- Preserves the relative order of remaining resources.
- Counts must be non-negative integers.

## Where it does not apply
- It is not a standalone command.
- It does not skip entries during filesystem traversal; it transforms the preceding result sequence.
