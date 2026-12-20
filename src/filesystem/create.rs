use std::fs;
use std::io;
use std::path;
use std::path::PathBuf;

pub fn create_new_file(path: &path::Path) -> io::Result<()> {
    println!("creating file");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;

    Ok(())
}

pub fn create_new_dir(path: &path::Path) -> io::Result<()> {
    println!("creating dir");
    fs::create_dir_all(path)?;

    Ok(())
}
