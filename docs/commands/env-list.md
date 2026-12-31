# env list

Display bro-managed named values.

## Syntax and examples
```bash
bro env list
bro env list --config ./bro.local.json
```

## Where it applies
- Displays values stored in the config file's `env` object.

## Where it does not apply
- Does not list the invoking shell's environment variables.
- Does not export or modify values.
