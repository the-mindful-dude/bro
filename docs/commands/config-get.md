# config get

Read one configuration value by key.

## Syntax

```bash
bro config get KEY
```

## Examples

```bash
bro config get recursive
bro config get ui.theme
bro config get excludes
```

## Where it applies

- Reads top-level or dotted nested settings.
- Displays the stored typed JSON value.

## Where it does not apply

- It does not change the setting.
- It does not read named values from the `env` section; use `bro env get NAME`.
