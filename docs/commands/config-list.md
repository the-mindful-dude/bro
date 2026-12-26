# config list

Display the configuration settings.

## Syntax

```bash
bro config list
```

## Examples

```bash
bro config list
bro config list --config ./bro.local.json
```

## Where it applies

- Displays the settings object currently loaded from the selected configuration file.
- Useful for reviewing persistent defaults.

## Where it does not apply

- It does not modify or delete settings.
- It does not list bro-managed named values in the `env` object; use `bro env list`.
