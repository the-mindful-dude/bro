# create (pipeline action)

Create one child file or directory inside each directory emitted by the preceding stage.

## Syntax and examples
```bash
bro find dir packages ./ and create dir README-assets
bro find dir packages ./ and create file .gitkeep
```

## Where it applies
- Pipeline action requiring directory input.
- Creates one child name per input directory.
- Child name must be a single path component.

## Where it does not apply
- It is not the same as top-level `bro create`.
- It cannot create nested multi-component paths in one stage.
- File inputs are rejected.
