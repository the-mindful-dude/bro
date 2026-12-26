# config set

Set or replace a persistent configuration value.

## Syntax

```bash
bro config set KEY VALUE
```

## Examples

```bash
bro config set recursive true
bro config set excludes '["node_modules", "target"]'
bro config set ui.theme '"dark"'
bro config set retries 3
```

## Where it applies

- Creates missing nested objects for dotted keys.
- Parses valid JSON values into their corresponding JSON types.
- Stores non-JSON input as a string.
- Writes the updated configuration to disk.

## Where it does not apply

- It does not validate arbitrary application-specific setting names.
- It does not export values into the shell.


## Recovery retention

Configure a recovery retention period in days. This setting is used only when explicitly invoking `bro recover purge --retention --yes`.

```bash
bro config set recovery.retention_days 30
bro config get recovery.retention_days
bro recover purge --retention --yes --dry-run
bro recover purge --retention --yes
```

The value must be a positive integer. Setting or changing it does not automatically remove recovery entries.
