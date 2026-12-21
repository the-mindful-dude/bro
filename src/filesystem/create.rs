use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;

/// Create a new file and any missing parent directories.
///
/// Existing files are rejected unless `force` is true. With force enabled,
/// an existing file is truncated and replaced.
pub fn create_new_file(path: &Path, force: bool) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let mut options = OpenOptions::new();
    options.write(true);

    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }

    options.open(path)?;
    Ok(())
}

/// Create a directory and any missing parent directories.
pub fn create_new_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}
