use std::{
    fs,
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static QUARANTINE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn delete_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

pub fn delete_dir(path: &Path, recursive: bool) -> io::Result<()> {
    if recursive {
        fs::remove_dir_all(path)
    } else {
        fs::remove_dir(path)
    }
}

/// Move a resource to a uniquely named sibling path instead of destroying it.
/// The rename stays on the same filesystem and can be reversed with `bro restore`.
pub fn quarantine(path: &Path) -> io::Result<PathBuf> {
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    for _ in 0..10_000 {
        let sequence = QUARANTINE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let original_name = path.file_name().and_then(|value| value.to_str()).unwrap_or("resource");
        let candidate = parent.join(format!(
            ".bro-trash-{}-{nonce}-{sequence}-{original_name}",
            std::process::id()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::rename(path, &candidate)?;
        return Ok(candidate);
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "could not reserve a unique recovery path"))
}

/// Recover the original sibling path encoded in a current quarantine name.
/// Legacy quarantine names do not contain a basename and return None.
pub fn original_path(source: &Path) -> Option<PathBuf> {
    let name = source.file_name()?.to_str()?.strip_prefix(".bro-trash-")?;
    let mut parts = name.splitn(3, '-');
    let _pid = parts.next()?.parse::<u32>().ok()?;
    let _timestamp = parts.next()?.parse::<u128>().ok()?;
    let sequence_and_name = parts.next()?;
    let (sequence, original_name) = sequence_and_name.split_once('-')?;
    sequence.parse::<u64>().ok()?;
    if original_name.is_empty() { return None; }
    Some(source.parent()?.join(original_name))
}

/// Restore a quarantined resource. The original path must not already exist.
pub fn restore_quarantined(source: &Path, destination: &Path) -> io::Result<()> {
    let name = source.file_name().and_then(|value| value.to_str()).unwrap_or_default();
    if !name.starts_with(".bro-trash-") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "restore source is not a bro recovery path"));
    }
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "restore destination already exists")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::rename(source, destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn quarantine_moves_file_without_losing_contents_and_restore_recovers_it() -> io::Result<()> {
        let temp = tempdir()?;
        let original = temp.path().join("notes.txt");
        fs::write(&original, "recover me")?;
        let recovery = quarantine(&original)?;
        assert!(!original.exists());
        assert_eq!(fs::read_to_string(&recovery)?, "recover me");
        restore_quarantined(&recovery, &original)?;
        assert_eq!(fs::read_to_string(original)?, "recover me");
        assert!(!recovery.exists());
        Ok(())
    }

    #[test]
    fn quarantine_preserves_directory_trees_and_symlinks() -> io::Result<()> {
        let temp = tempdir()?;
        let directory = temp.path().join("cache");
        fs::create_dir_all(directory.join("nested"))?;
        fs::write(directory.join("nested/data.bin"), "payload")?;
        let recovery = quarantine(&directory)?;
        assert_eq!(fs::read_to_string(recovery.join("nested/data.bin"))?, "payload");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let target = temp.path().join("target.txt");
            let link = temp.path().join("link.txt");
            fs::write(&target, "target")?;
            symlink(&target, &link)?;
            let recovered_link = quarantine(&link)?;
            assert!(fs::symlink_metadata(&recovered_link)?.file_type().is_symlink());
            assert_eq!(fs::read_to_string(target)?, "target");
        }
        Ok(())
    }

    #[test]
    fn original_path_is_decoded_for_new_names_and_legacy_names_are_unknown() -> io::Result<()> {
        let parent = Path::new("/workspace");
        assert_eq!(original_path(&parent.join(".bro-trash-123-456789-7-report-final.txt")), Some(parent.join("report-final.txt")));
        assert_eq!(original_path(&parent.join(".bro-trash-123-456789-7")), None);
        assert_eq!(original_path(&parent.join(".bro-trash-123-456789-7-")), None);
        assert_eq!(original_path(&parent.join(".bro-trash-invalid-456789-7-file")), None);
        Ok(())
    }

    #[test]
    fn restore_refuses_non_quarantine_sources_and_existing_destinations() -> io::Result<()> {
        let temp = tempdir()?;
        let ordinary = temp.path().join("ordinary.txt");
        let destination = temp.path().join("destination.txt");
        fs::write(&ordinary, "ordinary")?;
        fs::write(&destination, "existing")?;
        assert_eq!(restore_quarantined(&ordinary, &destination).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let recovery = quarantine(&ordinary)?;
        assert_eq!(restore_quarantined(&recovery, &destination).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert!(recovery.exists());
        Ok(())
    }
}
