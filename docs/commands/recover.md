# recover

Inspect and permanently purge resources quarantined by the default `bro delete` operation.

## List

```bash
bro recover list
bro recover list ./workspace
```

Listing recursively discovers hidden recovery entries without following symbolic links. The JSON response includes each recovery path, original basename when available, resource type, approximate recursive size, quarantine timestamp when encoded in the name, and age in seconds. Older recovery entries created before original basenames were appended remain visible.

## Purge

```bash
bro recover purge --older-than 30d --yes
bro recover purge ./workspace --older-than 7d --yes
bro recover purge --all --yes
bro recover purge --all --yes --dry-run
```

Purge requires an explicit age threshold or `--all`, and requires global `--yes` because it permanently destroys data. `--dry-run` reports what would be removed without deleting it. Age units are seconds (`s`), minutes (`m`), hours (`h`), days (`d`), and weeks (`w`). Legacy recovery names still encode a timestamp and remain eligible for age-based cleanup, even though their original basename cannot be inferred for restore. Entries with malformed or unparseable timestamps are retained by age-based cleanup; `--all` includes them.

## Configured retention

Set a retention period in the global config:

```bash
bro config set recovery.retention_days 30
bro recover purge --retention --yes
bro recover purge --retention --yes --dry-run
```

The retention value must be a positive integer number of days. `--retention` reads `recovery.retention_days` from the active config file and purges entries at least that old. It is an explicit operation, not an automatic background task. Changing the setting does not delete anything until purge is invoked.

## Safety

- Purge scans recursively but does not follow symbolic links.
- A quarantined directory is removed as one unit.
- Listing reports approximate logical size; sparse-file allocation may differ.
- Purge is permanent and cannot be undone. Review `bro recover list` first.
- No automatic retention cleanup is performed.
