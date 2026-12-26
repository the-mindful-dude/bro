# env get

Read one bro-managed named value.

## Syntax and examples
```bash
bro env get API_ENDPOINT
bro env get RETRY_LIMIT
```

## Where it applies
- Reads a value from the selected configuration file's `env` object.
- Preserves its JSON type.

## Where it does not apply
- Does not read the operating system process environment.
- Does not modify the stored value.
