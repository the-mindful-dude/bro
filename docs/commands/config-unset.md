# config unset

Remove one setting by key.

## Syntax and examples
```bash
bro config unset recursive
bro config unset ui.theme
```

## Where it applies
- Removes top-level or dotted nested settings.
- Persists the updated configuration.

## Where it does not apply
- Does not remove named values in the `env` section; use `bro env unset NAME`.
- Does not change command-line options for an invocation already running.
