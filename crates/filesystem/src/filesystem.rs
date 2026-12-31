use std::fs;
use std::io;
use std::path::Path;

pub fn path_exist(path: &Path) -> io::Result<bool> {
    fs::exists(path)
}
