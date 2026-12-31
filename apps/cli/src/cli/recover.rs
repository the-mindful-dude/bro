use crate::{app::context::AppContext, output::report::CommandReport};
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::{fs, path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};

#[derive(Debug, Args)]
pub(crate) struct RecoverArgs {
    #[command(subcommand)]
    action: RecoverAction,
}
#[derive(Debug, Subcommand)]
enum RecoverAction {
    /// Show recoverable resources below a directory.
    List { #[arg(default_value = ".")] path: PathBuf },
    /// Permanently remove old recovery entries.
    Purge {
        #[arg(default_value = ".")] path: PathBuf,
        #[arg(long, value_name = "AGE", conflicts_with_all = ["all", "retention"])] older_than: Option<String>,
        #[arg(long, conflicts_with_all = ["older_than", "retention"])] all: bool,
        /// Use recovery.retention_days from global configuration.
        #[arg(long, conflicts_with_all = ["older_than", "all"])] retention: bool,
    },
}
#[derive(Debug, Serialize)]
struct RecoveryItem {
    recovery_path: String,
    original_name: Option<String>,
    resource_type: &'static str,
    size_bytes: u64,
    quarantined_at: Option<u64>,
    age_seconds: Option<u64>,
}
#[derive(Debug, Serialize)]
struct RecoveryListing { total: usize, total_bytes: u64, items: Vec<RecoveryItem> }
#[derive(Debug, Serialize)]
struct PurgeItem { recovery_path: String, status: &'static str, error: Option<String> }
#[derive(Debug, Serialize)]
struct PurgeResult { scanned: usize, removed: usize, failed: usize, planned: usize, items: Vec<PurgeItem> }

pub(crate) struct RecoverManager;
impl RecoverManager {
    pub(crate) fn execute(&self, context: &AppContext, args: RecoverArgs) -> anyhow::Result<CommandReport> {
        match args.action {
            RecoverAction::List { path } => list(context, path),
            RecoverAction::Purge { path, older_than, all, retention } => purge(context, path, older_than, all, retention),
        }
    }

    /// Execute a recover command from language-validated semantic roles.
    /// The CLI's Clap enum is deliberately not involved in this path.
    pub(crate) fn execute_invocation(
        &self,
        context: &AppContext,
        action: &str,
        path: Option<&str>,
        options: &[(String, Option<String>)],
    ) -> anyhow::Result<CommandReport> {
        let path = PathBuf::from(path.unwrap_or("."));
        let option = |name: &str| options.iter().find(|(candidate, _)| candidate == name);
        match action {
            "list" => list(context, path),
            "purge" => {
                let older_than = option("older-than").and_then(|(_, value)| value.clone());
                let all = option("all").is_some();
                let retention = option("retention").is_some();
                purge(context, path, older_than, all, retention)
            }
            other => bail!("unsupported recover action '{other}'"),
        }
    }
}

fn walk_recovery(root: &Path, output: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    let metadata = fs::symlink_metadata(root).with_context(|| format!("could not inspect '{}'", root.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        bail!("recovery scan root must be a real directory, not a file or symbolic link: {}", root.display());
    }
    let root = fs::canonicalize(root).with_context(|| format!("could not resolve recovery scan directory '{}'", root.display()))?;
    for entry in fs::read_dir(&root).with_context(|| format!("could not read '{}'", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(".bro-trash-") {
            output.push(path);
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() { walk_recovery(&path, output)?; }
    }
    Ok(())
}

fn recovery_timestamp(path: &Path) -> Option<SystemTime> {
    let name = path.file_name()?.to_str()?.strip_prefix(".bro-trash-")?;
    let mut parts = name.splitn(3, '-');
    let _pid = parts.next()?;
    let nanos = parts.next()?.parse::<u128>().ok()?;
    let _rest = parts.next()?;
    let seconds = u64::try_from(nanos / 1_000_000_000).ok()?;
    let sub = (nanos % 1_000_000_000) as u32;
    UNIX_EPOCH.checked_add(Duration::new(seconds, sub))
}

fn original_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.strip_prefix(".bro-trash-")?;
    let mut parts = name.splitn(3, '-');
    parts.next()?; parts.next()?;
    let sequence_and_name = parts.next()?;
    let (_, original) = sequence_and_name.split_once('-')?;
    (!original.is_empty()).then(|| original.to_owned())
}

fn size_of(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else { return 0 };
    if !metadata.is_dir() || metadata.file_type().is_symlink() { return metadata.len(); }
    fs::read_dir(path).into_iter().flatten().flatten().map(|entry| size_of(&entry.path())).sum()
}

fn item(path: &Path) -> RecoveryItem {
    let metadata = fs::symlink_metadata(path).ok();
    let timestamp = recovery_timestamp(path);
    let age = timestamp.and_then(|time| SystemTime::now().duration_since(time).ok());
    RecoveryItem {
        recovery_path: path.display().to_string(),
        original_name: original_name(path),
        resource_type: if metadata.as_ref().is_some_and(|value| value.is_dir()) { "directory" } else { "file" },
        size_bytes: size_of(path),
        quarantined_at: timestamp.map(|time| time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()),
        age_seconds: age.map(|value| value.as_secs()),
    }
}

fn list(context: &AppContext, input: PathBuf) -> anyhow::Result<CommandReport> {
    let root = context.resolve_path(input);
    let mut paths = Vec::new();
    walk_recovery(&root, &mut paths)?;
    paths.sort();
    let items = paths.iter().map(|path| item(path)).collect::<Vec<_>>();
    let total_bytes = items.iter().map(|value| value.size_bytes).sum();
    let total = items.len();
    let mut report = CommandReport::empty();
    if total == 0 { report.info(format!("No recoverable resources found below {}", root.display())); }
    else { report.success(format!("Found {total} recoverable resource(s), {total_bytes} bytes, below {}", root.display())); }
    report.data = Some(serde_json::to_value(RecoveryListing { total, total_bytes, items })?);
    Ok(report)
}

fn parse_age(value: &str) -> anyhow::Result<Duration> {
    let split = value.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(value.len());
    let amount = value[..split].parse::<u64>().context("recovery age must begin with a positive integer")?;
    let multiplier = match value[split..].to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" => 1, "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3600, "d" | "day" | "days" => 86400,
        "w" | "week" | "weeks" => 604800, _ => bail!("unknown age unit; use s, m, h, d, or w"),
    };
    if amount == 0 { bail!("recovery age must be greater than zero"); }
    Ok(Duration::from_secs(amount.checked_mul(multiplier).context("recovery age is too large")?))
}

fn purge(context: &AppContext, input: PathBuf, older_than: Option<String>, all: bool, retention: bool) -> anyhow::Result<CommandReport> {
    if !all && older_than.is_none() && !retention {
        bail!("choose --older-than AGE, --retention, or --all; purge is intentionally explicit");
    }
    if !context.yes { bail!("purge permanently destroys recovery data; rerun with --yes after reviewing 'bro recover list'"); }
    let configured_retention = if retention {
        let days = context.config.get_setting("recovery.retention_days")
            .and_then(serde_json::Value::as_u64)
            .filter(|days| *days > 0)
            .ok_or_else(|| anyhow::anyhow!("recovery.retention_days must be configured as a positive integer; run 'bro config set recovery.retention_days 30'"))?;
        Some(format!("{days}d"))
    } else { None };
    let selected_age = older_than.as_deref().or(configured_retention.as_deref());
    let age = selected_age.map(parse_age).transpose()?;
    let cutoff = age.map(|value| SystemTime::now().checked_sub(value).unwrap_or(UNIX_EPOCH));
    let root = context.resolve_path(input);
    let canonical_root = fs::canonicalize(&root).with_context(|| format!("could not resolve purge root '{}'", root.display()))?;
    if canonical_root.parent().is_none() {
        bail!("refusing to purge from a filesystem root; choose a narrower directory");
    }
    let mut paths = Vec::new();
    walk_recovery(&root, &mut paths)?;
    paths.sort();
    let scanned = paths.len();
    let mut removed = 0;
    let mut planned = 0;
    let mut failed = 0;
    let mut items = Vec::new();
    for path in paths {
        let timestamp = recovery_timestamp(&path);
        if let Some(cutoff) = cutoff {
            if timestamp.is_none_or(|value| value > cutoff) { continue; }
        }
        if context.dry_run {
            planned += 1;
            items.push(PurgeItem { recovery_path: path.display().to_string(), status: "planned", error: None });
            continue;
        }
        let result = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => { removed += 1; items.push(PurgeItem { recovery_path: path.display().to_string(), status: "purged", error: None }); }
            Err(error) => { failed += 1; items.push(PurgeItem { recovery_path: path.display().to_string(), status: "failed", error: Some(error.to_string()) }); }
        }
    }
    let mut report = CommandReport::empty();
    report.success(format!("Recovery purge: {removed} removed, {planned} planned, {failed} failed ({scanned} entries scanned)"));
    report.data = Some(serde_json::to_value(PurgeResult { scanned, removed, failed, planned, items })?);
    if failed > 0 { report.exit_code = 1; }
    if retention { report.info(format!("Applied configured recovery retention: {}", selected_age.unwrap_or_default())); }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::ConfigFile, utils::ui::Ui};
    use serde_json::Value;
    use tempfile::tempdir;

    fn context(cwd: PathBuf) -> AppContext {
        AppContext { cwd, config_path: None, config: ConfigFile::default(), env: Default::default(), verbose: false, quiet: true,
            force: false, recursive: false, yes: true, json: false, dry_run: false, excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false) }
    }
    fn args(action: RecoverAction) -> RecoverArgs { RecoverArgs { action } }

    #[test]
    fn listing_finds_nested_recovery_entries_and_reports_size_and_original_name() -> anyhow::Result<()> {
        let temp = tempdir()?;
        fs::create_dir_all(temp.path().join("nested"))?;
        let original = temp.path().join("nested/report-final.txt");
        fs::write(&original, "12345")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let report = RecoverManager.execute(&context(temp.path().to_path_buf()), args(RecoverAction::List { path: ".".into() }))?;
        let data: Value = report.data.unwrap();
        assert_eq!(data["total"], 1);
        assert_eq!(data["items"][0]["size_bytes"], 5);
        assert_eq!(data["items"][0]["original_name"], "report-final.txt");
        assert_eq!(data["items"][0]["recovery_path"], recovery.display().to_string());
        Ok(())
    }

    #[test]
    fn recover_invocation_adapter_lists_and_purges_without_clap_action_types() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("invocation.txt");
        fs::write(&original, "semantic invocation")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let mut ctx = context(temp.path().to_path_buf());

        let listed = RecoverManager.execute_invocation(&ctx, "list", Some("."), &[])?;
        assert_eq!(listed.data.as_ref().unwrap()["total"], 1);
        assert_eq!(listed.data.as_ref().unwrap()["items"][0]["recovery_path"], recovery.display().to_string());

        ctx.dry_run = true;
        let planned = RecoverManager.execute_invocation(&ctx, "purge", Some("."), &[("all".into(), None)])?;
        assert_eq!(planned.data.as_ref().unwrap()["planned"], 1);
        assert!(recovery.exists());

        ctx.dry_run = false;
        let purged = RecoverManager.execute_invocation(&ctx, "purge", Some("."), &[("all".into(), None)])?;
        assert_eq!(purged.data.as_ref().unwrap()["removed"], 1);
        assert!(!recovery.exists());
        Ok(())
    }

    #[test]
    fn purge_requires_an_explicit_scope_and_yes_confirmation() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("keep.txt");
        fs::write(&original, "data")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let mut ctx = context(temp.path().to_path_buf());
        assert!(RecoverManager.execute(&ctx, args(RecoverAction::Purge { path: ".".into(), older_than: None, all: false, retention: false })).is_err());
        ctx.yes = false;
        assert!(RecoverManager.execute(&ctx, args(RecoverAction::Purge { path: ".".into(), older_than: None, all: true, retention: false })).is_err());
        assert!(recovery.exists());
        Ok(())
    }

    #[test]
    fn purge_dry_run_preserves_entries_and_real_purge_removes_them() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("remove.txt");
        fs::write(&original, "data")?;
        let recovery = crate::filesystem::delete::quarantine(&original)?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.dry_run = true;
        let planned = RecoverManager.execute(&ctx, args(RecoverAction::Purge { path: ".".into(), older_than: None, all: true, retention: false }))?;
        assert_eq!(planned.data.unwrap()["planned"], 1);
        assert!(recovery.exists());
        ctx.dry_run = false;
        let purged = RecoverManager.execute(&ctx, args(RecoverAction::Purge { path: ".".into(), older_than: None, all: true, retention: false }))?;
        assert_eq!(purged.data.unwrap()["removed"], 1);
        assert!(!recovery.exists());
        Ok(())
    }

    #[test]
    fn configured_retention_selects_only_expired_entries_and_requires_valid_config() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let old = temp.path().join(".bro-trash-1-1000000000-0-old.txt");
        let recent = temp.path().join(".bro-trash-1-4102444800000000000-0-recent.txt");
        fs::write(&old, "old")?;
        fs::write(&recent, "recent")?;
        let mut ctx = context(temp.path().to_path_buf());
        assert!(RecoverManager.execute(&ctx, args(RecoverAction::Purge {
            path: ".".into(), older_than: None, all: false, retention: true
        })).is_err());
        ctx.config.set_setting("recovery.retention_days", serde_json::Value::from(30))?;
        let report = RecoverManager.execute(&ctx, args(RecoverAction::Purge {
            path: ".".into(), older_than: None, all: false, retention: true
        }))?;
        assert_eq!(report.data.unwrap()["removed"], 1);
        assert!(!old.exists());
        assert!(recent.exists());
        Ok(())
    }

    #[test]
    fn retention_age_applies_to_legacy_names_that_still_encode_a_timestamp() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let legacy = temp.path().join(".bro-trash-123-1000000000-0");
        fs::write(&legacy, "legacy")?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.config.set_setting("recovery.retention_days", serde_json::Value::from(1))?;
        let report = RecoverManager.execute(&ctx, args(RecoverAction::Purge {
            path: ".".into(), older_than: None, all: false, retention: true
        }))?;
        assert_eq!(report.data.unwrap()["removed"], 1);
        assert!(!legacy.exists());
        Ok(())
    }

    #[test]
    fn recovery_scan_refuses_symlink_and_non_directory_roots() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let file = temp.path().join("file.txt");
        fs::write(&file, "x")?;
        let mut paths = Vec::new();
        assert!(walk_recovery(&file, &mut paths).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = temp.path().join("link");
            symlink(temp.path(), &link)?;
            assert!(walk_recovery(&link, &mut paths).is_err());
        }
        Ok(())
    }

    #[test]
    fn configured_retention_dry_run_does_not_remove_expired_entries() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let expired = temp.path().join(".bro-trash-1-1000000000-0-expired.txt");
        fs::write(&expired, "expired")?;
        let mut ctx = context(temp.path().to_path_buf());
        ctx.config.set_setting("recovery.retention_days", serde_json::Value::from(30))?;
        ctx.dry_run = true;
        let report = RecoverManager.execute(&ctx, args(RecoverAction::Purge {
            path: ".".into(), older_than: None, all: false, retention: true
        }))?;
        assert_eq!(report.data.unwrap()["planned"], 1);
        assert!(expired.exists());
        Ok(())
    }

    #[test]
    fn age_parser_rejects_zero_overflow_and_unknown_units() {
        assert!(parse_age("0d").is_err());
        assert!(parse_age("999999999999999999999d").is_err());
        assert!(parse_age("3months").is_err());
        assert_eq!(parse_age("2d").unwrap(), Duration::from_secs(172800));
    }

    #[test]
    fn timestamp_parser_handles_old_and_new_recovery_names() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let old = PathBuf::from(format!(".bro-trash-123-{now}-0"));
        let new = PathBuf::from(format!(".bro-trash-123-{now}-1-report-final.txt"));
        assert!(recovery_timestamp(&old).is_some());
        assert!(recovery_timestamp(&new).is_some());
        assert_eq!(original_name(&new).as_deref(), Some("report-final.txt"));
        assert_eq!(original_name(&old), None);
    }
}
