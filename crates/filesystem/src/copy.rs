use fs_extra::file;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Copies a file into a sibling staging file and commits it with a rename.
/// The previous destination remains untouched until the staged copy is complete.
pub fn copy_file_with_progress(
    source: &Path,
    destination: &Path,
    force: bool,
    mut on_progress: impl FnMut(u64, u64),
) -> anyhow::Result<u64> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    reject_symlink(destination)?;
    match fs::symlink_metadata(destination) {
        Ok(metadata) if !metadata.is_file() => {
            anyhow::bail!("destination is not a regular file: {}", destination.display());
        }
        Ok(_) if !force => {
            anyhow::bail!("destination already exists; use --force to replace it: {}", destination.display());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let staged = unique_sibling(destination, "copy-stage")?;
    let result = (|| -> anyhow::Result<u64> {
        let mut options = file::CopyOptions::new();
        options.overwrite = false;
        let copied = file::copy_with_progress(source, &staged, &options, |progress| {
            on_progress(progress.copied_bytes, progress.total_bytes);
        })?;
        commit_staged(&staged, destination)?;
        Ok(copied)
    })();

    if result.is_err() {
        let _ = remove_any(&staged);
    }
    result
}

/// Copies a directory as a complete staged tree, then swaps it into place.
/// Existing destination contents are copied into the stage first to preserve
/// the established merge semantics. Any source/destination conflict therefore
/// fails before the live destination is changed.
pub fn copy_dir_with_progress(
    source: &Path,
    destination: &Path,
    force: bool,
    mut on_progress: impl FnMut(u64, u64),
) -> anyhow::Result<u64> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    reject_symlink(destination)?;
    match fs::symlink_metadata(destination) {
        Ok(metadata) if !metadata.is_dir() => {
            anyhow::bail!("destination exists and is not a directory: {}", destination.display());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let staged = unique_sibling(destination, "copy-stage")?;
    fs::create_dir(&staged)?;
    let result = (|| -> anyhow::Result<u64> {
        let mut total_copied = 0u64;

        if destination.is_dir() {
            total_copied += copy_directory_contents(destination, &staged, true, &mut on_progress)?;
        }

        total_copied += copy_directory_contents(source, &staged, force, &mut on_progress)?;
        if destination.is_dir() {
            apply_directory_permissions(destination, &staged)?;
        }
        apply_directory_permissions(source, &staged)?;
        commit_staged(&staged, destination)?;
        Ok(total_copied)
    })();

    if result.is_err() {
        let _ = remove_any(&staged);
    }
    result
}

fn copy_directory_contents(
    source: &Path,
    destination: &Path,
    overwrite: bool,
    on_progress: &mut impl FnMut(u64, u64),
) -> anyhow::Result<u64> {
    let metadata = fs::symlink_metadata(source)?;
    let mut total_copied = 0u64;

    if metadata.file_type().is_symlink() {
        if fs::symlink_metadata(destination).is_ok() {
            if !overwrite {
                anyhow::bail!("destination already exists: {}", destination.display());
            }
            remove_any(destination)?;
        }
        let target = fs::read_link(source)?;
        create_symlink(&target, source, destination)?;
        return Ok(0);
    }

    if metadata.is_dir() {
        match fs::symlink_metadata(destination) {
            Ok(existing) if existing.is_dir() => {}
            Ok(_) if overwrite => {
                remove_any(destination)?;
                fs::create_dir_all(destination)?;
            }
            Ok(_) => anyhow::bail!("destination type conflicts with source directory: {}", destination.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(destination)?;
            }
            Err(error) => return Err(error.into()),
        }

        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let source_child = entry.path();
            let destination_child = destination.join(entry.file_name());
            total_copied += copy_directory_contents(
                &source_child,
                &destination_child,
                overwrite,
                on_progress,
            )?;
        }
        return Ok(total_copied);
    }

    match fs::symlink_metadata(destination) {
        Ok(existing) if existing.is_file() && !existing.file_type().is_symlink() => {
            if !overwrite {
                anyhow::bail!("destination already exists: {}", destination.display());
            }
            fs::remove_file(destination)?;
        }
        Ok(_) if overwrite => remove_any(destination)?,
        Ok(_) => anyhow::bail!("destination type conflicts with source file: {}", destination.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let mut options = file::CopyOptions::new();
    options.overwrite = false;
    total_copied += file::copy_with_progress(source, destination, &options, |progress| {
        on_progress(progress.copied_bytes, progress.total_bytes);
    })?;
    Ok(total_copied)
}

fn apply_directory_permissions(source: &Path, destination: &Path) -> anyhow::Result<()> {
    let source_metadata = fs::symlink_metadata(source)?;
    if !source_metadata.is_dir() {
        return Ok(());
    }
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_child = entry.path();
        let destination_child = destination.join(entry.file_name());
        apply_directory_permissions(&source_child, &destination_child)?;
    }
    fs::set_permissions(destination, source_metadata.permissions())?;
    Ok(())
}

#[cfg(unix)]
fn create_symlink(target: &Path, _source: &Path, destination: &Path) -> anyhow::Result<()> {
    std::os::unix::fs::symlink(target, destination)?;
    Ok(())
}

#[cfg(windows)]
fn create_symlink(target: &Path, source: &Path, destination: &Path) -> anyhow::Result<()> {
    if fs::metadata(source).is_ok_and(|metadata| metadata.is_dir()) {
        std::os::windows::fs::symlink_dir(target, destination)?;
    } else {
        std::os::windows::fs::symlink_file(target, destination)?;
    }
    Ok(())
}

fn commit_staged(staged: &Path, destination: &Path) -> anyhow::Result<()> {
    commit_staged_using(staged, destination, |from, to| fs::rename(from, to))
}

fn commit_staged_using(
    staged: &Path,
    destination: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    reject_symlink(destination)?;
    let backup = match fs::symlink_metadata(destination) {
        Ok(_) => Some(unique_sibling(destination, "copy-backup")?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };

    if let Some(backup_path) = backup.as_ref() {
        fs::rename(destination, backup_path).map_err(|error| {
            anyhow::anyhow!(
                "could not stage existing destination '{}': {error}",
                destination.display()
            )
        })?;
    }

    if let Err(error) = rename(staged, destination) {
        if let Some(backup_path) = backup.as_ref() {
            if let Err(restore_error) = fs::rename(backup_path, destination) {
                anyhow::bail!(
                    "could not install staged copy at '{}': {error}; could not restore previous destination from '{}': {restore_error}",
                    destination.display(),
                    backup_path.display()
                );
            }
        }
        return Err(anyhow::anyhow!(
            "could not install staged copy at '{}': {error}",
            destination.display()
        ));
    }

    if let Some(backup_path) = backup {
        remove_any(&backup_path).map_err(|error| {
            anyhow::anyhow!(
                "copy succeeded and the new destination is in place, but the previous destination backup '{}' could not be removed: {error}. Inspect it before deleting it.",
                backup_path.display()
            )
        })?;
    }
    Ok(())
}

fn unique_sibling(path: &Path, purpose: &str) -> anyhow::Result<PathBuf> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let name = path.file_name().ok_or_else(|| anyhow::anyhow!("path has no file name: {}", path.display()))?;
    for _ in 0..10_000 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".bro-{purpose}-{}-{sequence}-{}",
            std::process::id(),
            name.to_string_lossy()
        ));
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("could not reserve a temporary sibling path beside '{}'", path.display())
}

fn reject_symlink(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            anyhow::bail!("refusing to replace symbolic-link destination '{}'", path.display());
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn remove_any(path: &Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path)?,
        Ok(_) => fs::remove_file(path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn ignore_progress(_: u64, _: u64) {}

    #[test]
    fn copies_file_to_exact_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source.txt");
        let destination = temp.path().join("nested").join("destination.txt");
        fs::write(&source, "source contents")?;
        copy_file_with_progress(&source, &destination, false, ignore_progress)?;
        assert_eq!(fs::read_to_string(&destination)?, "source contents");
        assert_eq!(fs::read_to_string(source)?, "source contents");
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn refuses_to_overwrite_file_without_force() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source.txt");
        let destination = temp.path().join("destination.txt");
        fs::write(&source, "source")?;
        fs::write(&destination, "destination")?;
        assert!(copy_file_with_progress(&source, &destination, false, ignore_progress).is_err());
        assert_eq!(fs::read_to_string(destination)?, "destination");
        Ok(())
    }

    #[test]
    fn force_overwrites_existing_file_only_after_staging() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source.txt");
        let destination = temp.path().join("destination.txt");
        fs::write(&source, "new contents")?;
        fs::write(&destination, "old contents")?;
        copy_file_with_progress(&source, &destination, true, ignore_progress)?;
        assert_eq!(fs::read_to_string(destination)?, "new contents");
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn copies_directory_contents_recursively() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source");
        let nested = source.join("nested");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&nested)?;
        fs::write(source.join("root.txt"), "root")?;
        fs::write(nested.join("child.txt"), "child")?;
        copy_dir_with_progress(&source, &destination, false, ignore_progress)?;
        assert_eq!(fs::read_to_string(destination.join("root.txt"))?, "root");
        assert_eq!(fs::read_to_string(destination.join("nested/child.txt"))?, "child");
        assert!(!destination.join("source").exists());
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn directory_merge_conflict_leaves_entire_destination_unchanged() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&source)?;
        fs::create_dir_all(&destination)?;
        fs::write(source.join("same.txt"), "new")?;
        fs::write(source.join("new.txt"), "new file")?;
        fs::write(destination.join("same.txt"), "old")?;
        fs::write(destination.join("keep.txt"), "keep")?;

        assert!(copy_dir_with_progress(&source, &destination, false, ignore_progress).is_err());
        assert_eq!(fs::read_to_string(destination.join("same.txt"))?, "old");
        assert_eq!(fs::read_to_string(destination.join("keep.txt"))?, "keep");
        assert!(!destination.join("new.txt").exists());
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn forced_directory_merge_replaces_conflicts_and_preserves_unrelated_files() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        fs::create_dir_all(source.join("nested"))?;
        fs::create_dir_all(destination.join("nested"))?;
        fs::write(source.join("nested/new.txt"), "new")?;
        fs::write(destination.join("nested/new.txt"), "old")?;
        fs::write(destination.join("untouched.txt"), "keep")?;

        copy_dir_with_progress(&source, &destination, true, ignore_progress)?;
        assert_eq!(fs::read_to_string(destination.join("nested/new.txt"))?, "new");
        assert_eq!(fs::read_to_string(destination.join("untouched.txt"))?, "keep");
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn failed_staged_commit_restores_previous_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let staged = temp.path().join("staged.txt");
        let destination = temp.path().join("destination.txt");
        fs::write(&staged, "new")?;
        fs::write(&destination, "old")?;

        let result = commit_staged_using(&staged, &destination, |_, _| {
            Err(std::io::Error::other("simulated rename failure"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(destination)?, "old");
        assert_eq!(fs::read_to_string(staged)?, "new");
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn refuses_symbolic_link_destinations() -> anyhow::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir()?;
            let source = temp.path().join("source.txt");
            let real = temp.path().join("real.txt");
            let link = temp.path().join("link.txt");
            fs::write(&source, "new")?;
            fs::write(&real, "preserve")?;
            symlink(&real, &link)?;
            assert!(copy_file_with_progress(&source, &link, true, ignore_progress).is_err());
            assert_eq!(fs::read_to_string(real)?, "preserve");
        }
        Ok(())
    }

    #[test]
    fn failed_file_staging_keeps_existing_destination_and_cleans_partial_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("missing-source");
        let destination = temp.path().join("destination.txt");
        fs::write(&destination, "original")?;

        assert!(copy_file_with_progress(&source, &destination, true, ignore_progress).is_err());
        assert_eq!(fs::read_to_string(&destination)?, "original");
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn failed_directory_commit_restores_the_complete_previous_tree() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let staged = temp.path().join("staged");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&staged)?;
        fs::create_dir_all(destination.join("nested"))?;
        fs::write(staged.join("new.txt"), "new")?;
        fs::write(destination.join("nested/old.txt"), "old")?;

        let result = commit_staged_using(&staged, &destination, |_, _| {
            Err(std::io::Error::other("simulated directory swap failure"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(destination.join("nested/old.txt"))?, "old");
        assert!(!destination.join("new.txt").exists());
        assert!(staged.join("new.txt").is_file());
        assert_no_staging_artifacts(temp.path())?;
        Ok(())
    }

    #[test]
    fn directory_copy_rejects_destination_symlinks_without_touching_the_target() -> anyhow::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let temp = tempdir()?;
            let source = temp.path().join("source");
            let real = temp.path().join("real");
            let link = temp.path().join("link");
            fs::create_dir_all(&source)?;
            fs::create_dir_all(&real)?;
            fs::write(real.join("preserve.txt"), "preserve")?;
            symlink(&real, &link)?;
            assert!(copy_dir_with_progress(&source, &link, true, ignore_progress).is_err());
            assert_eq!(fs::read_to_string(real.join("preserve.txt"))?, "preserve");
        }
        Ok(())
    }

    fn assert_no_staging_artifacts(root: &Path) -> anyhow::Result<()> {
        let count = fs::read_dir(root)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".bro-copy-"))
            .count();
        assert_eq!(count, 0, "staging or backup artifacts should be cleaned");
        Ok(())
    }
}
