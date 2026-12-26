# delete (pipeline action)

Move resources emitted by the preceding stage into recoverable sibling paths. This stage uses the same safety checks as standalone deletion; it does not permanently remove resources.

## Syntax and examples
```bash
bro find file . ./build/ where name ends-with .tmp and delete file
bro list . -r where type = dir and delete dir
```

## Where it applies
- Pipeline action consuming typed resources from the preceding stage.
- Optional `file` or `dir` enforces the resource type.
- Non-empty directories still require `--recursive`.

## Where it does not apply
- It is not a standalone pipeline source.
- It does not accept new path arguments; selected paths come from the previous stage.
