use crate::app::context::AppContext;
use crate::output::{filesystem::{ResourceRef, ResourceType}, report::CommandReport};
use crate::utils::diagnostics::format_error;
use anyhow::{Context, bail};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::{fs, path::{Path, PathBuf}};

#[derive(Debug, Args)]
pub(crate) struct MoveArgs {
    #[command(subcommand)] action: Option<MoveCommands>,
    #[arg(value_name = "PATH", num_args = 1..)] paths: Vec<PathBuf>,
    #[arg(short, long, value_name = "DESTINATION")] to: Option<PathBuf>,
}
#[derive(Debug, Subcommand)]
enum MoveCommands {
    File { #[arg(required = true, num_args = 1..)] sources: Vec<PathBuf>, #[arg(short, long, value_name = "DESTINATION")] to: PathBuf },
    Dir { source: PathBuf, #[arg(short, long, value_name = "DESTINATION")] to: PathBuf },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind { File, Directory }
impl Kind { fn label(self) -> &'static str { match self { Self::File => "file", Self::Directory => "directory" } } }
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status { Moved, Planned, Failed }
#[derive(Debug, Serialize)]
struct Item { source: String, resource_type: Option<Kind>, destination: Option<String>, status: Status, error: Option<String> }
#[derive(Debug, Serialize)]
struct Data { resource_type: String, total: usize, succeeded: usize, failed: usize, items: Vec<Item> }

impl MoveArgs {
    pub(crate) fn into_provider_request(self, context: &AppContext) -> anyhow::Result<bro::provider::OperationRequest> {
        let (sources, destination, kind) = match self.action {
            Some(MoveCommands::File { sources, to }) => (sources, to, Some("file")),
            Some(MoveCommands::Dir { source, to }) => (vec![source], to, Some("directory")),
            None => match self.to {
                Some(destination) if !self.paths.is_empty() => (self.paths, destination, None),
                Some(_) => anyhow::bail!("provide at least one source path before --to"),
                None if self.paths.len() == 2 => {
                    let mut paths = self.paths.into_iter();
                    (vec![paths.next().expect("length checked")], paths.next().expect("length checked"), None)
                }
                None => anyhow::bail!("use 'bro move <SOURCE> <DESTINATION>' for one source, or provide --to/-t when moving multiple sources"),
            },
        };
        let inputs = sources.into_iter().map(|source| {
            let path = context.resolve_path(source);
            let metadata = fs::symlink_metadata(&path)
                .with_context(|| format!("could not inspect source '{}'", path.display()))?;
            let kind = if metadata.file_type().is_dir() { "directory" } else { "file" };
            Ok(bro::resource::ResourceDescriptor::new(
                path.to_string_lossy().into_owned(), kind, Some(path.to_string_lossy().into_owned())
            )?.with_provider("filesystem"))
        }).collect::<anyhow::Result<Vec<_>>>()?;
        let mut request = bro::provider::OperationRequest::new(bro::provider::OperationKind::Move)
            .with_inputs(inputs)
            .with_parameter("destination", context.resolve_path(destination).to_string_lossy().into_owned());
        if let Some(kind) = kind { request = request.with_parameter("kind", kind); }
        Ok(request)
    }
}

pub(crate) struct MoveManager;
impl MoveManager {
    pub(crate) fn execute(&self, ctx: &AppContext, args: MoveArgs) -> anyhow::Result<CommandReport> {
        match args.action {
            Some(MoveCommands::File { sources, to }) => self.move_many(ctx, sources, to, Some(Kind::File)),
            Some(MoveCommands::Dir { source, to }) => self.move_many(ctx, vec![source], to, Some(Kind::Directory)),
            None => match args.to {
                Some(to) => self.move_many(ctx, args.paths, to, None),
                None if args.paths.len() == 2 => { let mut p = args.paths.into_iter(); let source = p.next().context("missing source path")?; let target = p.next().context("missing destination path")?; self.move_many(ctx, vec![source], target, None) }
                None => bail!("use 'bro move <SOURCE> <DESTINATION>' for one source, or provide --to/-t when moving multiple sources"),
            }
        }
    }

    pub(crate) fn execute_provider(
        &self,
        ctx: &AppContext,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        expected: Option<ResourceType>,
    ) -> anyhow::Result<CommandReport> {
        let expected = expected.map(|kind| match kind {
            ResourceType::File => Kind::File,
            ResourceType::Directory => Kind::Directory,
        });
        self.move_many(ctx, sources, destination, expected)
    }

    pub(crate) fn execute_pipeline(&self, ctx: &AppContext, sources: Vec<PathBuf>, destination: PathBuf) -> anyhow::Result<CommandReport> {
        self.move_many(ctx, sources, destination, None)
    }

    fn move_many(&self, ctx: &AppContext, sources: Vec<PathBuf>, destination: PathBuf, expected: Option<Kind>) -> anyhow::Result<CommandReport> {
        if sources.is_empty() { bail!("provide at least one source path"); }
        let destination = ctx.resolve_path(destination);
        let multiple = sources.len() > 1;
        if multiple {
            match fs::symlink_metadata(&destination) {
                Ok(m) if !m.file_type().is_dir() => bail!("destination for multiple sources must be a directory: {}", destination.display()),
                Ok(_) => {},
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
                Err(e) => return Err(e.into()),
            }
        }
        // Validate every source and destination before moving the first resource.
        preflight_move_batch(ctx, &sources, &destination, multiple, expected)
            .map_err(|error| anyhow::anyhow!(format_error(&error)))?;

        let mut report = CommandReport::empty();
        let mut items = Vec::new();
        let (mut succeeded, mut failed) = (0usize, 0usize);
        let mut kinds: Vec<&str> = Vec::new();
        for input in sources {
            let source = ctx.resolve_path(input);
            match self.move_one(ctx, &source, &destination, multiple, expected) {
                Ok((kind, target, status)) => {
                    kinds.push(kind.label()); succeeded += 1;
                    match status { Status::Moved => report.success(format!("Moved {} to {}", source.display(), target.display())), Status::Planned => report.info(format!("Would move {} to {}", source.display(), target.display())), Status::Failed => unreachable!() }
                    items.push(Item { source: source.display().to_string(), resource_type: Some(kind), destination: Some(target.display().to_string()), status, error: None });
                }
                Err(e) => {
                    failed += 1; let message = format_error(&e);
                    report.error(format!("Could not move {}: {message}", source.display()));
                    items.push(Item { source: source.display().to_string(), resource_type: expected, destination: None, status: Status::Failed, error: Some(message) });
                }
            }
        }
        kinds.sort_unstable(); kinds.dedup();
        let resource_type = expected.map(Kind::label).map(str::to_string).unwrap_or_else(|| if kinds.len() == 1 { kinds[0].to_string() } else if kinds.is_empty() { "unknown".into() } else { "mixed".into() });
        report.output = Some(crate::output::filesystem::output(items.iter().filter_map(|item| {
            if !matches!(item.status, Status::Moved | Status::Planned) { return None; }
            let path = item.destination.as_ref()?;
            let resource_type = match item.resource_type? {
                Kind::File => ResourceType::File,
                Kind::Directory => ResourceType::Directory,
            };
            Some(ResourceRef::new(PathBuf::from(path), resource_type))
        })));
        report.data = Some(serde_json::to_value(Data { resource_type, total: items.len(), succeeded, failed, items })?);
        Ok(report)
    }

    fn move_one(&self, ctx: &AppContext, source: &Path, destination: &Path, multiple: bool, expected: Option<Kind>) -> anyhow::Result<(Kind, PathBuf, Status)> {
        let meta = fs::symlink_metadata(source).with_context(|| format!("could not inspect source '{}'", source.display()))?;
        let kind = if meta.file_type().is_file() { Kind::File } else if meta.file_type().is_dir() { Kind::Directory } else { bail!("source must be a regular file or directory: {}", source.display()) };
        if let Some(expected) = expected { if expected != kind { bail!("expected a {} source, but '{}' is a {}", expected.label(), source.display(), kind.label()); } }
        let name = source.file_name().context("source path has no name")?;
        let target = if multiple || is_directory_destination(destination) { destination.join(name) } else { destination.to_path_buf() };
        let canonical_source = fs::canonicalize(source)?;
        let canonical_target = canonicalize_candidate(&target)?;
        if canonical_source == canonical_target {
            bail!("source and destination resolve to the same path");
        }
        if kind == Kind::Directory && canonical_target.starts_with(&canonical_source) {
            bail!("cannot move a directory into one of its descendants");
        }
        match fs::symlink_metadata(&target) {
            Ok(m) if m.file_type().is_symlink() => bail!("destination is a symbolic link: {}", target.display()),
            Ok(m) if (kind == Kind::File && !m.is_file()) || (kind == Kind::Directory && !m.is_dir()) => bail!("destination has an incompatible type: {}", target.display()),
            Ok(_) if !ctx.force => bail!("destination already exists; use --force to replace it: {}", target.display()),
            Ok(_) => {
                if ctx.dry_run {
                    return Ok((kind, target, Status::Planned));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(e.into()),
        }
        if ctx.dry_run { return Ok((kind, target, Status::Planned)); }
        if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
        move_with_destination_backup(source, &target)
            .with_context(|| format!("could not move '{}' to '{}'", source.display(), target.display()))?;
        Ok((kind, target, Status::Moved))
    }
}


fn move_with_destination_backup(source: &Path, target: &Path) -> anyhow::Result<()> {
    move_with_destination_backup_using(source, target, |from, to| fs::rename(from, to))
}

fn move_with_destination_backup_using(
    source: &Path,
    target: &Path,
    rename_source: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    let backup = match fs::symlink_metadata(target) {
        Ok(_) => Some(backup_destination(target)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("could not inspect existing destination '{}'", target.display())),
    };
    if let Some(backup_path) = backup.as_ref() {
        fs::rename(target, backup_path)
            .with_context(|| format!("could not stage existing destination '{}' for safe replacement", target.display()))?;
    }
    if let Err(error) = rename_source(source, target) {
        if let Some(backup_path) = backup.as_ref() {
            if let Err(restore_error) = fs::rename(backup_path, target) {
                bail!(
                    "could not move '{}' to '{}': {error}; additionally, could not restore the previous destination from '{}': {restore_error}",
                    source.display(), target.display(), backup_path.display()
                );
            }
        }
        return Err(error).with_context(|| format!(
            "could not move '{}' to '{}'; cross-filesystem moves are not supported yet",
            source.display(), target.display()
        ));
    }
    if let Some(backup_path) = backup {
        let backup_metadata = fs::symlink_metadata(&backup_path)
            .with_context(|| format!("move succeeded, but could not inspect the previous destination backup '{}'; the new destination is in place", backup_path.display()))?;
        let cleanup = if backup_metadata.is_dir() {
            fs::remove_dir_all(&backup_path)
        } else {
            fs::remove_file(&backup_path)
        };
        cleanup.with_context(|| format!(
            "move succeeded and the new destination is in place, but could not remove the previous destination backup '{}'; inspect or remove that backup after verifying its contents",
            backup_path.display()
        ))?;
    }
    Ok(())
}

fn preflight_move_batch(
    ctx: &AppContext,
    sources: &[PathBuf],
    destination: &Path,
    multiple: bool,
    expected: Option<Kind>,
) -> anyhow::Result<()> {
    let mut destinations: std::collections::HashMap<PathBuf, PathBuf> = std::collections::HashMap::new();
    let source_paths: std::collections::HashSet<PathBuf> = sources.iter()
        .map(|path| ctx.resolve_path(path))
        .map(fs::canonicalize)
        .collect::<std::io::Result<_>>()?;
    for input in sources {
        let source = ctx.resolve_path(input);
        let metadata = fs::symlink_metadata(&source)
            .with_context(|| format!("could not inspect source '{}'", source.display()))?;
        let kind = if metadata.file_type().is_file() { Kind::File }
            else if metadata.file_type().is_dir() { Kind::Directory }
            else { bail!("source must be a regular file or directory: {}", source.display()) };
        if let Some(expected) = expected {
            if expected != kind {
                bail!("expected a {} source, but '{}' is a {}", expected.label(), source.display(), kind.label());
            }
        }
        let name = source.file_name().context("source path has no name")?;
        let target = if multiple || is_directory_destination(destination) {
            destination.join(name)
        } else {
            destination.to_path_buf()
        };
        let canonical_source = fs::canonicalize(&source)?;
        let canonical_target = canonicalize_candidate(&target)?;
        if canonical_source == canonical_target {
            bail!("source and destination resolve to the same path: {}", source.display());
        }
        if kind == Kind::Directory && canonical_target.starts_with(&canonical_source) {
            bail!("cannot move a directory into one of its descendants: {}", target.display());
        }
        if source_paths.contains(&canonical_target) {
            bail!(
                "destination '{}' is also a source in this batch; batch moves do not support swaps or overlapping source/destination paths",
                target.display()
            );
        }
        if let Some(previous) = destinations.insert(canonical_target.clone(), source.clone()) {
            bail!(
                "batch sources '{}' and '{}' resolve to the same destination '{}'",
                previous.display(), source.display(), target.display()
            );
        }
        match fs::symlink_metadata(&target) {
            Ok(existing) if existing.file_type().is_symlink() =>
                bail!("destination is a symbolic link: {}", target.display()),
            Ok(existing) if (kind == Kind::File && !existing.is_file()) || (kind == Kind::Directory && !existing.is_dir()) =>
                bail!("destination has an incompatible type: {}", target.display()),
            Ok(_) if !ctx.force =>
                bail!("destination already exists; use --force to replace it: {}", target.display()),
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn backup_destination(target: &Path) -> anyhow::Result<PathBuf> {
    let parent = target.parent().context("destination has no parent directory")?;
    let name = target.file_name().context("destination has no file name")?.to_string_lossy();
    for attempt in 0..1000u32 {
        let candidate = parent.join(format!(".bro-backup-{name}-{}-{attempt}", std::process::id()));
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    bail!("could not reserve a temporary backup name beside '{}'", target.display())
}

fn is_directory_destination(path: &Path) -> bool { if path.is_dir() { return true; } let s = path.as_os_str().to_string_lossy(); s.ends_with('/') || s.ends_with('\\') }
fn canonicalize_candidate(path: &Path) -> anyhow::Result<PathBuf> {
    let mut candidate = path.to_path_buf(); let mut missing = Vec::new();
    loop {
        match fs::canonicalize(&candidate) {
            Ok(mut resolved) => { for part in missing.iter().rev() { resolved.push(part); } return Ok(resolved); }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { let name = candidate.file_name().context("destination path has no existing ancestor")?; missing.push(name.to_os_string()); if !candidate.pop() { bail!("could not resolve destination: {}", path.display()); } }
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*; use crate::utils::ui::Ui; use tempfile::tempdir;
    fn ctx(cwd: PathBuf) -> AppContext { AppContext { cwd, config_path: None, config: crate::config::ConfigFile::default(), env: Default::default(), verbose: false, quiet: true, force: false, recursive: false, yes: true, json: false, dry_run: false, excludes: vec![], exclude_defaults: false, ui: Ui::new(true, false) } }
    #[test] fn moves_file_to_exact_path() -> anyhow::Result<()> {
        let t = tempdir()?; fs::write(t.path().join("a"), "value")?;
        let r = MoveManager.execute(&ctx(t.path().to_path_buf()), MoveArgs { action: None, paths: vec!["a".into(), "b".into()], to: None })?;
        assert_eq!(r.exit_code, 0); assert!(!t.path().join("a").exists()); assert_eq!(fs::read_to_string(t.path().join("b"))?, "value"); Ok(())
    }
    #[test] fn moves_multiple_sources_into_directory() -> anyhow::Result<()> {
        let t = tempdir()?; fs::write(t.path().join("a"), "a")?; fs::write(t.path().join("b"), "b")?;
        let r = MoveManager.execute(&ctx(t.path().to_path_buf()), MoveArgs { action: None, paths: vec!["a".into(), "b".into()], to: Some("dest/".into()) })?;
        assert_eq!(r.exit_code, 0); assert!(t.path().join("dest/a").is_file()); assert!(t.path().join("dest/b").is_file()); assert_eq!(r.output.as_ref().unwrap().items.len(), 2); Ok(())
    }
    #[test] fn rejects_move_directory_into_itself() -> anyhow::Result<()> {
        let t = tempdir()?; fs::create_dir(t.path().join("src"))?;
        let error = MoveManager.execute(&ctx(t.path().to_path_buf()), MoveArgs { action: None, paths: vec!["src/".into(), "src/child/".into()], to: None })
            .expect_err("moving a directory into itself must be rejected");
        assert!(error.to_string().contains("descendants"));
        assert!(t.path().join("src").is_dir()); Ok(())
    }
    #[test]
    fn refuses_to_move_a_file_onto_itself_even_with_force() -> anyhow::Result<()> {
        let t = tempdir()?;
        fs::write(t.path().join("same"), "keep")?;
        let mut context = ctx(t.path().to_path_buf());
        context.force = true;
        let error = MoveManager.execute(&context, MoveArgs {
            action: None,
            paths: vec!["same".into(), "same".into()],
            to: None,
        }).expect_err("self-move must be rejected");
        assert!(error.to_string().contains("same path"));
        assert_eq!(fs::read_to_string(t.path().join("same"))?, "keep");
        Ok(())
    }


    #[test]
    fn move_conflicts_include_safe_recovery_guidance_and_preserve_both_files() -> anyhow::Result<()> {
        let t = tempdir()?;
        fs::write(t.path().join("source.txt"), "source")?;
        fs::write(t.path().join("destination.txt"), "destination")?;
        let error = MoveManager.execute(
            &ctx(t.path().to_path_buf()),
            MoveArgs {
                action: None,
                paths: vec!["source.txt".into(), "destination.txt".into()],
                to: None,
            },
        ).expect_err("existing destination must reject a batch without force");
        assert!(error.to_string().contains("help:"));
        assert!(error.to_string().contains("--force"));
        assert_eq!(fs::read_to_string(t.path().join("source.txt"))?, "source");
        assert_eq!(fs::read_to_string(t.path().join("destination.txt"))?, "destination");
        Ok(())
    }


    #[test]
    fn batch_conflict_is_detected_before_any_source_is_moved() -> anyhow::Result<()> {
        let t = tempdir()?;
        fs::create_dir_all(t.path().join("dest"))?;
        fs::write(t.path().join("a.txt"), "first")?;
        fs::write(t.path().join("b.txt"), "second")?;
        fs::write(t.path().join("dest/b.txt"), "preserve")?;
        let result = MoveManager.execute(
            &ctx(t.path().to_path_buf()),
            MoveArgs {
                action: None,
                paths: vec!["a.txt".into(), "b.txt".into()],
                to: Some("dest/".into()),
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(t.path().join("a.txt"))?, "first");
        assert_eq!(fs::read_to_string(t.path().join("b.txt"))?, "second");
        assert_eq!(fs::read_to_string(t.path().join("dest/b.txt"))?, "preserve");
        assert!(!t.path().join("dest/a.txt").exists());
        Ok(())
    }

    #[test]
    fn force_move_replaces_destination_without_leaving_backup_artifacts() -> anyhow::Result<()> {
        let t = tempdir()?;
        fs::write(t.path().join("source.txt"), "new")?;
        fs::write(t.path().join("destination.txt"), "old")?;
        let mut context = ctx(t.path().to_path_buf());
        context.force = true;
        let report = MoveManager.execute(
            &context,
            MoveArgs {
                action: None,
                paths: vec!["source.txt".into(), "destination.txt".into()],
                to: None,
            },
        )?;
        assert_eq!(report.exit_code, 0);
        assert!(!t.path().join("source.txt").exists());
        assert_eq!(fs::read_to_string(t.path().join("destination.txt"))?, "new");
        let leftovers = fs::read_dir(t.path())?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".bro-backup-"))
            .count();
        assert_eq!(leftovers, 0);
        Ok(())
    }

    #[test]
    fn duplicate_batch_destinations_are_rejected_without_moving_sources() -> anyhow::Result<()> {
        let t = tempdir()?;
        fs::create_dir_all(t.path().join("one"))?;
        fs::create_dir_all(t.path().join("two"))?;
        fs::create_dir_all(t.path().join("dest"))?;
        fs::write(t.path().join("one/shared.txt"), "one")?;
        fs::write(t.path().join("two/shared.txt"), "two")?;
        let result = MoveManager.execute(
            &ctx(t.path().to_path_buf()),
            MoveArgs {
                action: None,
                paths: vec!["one/shared.txt".into(), "two/shared.txt".into()],
                to: Some("dest/".into()),
            },
        );
        assert!(result.is_err());
        assert!(t.path().join("one/shared.txt").is_file());
        assert!(t.path().join("two/shared.txt").is_file());
        assert!(!t.path().join("dest/shared.txt").exists());
        Ok(())
    }


    #[test]
    fn failed_replacement_move_restores_previous_destination() -> anyhow::Result<()> {
        let t = tempdir()?;
        let source = t.path().join("source.txt");
        let target = t.path().join("destination.txt");
        fs::write(&source, "source remains")?;
        fs::write(&target, "old destination")?;
        let result = move_with_destination_backup_using(&source, &target, |_, _| {
            Err(std::io::Error::other("simulated cross-device rename failure"))
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cross-filesystem"));
        assert_eq!(fs::read_to_string(&source)?, "source remains");
        assert_eq!(fs::read_to_string(&target)?, "old destination");
        let backups = fs::read_dir(t.path())?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".bro-backup-"))
            .count();
        assert_eq!(backups, 0);
        Ok(())
    }

}
