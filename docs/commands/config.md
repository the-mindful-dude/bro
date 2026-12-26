# config

Manage persistent global settings stored in bro's configuration JSON file.

## Syntax

```bash
bro config set KEY VALUE
bro config get KEY
bro config list
bro config unset KEY
```

## Examples

```bash
bro config set recursive true
bro config set force false
bro config set excludes '["node_modules", "target"]'
bro config set editor '"code"'
bro config get recursive
bro config list
bro config unset force
```

## Where it applies

- Settings persist between bro invocations.
- Dotted keys address nested JSON settings.
- Values are parsed as JSON when valid, otherwise stored as strings.
- Supported values include strings, numbers, booleans, null, arrays and objects.
- The settings `verbose`, `quiet`, `force`, `recursive`, `yes`, `exclude_defaults` and `excludes` supply command defaults.
- Explicit CLI options take precedence over configuration defaults.

## Where it does not apply

- It does not modify the parent shell's environment.
- It does not export variables to other processes.
- A setting has no effect on a command unless that command reads the setting.
- `--config FILE` and `BRO_CONFIG` select an alternate configuration file.

See the [individual config subcommands](config-set.md).


## Recovery retention

`recovery.retention_days` configures the age threshold used by the explicit `bro recover purge --retention` operation. For example:

```bash
bro config set recovery.retention_days 30
bro config get recovery.retention_days
bro recover purge --retention --yes --dry-run
```

This setting never triggers background or automatic deletion.
