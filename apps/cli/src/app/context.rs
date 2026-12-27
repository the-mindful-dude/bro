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

    /// Match configured exclusion patterns against a basename or root-relative path.
    /// Supports shell-style *, ?, and ** wildcards. A path pattern may match at
    /// any directory boundary, preserving the previous suffix matching behavior.
    pub fn is_excluded(&self, root: &Path, path: &Path) -> bool {
        let name = path.file_name().map(|value| value.to_string_lossy());
        if name.as_deref().is_some_and(|value| value.starts_with(".bro-trash-")) {
            return true;
        }
        let relative = path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        if self.excludes.iter().any(|raw| {
            let pattern = raw.replace('\\', "/");
            if pattern.contains('/') {
                let matches_path = glob_matches(&pattern, &relative)
                    || relative.match_indices('/').any(|(index, _)| glob_matches(&pattern, &relative[index + 1..]));
                let matches_directory_root = pattern.strip_suffix("/**")
                    .is_some_and(|directory| glob_matches(directory, &relative)
                        || relative.match_indices('/').any(|(index, _)| glob_matches(directory, &relative[index + 1..])));
                matches_path || matches_directory_root
            } else {
                name.as_deref().is_some_and(|value| glob_matches(&pattern, value))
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


/// Match a path/name against a small, dependency-free glob syntax:
/// Glob syntax: * matches zero or more non-separator characters, and ? matches one.
/// Double-star matches across separators; a trailing slash can match zero directories.
fn glob_matches(pattern: &str, value: &str) -> bool {
    fn visit(
        pattern: &[char],
        value: &[char],
        pi: usize,
        vi: usize,
        memo: &mut std::collections::HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(result) = memo.get(&(pi, vi)) { return *result; }
        let result = if pi == pattern.len() {
            vi == value.len()
        } else {
            match pattern[pi] {
                '*' if pattern.get(pi + 1) == Some(&'*') => {
                    let after = if pattern.get(pi + 2) == Some(&'/') { pi + 3 } else { pi + 2 };
                    visit(pattern, value, after, vi, memo)
                        || (vi < value.len() && visit(pattern, value, pi, vi + 1, memo))
                }
                '*' => {
                    visit(pattern, value, pi + 1, vi, memo)
                        || (vi < value.len() && value[vi] != '/' && visit(pattern, value, pi, vi + 1, memo))
                }
                '?' => vi < value.len() && value[vi] != '/' && visit(pattern, value, pi + 1, vi + 1, memo),
                expected => vi < value.len() && expected == value[vi] && visit(pattern, value, pi + 1, vi + 1, memo),
            }
        };
        memo.insert((pi, vi), result);
        result
    }
    visit(
        &pattern.chars().collect::<Vec<_>>(),
        &value.chars().collect::<Vec<_>>(),
        0,
        0,
        &mut std::collections::HashMap::new(),
    )
}

#[cfg(test)]
mod tests {
    use super::glob_matches;

    #[test]
    fn glob_matches_basename_wildcards() {
        assert!(glob_matches("*.log", "server.log"));
        assert!(glob_matches("report-?.csv", "report-1.csv"));
        assert!(!glob_matches("*.log", "server.log.old"));
        assert!(!glob_matches("*.log", "nested/server.log"));
    }

    #[test]
    fn glob_double_star_matches_nested_paths_and_zero_directories() {
        assert!(glob_matches("**/*.log", "server.log"));
        assert!(glob_matches("**/*.log", "logs/2026/server.log"));
        assert!(glob_matches("src/**/*.ts", "src/app.ts"));
        assert!(glob_matches("src/**/*.ts", "src/features/app.ts"));
        assert!(!glob_matches("src/**/*.ts", "tests/app.ts"));
    }

    #[test]
    fn glob_question_and_star_do_not_cross_directory_boundaries() {
        assert!(glob_matches("src/?odule/*.rs", "src/module/main.rs"));
        assert!(!glob_matches("src/*/*.rs", "src/deep/nested/main.rs"));
    }

    #[test]
    fn glob_matching_handles_unicode_paths() {
        assert!(glob_matches("*.txt", "résumé.txt"));
        assert!(glob_matches("資料-?.md", "資料-a.md"));
    }
}

#[cfg(test)]
mod exclusion_tests {
    use super::*;
    use crate::config::ConfigFile;
    use crate::utils::ui::Ui;
    use std::path::PathBuf;

    fn context(excludes: &[&str], exclude_defaults: bool) -> AppContext {
        AppContext {
            cwd: PathBuf::from("/workspace"),
            config_path: None,
            config: ConfigFile::default(),
            env: Map::new(),
            verbose: false,
            quiet: true,
            force: false,
            recursive: false,
            yes: false,
            json: false,
            dry_run: false,
            excludes: excludes.iter().map(|value| (*value).to_owned()).collect(),
            exclude_defaults,
            ui: Ui::new(true, false),
        }
    }

    #[test]
    fn exclusions_match_globbed_basenames_and_keep_exact_name_behavior() {
        let ctx = context(&["*.log", "node_modules"], false);
        let root = Path::new("/workspace/project");
        assert!(ctx.is_excluded(root, &root.join("server.log")));
        assert!(ctx.is_excluded(root, &root.join("nested/trace.log")));
        assert!(ctx.is_excluded(root, &root.join("node_modules")));
        assert!(!ctx.is_excluded(root, &root.join("server.log.old")));
        assert!(!ctx.is_excluded(root, &root.join("src/main.rs")));
    }

    #[test]
    fn exclusions_match_globbed_relative_paths_at_any_directory_boundary() {
        let ctx = context(&["src/**/*.generated.ts", "cache/**"], false);
        let root = Path::new("/workspace/project");
        assert!(ctx.is_excluded(root, &root.join("src/app.generated.ts")));
        assert!(ctx.is_excluded(root, &root.join("src/features/app.generated.ts")));
        assert!(ctx.is_excluded(root, &root.join("nested/cache/item.bin")));
        assert!(ctx.is_excluded(root, &root.join("nested/cache")));
        assert!(!ctx.is_excluded(root, &root.join("src/app.ts")));
        assert!(!ctx.is_excluded(root, &root.join("tests/app.generated.ts")));
    }

    #[test]
    fn bro_recovery_entries_are_always_excluded_from_discovery() {
        let root = Path::new("/workspace/project");
        let ctx = context(&[], false);
        assert!(ctx.is_excluded(root, &root.join(".bro-trash-123-456-0")));
        assert!(ctx.is_excluded(root, &root.join("nested/.bro-trash-123-456-0")));
        assert!(!ctx.is_excluded(root, &root.join("ordinary-file.txt")));
    }

    #[test]
    fn default_exclusions_remain_opt_in_and_unchanged() {
        let root = Path::new("/workspace/project");
        assert!(!context(&[], false).is_excluded(root, &root.join("target")));
        assert!(context(&[], true).is_excluded(root, &root.join("target")));
        assert!(context(&[], true).is_excluded(root, &root.join("src/node_modules")));
    }
}
