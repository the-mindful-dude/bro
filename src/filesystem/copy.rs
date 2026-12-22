use fs_extra::dir::{self, CopyOptions};
use fs_extra::file;
use std::fs;
use std::path::Path;

pub fn copy(
    src: impl AsRef<Path>,
    dst: impl AsRef<Path>,
    force: bool,
) -> fs_extra::error::Result<u64> {
    let src = src.as_ref();
    let dst = dst.as_ref();

    if !src.exists() {
        return Err(fs_extra::error::Error::new(
            fs_extra::error::ErrorKind::NotFound,
            &format!("Source path does not exist: {}", src.display()),
        ));
    }

    // Check raw string for trailing slash (e.g. "dest/dir/")
    let dst_str = dst.to_string_lossy();
    let has_trailing_slash = dst_str.ends_with('/') || dst_str.ends_with('\\');

    // --- CASE 1: Source is a FILE ---
    if src.is_file() {
        // Destination is a directory if:
        // 1. It already exists on disk as a directory
        // 2. It ends with `/` or `\`
        // 3. It doesn't exist yet and has no file extension (like `root.join("destination").join("dir")`)
        let treat_dst_as_dir =
            dst.is_dir() || has_trailing_slash || (!dst.exists() && dst.extension().is_none());

        let final_dst = if treat_dst_as_dir {
            fs::create_dir_all(dst)?;
            let file_name = src.file_name().ok_or_else(|| {
                fs_extra::error::Error::new(
                    fs_extra::error::ErrorKind::InvalidFileName,
                    "Source file has no valid filename",
                )
            })?;
            dst.join(file_name)
        } else {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            dst.to_path_buf()
        };

        let mut file_options = file::CopyOptions::new();
        file_options.overwrite = force;
        return file::copy(src, final_dst, &file_options);
    }

    // --- CASE 2: Source is a DIRECTORY ---
    if src.is_dir() {
        if dst.is_file() {
            return Err(fs_extra::error::Error::new(
                fs_extra::error::ErrorKind::AlreadyExists,
                "Cannot copy a directory onto an existing file",
            ));
        }

        fs::create_dir_all(dst)?;

        let mut dir_options = CopyOptions::new();
        dir_options.overwrite = force;
        dir_options.copy_inside = true;
        dir_options.content_only = true; // Copy contents of `src` directly into `dst` (avoids dst/src/)

        return dir::copy(src, dst, &dir_options);
    }

    Err(fs_extra::error::Error::new(
        fs_extra::error::ErrorKind::Other,
        "Unsupported source path type",
    ))
}

#[cfg(test)]
mod test {
    use super::*;
    use anyhow;
    use std::fs;
    use tempfile;

    #[test]
    fn test_copy_file_to_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();

        let source = root.join("source.txt");
        let destination = root.join("destination.txt");

        fs::write(&source, "The normal text")?;
        copy(&source, &destination, true)?;

        assert_eq!(fs::read(&source)?, fs::read(&destination)?);
        Ok(())
    }

    #[test]
    fn test_copy_file_to_directory() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();

        let source = root.join("source.txt");
        let destination = root.join("destination").join("dir");

        fs::write(&source, "Test Content!")?;
        copy(&source, &destination, true)?;

        assert_eq!(
            fs::read_to_string(&source)?,
            fs::read_to_string(destination.join("source.txt"))?
        );
        assert!(destination.is_dir());
        Ok(())
    }

    #[test]
    fn test_copy_dir_to_dir_without_nesting() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();

        let src_dir = root.join("target");
        let nested = src_dir.join("nested");
        fs::create_dir_all(&nested)?;
        fs::write(src_dir.join("a.txt"), "file a")?;
        fs::write(nested.join("b.txt"), "file b")?;

        let dst_dir = root.join("source");
        copy(&src_dir, &dst_dir, true)?;

        // Contents land directly inside `source/`, NOT `source/target/`
        assert_eq!(fs::read_to_string(dst_dir.join("a.txt"))?, "file a");
        assert_eq!(
            fs::read_to_string(dst_dir.join("nested").join("b.txt"))?,
            "file b"
        );
        assert!(!dst_dir.join("target").exists());

        Ok(())
    }
}
