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

Purge requires an explicit age threshold or `--all`, and requires global `--yes` because it permanently destroys data. `--dry-run` reports what would be removed without deleting it. Age units are seconds (`s`), minutes (`m`), hours (`h`), days (`d`), and weeks (`w`). Only entries whose quarantine timestamp can be parsed are eligible for age-based purge; entries with legacy or malformed names are retained rather than treated as old. `--all` includes legacy entries.

## Safety

- Purge scans recursively but does not follow symbolic links.
- A quarantined directory is removed as one unit.
- Listing reports approximate size; filesystem allocation and sparse-file usage may differ.
- Purge is permanent and cannot be undone. Review `bro recover list` first.
- No automatic retention cleanup is performed.
