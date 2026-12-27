use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;

pub fn create_new_file(path: &Path, force: bool) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let existed = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => true,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the target exists and is not a regular file",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };

    if existed && !force {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the file already exists; use --force to replace it",
        ));
    }

    let mut options = OpenOptions::new();
    options.write(true);

    if existed {
        options.truncate(true);
    } else {
        options.create_new(true);
    }

    options.open(path)?;
    Ok(())
}

pub fn create_new_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn creates_missing_parent_directories() -> io::Result<()> {
        let temp = tempdir()?;
        let target = temp.path().join("one").join("two").join("file.txt");

        create_new_file(&target, false)?;

        assert!(target.is_file());
        Ok(())
    }

    #[test]
    fn refuses_to_replace_an_existing_file_without_force() -> io::Result<()> {
        let temp = tempdir()?;
        let target = temp.path().join("file.txt");
        fs::write(&target, "original")?;

        let result = create_new_file(&target, false);

        assert_eq!(
            result.expect_err("existing file should be rejected").kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(target)?, "original");
        Ok(())
    }

    #[test]
    fn force_replaces_an_existing_file() -> io::Result<()> {
        let temp = tempdir()?;
        let target = temp.path().join("file.txt");
        fs::write(&target, "original")?;

        create_new_file(&target, true)?;

        assert_eq!(fs::read(&target)?, b"");
        Ok(())
    }

    #[test]
    fn force_does_not_replace_a_directory() -> io::Result<()> {
        let temp = tempdir()?;
        let target = temp.path().join("directory");
        fs::create_dir(&target)?;

        assert!(create_new_file(&target, true).is_err());
        assert!(target.is_dir());
        Ok(())
    }
}
