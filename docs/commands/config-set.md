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
