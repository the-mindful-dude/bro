use anyhow::{Context, bail};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct ConfigFile {
    pub settings: Map<String, Value>,
    pub env: Map<String, Value>,
}

impl ConfigFile {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() { return Ok(Self::default()); }
        let content = fs::read_to_string(path).with_context(|| format!("could not read bro config at {}", path.display()))?;
        let value: Value = serde_json::from_str(&content).with_context(|| format!("invalid JSON in bro config at {}", path.display()))?;
        let object = value.as_object().context("bro config root must be a JSON object")?;
        Ok(Self {
            settings: object.get("settings").and_then(Value::as_object).cloned().unwrap_or_default(),
            env: object.get("env").and_then(Value::as_object).cloned().unwrap_or_default(),
        })
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let parent = path.parent().context("config path has no parent directory")?;
        fs::create_dir_all(parent).with_context(|| format!("could not create config directory {}", parent.display()))?;
        let mut root = Map::new();
        root.insert("settings".into(), Value::Object(self.settings.clone()));
        root.insert("env".into(), Value::Object(self.env.clone()));
        let bytes = serde_json::to_vec_pretty(&Value::Object(root))?;
        let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&temporary, bytes).with_context(|| format!("could not write temporary config {}", temporary.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
        }
        if let Err(error) = fs::rename(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(error).with_context(|| format!("could not replace config {}", path.display()));
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<&Value> { get_nested(&self.settings, key) }
    pub fn set_setting(&mut self, key: &str, value: Value) -> anyhow::Result<()> { set_nested(&mut self.settings, key, value) }
    pub fn unset_setting(&mut self, key: &str) -> bool { unset_nested(&mut self.settings, key) }
    pub fn get_env(&self, name: &str) -> Option<&Value> { self.env.get(name) }
    pub fn set_env(&mut self, name: &str, value: Value) -> anyhow::Result<()> {
        validate_env_name(name)?;
        self.env.insert(name.to_string(), value);
        Ok(())
    }
    pub fn unset_env(&mut self, name: &str) -> bool { self.env.remove(name).is_some() }
    pub fn bool_setting(&self, key: &str) -> bool { self.get_setting(key).and_then(Value::as_bool).unwrap_or(false) }
    pub fn string_array_setting(&self, key: &str) -> Vec<String> {
        self.get_setting(key).and_then(Value::as_array).map(|values| values.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    }
}

pub fn default_config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("BRO_CONFIG") { return PathBuf::from(path); }
    #[cfg(windows)]
    if let Some(path) = std::env::var_os("APPDATA") { return PathBuf::from(path).join("bro").join("config.json"); }
    if let Some(path) = std::env::var_os("XDG_CONFIG_HOME") { return PathBuf::from(path).join("bro").join("config.json"); }
    if let Some(path) = std::env::var_os("HOME") { return PathBuf::from(path).join(".config").join("bro").join("config.json"); }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".bro").join("config.json")
}

pub fn parse_typed_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

fn validate_env_name(name: &str) -> anyhow::Result<()> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { bail!("environment names cannot be empty"); };
    if !(first == '_' || first.is_ascii_alphabetic()) || !chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric()) {
        bail!("environment names must start with a letter or underscore and contain only letters, digits, and underscores");
    }
    Ok(())
}

fn validate_key(key: &str) -> anyhow::Result<()> {
    if key.trim().is_empty() || key.split('.').any(str::is_empty) { bail!("keys must be non-empty and cannot contain empty dot-separated segments"); }
    if key.chars().any(char::is_control) { bail!("keys cannot contain control characters"); }
    Ok(())
}
fn get_nested<'a>(root: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut parts = key.split('.');
    let mut current = root.get(parts.next()?)?;
    for part in parts { current = current.as_object()?.get(part)?; }
    Some(current)
}
fn set_nested(root: &mut Map<String, Value>, key: &str, value: Value) -> anyhow::Result<()> {
    validate_key(key)?;
    let parts = key.split('.').collect::<Vec<_>>();
    let mut current = root;
    for part in &parts[..parts.len()-1] {
        let entry = current.entry((*part).to_string()).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() { bail!("cannot set '{key}': '{part}' is already a non-object value"); }
        current = entry.as_object_mut().expect("object checked");
    }
    current.insert(parts[parts.len()-1].to_string(), value);
    Ok(())
}
fn unset_nested(root: &mut Map<String, Value>, key: &str) -> bool {
    let parts = key.split('.').collect::<Vec<_>>();
    if parts.is_empty() || parts.iter().any(|part| part.is_empty()) { return false; }
    let mut current = root;
    for part in &parts[..parts.len()-1] {
        let Some(next) = current.get_mut(*part).and_then(Value::as_object_mut) else { return false; };
        current = next;
    }
    current.remove(parts[parts.len()-1]).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn nested_settings_round_trip_preserves_types() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("nested/config.json");
        let mut config = ConfigFile::default();
        config.set_setting("defaults.recursive", Value::Bool(true))?;
        config.set_setting("defaults.max_results", parse_typed_value("25"))?;
        config.set_setting("defaults.label", parse_typed_value("hello world"))?;
        config.set_env("PORT", parse_typed_value("8080"))?;
        config.save(&path)?;
        let loaded = ConfigFile::load(&path)?;
        assert_eq!(loaded.get_setting("defaults.recursive"), Some(&Value::Bool(true)));
        assert_eq!(loaded.get_setting("defaults.max_results"), Some(&Value::from(25)));
        assert_eq!(loaded.get_setting("defaults.label"), Some(&Value::from("hello world")));
        assert_eq!(loaded.get_env("PORT"), Some(&Value::from(8080)));
        Ok(())
    }

    #[test]
    fn nested_settings_reject_scalar_parent_conflicts() -> anyhow::Result<()> {
        let mut config = ConfigFile::default();
        config.set_setting("display", Value::Bool(true))?;
        assert!(config.set_setting("display.color", Value::from("blue")).is_err());
        assert!(config.set_setting("display..color", Value::Null).is_err());
        Ok(())
    }

    #[test]
    fn environment_names_follow_portable_identifier_rules() {
        let mut config = ConfigFile::default();
        assert!(config.set_env("APP_PORT", Value::from(8080)).is_ok());
        assert!(config.set_env("2PORT", Value::from(8080)).is_err());
        assert!(config.set_env("APP-PORT", Value::from(8080)).is_err());
    }

    #[test]
    fn typed_values_support_scalars_and_json() {
        assert_eq!(parse_typed_value("42"), Value::from(42));
        assert_eq!(parse_typed_value("true"), Value::Bool(true));
        assert_eq!(parse_typed_value("null"), Value::Null);
        assert_eq!(parse_typed_value("hello"), Value::from("hello"));
        assert_eq!(parse_typed_value("{\"enabled\":true}"), serde_json::json!({"enabled":true}));
        assert_eq!(parse_typed_value("\"42\""), Value::from("42"));
    }
}
