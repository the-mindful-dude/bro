use crate::utils::ui::Ui;
use std::path::{Path, PathBuf};

/// Runtime settings shared by command managers.
///
/// Keep command-specific arguments in their command Args structs rather
/// than adding them to this application-wide context.
#[derive(Debug)]
#[allow(dead_code)] // Shared runtime options are consumed as command support is added.
pub struct AppContext {
    pub cwd: PathBuf,
    pub config_path: Option<PathBuf>,
    pub verbose: bool,
    pub quiet: bool,
    pub force: bool,
    pub recursive: bool,
    pub yes: bool,
    pub json: bool,
    pub dry_run: bool,

    pub ui: Ui,
}

impl AppContext {
    /// Resolve a user-supplied path against bro's configured working directory.
    pub fn resolve_path(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();

        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        }
    }
}
