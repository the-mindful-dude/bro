use std::path::PathBuf;

pub struct AppContext {
    pub cwd: PathBuf,
    pub verbose: bool,
}
