use crate::config::ConfigFile;
use serde_json::{Map, Value};
use crate::utils::ui::Ui;
use std::path::{Path, PathBuf};

/// Runtime settings shared by command managers.
#[derive(Debug)]
#[allow(dead_code)]
pub struct AppContext {
    pub cwd: PathBuf,
    pub config_path: Option<PathBuf>,
    pub config: ConfigFile,
    pub env: Map<String, Value>,
    pub verbose: bool,
    pub quiet: bool,
    pub force: bool,
    pub recursive: bool,
    pub yes: bool,
    pub json: bool,
    pub dry_run: bool,
    pub excludes: Vec<String>,
    pub exclude_defaults: bool,
    pub ui: Ui,
}

impl AppContext {
    #[allow(dead_code)]
    pub fn env_value(&self, name: &str) -> Option<&Value> { self.env.get(name) }

    pub fn resolve_path(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        if path.is_absolute() { path.to_path_buf() } else { self.cwd.join(path) }
    }

    /// Match exclusions by basename, or by a root-relative path when a separator is supplied.
    pub fn is_excluded(&self, root: &Path, path: &Path) -> bool {
        let name = path.file_name().map(|value| value.to_string_lossy());
        let relative = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        if self.excludes.iter().any(|pattern| {
            let pattern = pattern.replace('\\', "/");
            if pattern.contains('/') {
                relative == pattern || relative.ends_with(&format!("/{pattern}"))
            } else {
                name.as_deref() == Some(pattern.as_str())
            }
        }) { return true; }
        if self.exclude_defaults {
            const DEFAULTS: &[&str] = &[
                "node_modules", "target", "obj", "bin", "dist", "build", ".git",
                ".next", ".nuxt", ".cache", "coverage", "vendor", ".venv", "venv",
                "Pods", "DerivedData", ".gradle", ".terraform", "__pycache__",
            ];
            if name.as_deref().is_some_and(|value| DEFAULTS.contains(&value)) { return true; }
        }
        false
    }
}
