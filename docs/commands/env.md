# env

Manage persistent bro-managed named values loaded into the application context.

## Syntax and examples
```bash
bro env set API_ENDPOINT "https://example.test"
bro env set RETRY_LIMIT 5
bro env set FEATURE_ENABLED true
bro env set LABEL '"123"'
bro env get RETRY_LIMIT
bro env list
bro env unset API_ENDPOINT
```

## Where it applies
- Values persist in the selected bro config file.
- Names must start with an ASCII letter or underscore and continue with ASCII letters, digits or underscores.
- Values support JSON strings, numbers, booleans, null, arrays and objects.
- Application code can read values through `AppContext.env_value(name)`.

## Where it does not apply
- Values are not exported into the parent shell or unrelated processes.
- bro does not automatically interpolate `$NAME` in command arguments.
- A command must explicitly read the value from application context.

See [set](env-set.md), [get](env-get.md), [list](env-list.md), [unset](env-unset.md).
