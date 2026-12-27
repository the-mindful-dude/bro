# Pipeline stages

Pipelines pass typed, provider-owned resources from one command or stage to the next. Stages execute left to right; provider-backed stages are routed to the owner declared by their input resources.

## Syntax and examples
```bash
bro find dir packages ./ and copy to new-packages/
bro find dir docs/ . and create file README.md and write file "Hello" --force
bro list . -r where type = file and extension = rs and sort name asc and take 10
```

## Stage reference
- [where](where.md): filter typed resources with predicates and SQL-style boolean logic.
- [copy to](copy-to.md): copy selected resources.
- [move to](move-to.md): move selected resources.
- [delete](delete-stage.md): delete selected resources.
- [create](create-stage.md): create a child in each input directory.
- [write file](write-stage.md): write content to each input file.
- [take](take.md), [skip](skip.md): slice the ordered result sequence.
- [reverse](reverse.md): reverse result order.
- [sort](sort.md): sort by name or path.

## Where it applies
- The first command must publish the typed resource output contract, including an explicit provider owner for every resource.
- The first command uses the host's resource binding to select its provider. Provider-backed stages are preflighted against that provider before the first command executes; the published output is checked against the selected owner, and each stage is routed using its live input resources.
- A mutation stage rejects a selection containing resources from multiple providers; cross-provider transfer requires an explicit operation and is not inferred from a pipeline.
- Stage syntax is checked before execution.
- Known resource-type incompatibilities are rejected before mutations.
- Dry-run planned outputs can flow through subsequent stages.

## Where it does not apply
- Pipelines do not consume terminal text as paths.
- A failed stage stops later stages, but earlier successful mutations are not rolled back.
- A stage with no input resources causes later stages to be skipped.
