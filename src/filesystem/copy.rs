use std::fs;
use std::path::Path;
use std::io;

pub fn copy(source: &Path, destination: &Path) -> io::Result<()> {
        fs::copy(source, destination)?;

        Ok(())
}