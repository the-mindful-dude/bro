# env set

Store a named bro-managed value.

## Syntax and examples
```bash
bro env set API_ENDPOINT "https://api.example.test"
bro env set PORT 8080
bro env set ENABLE_CACHE true
bro env set VERSION_LABEL '"2026"'
```

## Where it applies
- Stores a typed value in the config file's `env` object.
- Validates portable identifier syntax.
- Parses JSON; use JSON quotes inside shell quotes for numeric-looking strings.

## Where it does not apply
- Does not export an environment variable to the invoking shell.
- Does not interpolate values into other arguments.
