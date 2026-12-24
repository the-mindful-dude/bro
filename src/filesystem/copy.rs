use fs_extra::{dir, file};
use std::fs;
use std::path::Path;

pub fn copy_file_with_progress(
    source: &Path,
    destination: &Path,
    force: bool,
    mut on_progress: impl FnMut(u64, u64),
) -> fs_extra::error::Result<u64> {
    if let Some(parent) = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let mut options = file::CopyOptions::new();
    options.overwrite = force;

    file::copy_with_progress(source, destination, &options, |progress| {
        on_progress(progress.copied_bytes, progress.total_bytes);
    })
}

pub fn copy_dir_with_progress(
    source: &Path,
    destination: &Path,
    force: bool,
    mut on_progress: impl FnMut(u64, u64),
) -> fs_extra::error::Result<u64> {
    if let Some(parent) = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    fs::create_dir_all(destination)?;

    let mut options = dir::CopyOptions::new();
    options.overwrite = force;
    options.copy_inside = true;
    options.content_only = true;

    dir::copy_with_progress(source, destination, &options, |progress| {
        on_progress(progress.copied_bytes, progress.total_bytes);
        dir::TransitProcessResult::ContinueOrAbort
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn ignore_progress(_: u64, _: u64) {}

    #[test]
    fn copies_file_to_exact_destination() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source.txt");
        let destination = temp.path().join("nested").join("destination.txt");

        fs::write(&source, "source contents")?;
        copy_file_with_progress(&source, &destination, false, ignore_progress)?;

        assert_eq!(
            fs::read_to_string(destination)?,
            "source contents"
        );
        assert_eq!(fs::read_to_string(source)?, "source contents");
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
    fn force_overwrites_existing_file() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let source = temp.path().join("source.txt");
        let destination = temp.path().join("destination.txt");

        fs::write(&source, "new contents")?;
        fs::write(&destination, "old contents")?;
        copy_file_with_progress(&source, &destination, true, ignore_progress)?;

        assert_eq!(fs::read_to_string(destination)?, "new contents");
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
        assert_eq!(
            fs::read_to_string(destination.join("nested").join("child.txt"))?,
            "child"
        );
        assert!(!destination.join("source").exists());
        Ok(())
    }
}
