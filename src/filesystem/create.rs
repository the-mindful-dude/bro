use std::path::PathBuf;
use std::fs;
use std::io;

pub fn create_new_file(path: &std::path::Path) -> io::Result<()> {
    println!("creating file");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;

    Ok(())
}
