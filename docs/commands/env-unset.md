# env unset

Remove one bro-managed named value.

## Syntax and examples
```bash
bro env unset API_ENDPOINT
bro env unset TEMP_TOKEN
```

## Where it applies
- Removes a named value from the config file's `env` object.
- Persists the updated configuration.

## Where it does not apply
- Does not unset a variable in the parent shell.
- Does not remove entries from the `settings` object; use `bro config unset KEY`.
