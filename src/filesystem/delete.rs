use std::fs;
use std::io;
use std::path::Path;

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
