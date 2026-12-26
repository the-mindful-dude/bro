use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// Version of the machine-readable command output contract.
pub const COMMAND_OUTPUT_SCHEMA_VERSION: u32 = 2;

/// An extensible resource kind.
///
/// Kinds are provider-defined strings rather than a closed enum. Built-in
/// filesystem commands use `file` and `directory`, but command output can
/// also describe database rows, network objects, cloud resources, processes,
/// archive entries, or resources from future providers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceKind(pub String);

impl ResourceKind {
    pub fn new(value: impl Into<String>) -> anyhow::Result<Self> {
        let value = value.into();
        anyhow::ensure!(!value.trim().is_empty(), "resource kind cannot be empty");
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A provider-neutral description of an output resource.
///
/// `id` is an opaque identity scoped to the producing command/provider.
/// `location` is an opaque locator, not necessarily a local filesystem path.
/// Structured provider-specific values belong in `attributes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceDescriptor {
    pub id: String,
    pub kind: ResourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attributes: Map<String, Value>,
}

impl ResourceDescriptor {
    pub fn new(
        id: impl Into<String>,
        kind: impl Into<String>,
        location: Option<impl Into<String>>,
    ) -> anyhow::Result<Self> {
        let id = id.into();
        anyhow::ensure!(!id.trim().is_empty(), "resource identity cannot be empty");
        Ok(Self {
            id,
            kind: ResourceKind::new(kind)?,
            location: location.map(Into::into),
            attributes: Map::new(),
        })
    }

    pub fn with_attribute(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.attributes.insert(key.into(), value.into());
        self
    }
}

/// Legacy filesystem kind retained as an adapter for existing filesystem
/// managers. It is deliberately not used by the provider-neutral contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceType {
    File,
    Directory,
}

impl ResourceType {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "file" => Some(Self::File),
            "directory" | "dir" => Some(Self::Directory),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }
}

/// Compatibility adapter used by filesystem command managers.
///
/// Paths are resolved paths, not shell fragments. New command providers
/// should emit `ResourceDescriptor` values instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRef {
    pub path: PathBuf,
    pub resource_type: ResourceType,
}

impl ResourceRef {
    pub fn new(path: impl Into<PathBuf>, resource_type: ResourceType) -> Self {
        Self { path: path.into(), resource_type }
    }

    pub fn descriptor(&self) -> ResourceDescriptor {
        let location = self.path.to_string_lossy().into_owned();
        let mut attributes = Map::new();
        if let Some(name) = self.path.file_name() {
            attributes.insert("name".to_owned(), Value::String(name.to_string_lossy().into_owned()));
        }
        if self.resource_type == ResourceType::File {
            if let Some(extension) = self.path.extension() {
                attributes.insert("extension".to_owned(), Value::String(extension.to_string_lossy().into_owned()));
            }
        }
        if let Ok(metadata) = std::fs::metadata(&self.path) {
            if metadata.is_file() {
                attributes.insert("size_bytes".to_owned(), Value::from(metadata.len()));
            }
            if let Ok(modified) = metadata.modified() {
                let age = std::time::SystemTime::now().duration_since(modified).unwrap_or_default().as_secs();
                attributes.insert("modified_age_seconds".to_owned(), Value::from(age));
            }
        }
        attributes.insert("path".to_owned(), Value::String(location.clone()));
        attributes.insert("filesystem_path".to_owned(), Value::String(location.clone()));
        ResourceDescriptor {
            id: location.clone(),
            kind: ResourceKind(self.resource_type.label().to_owned()),
            location: Some(location),
            attributes,
        }
    }
}

/// Typed, provider-neutral output shared by command execution, JSON clients,
/// and pipelines.
///
/// `items` is the canonical output collection. `resources` is a temporary
/// compatibility projection for existing filesystem pipeline stages. It is
/// omitted for provider-neutral commands and will not constrain future kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ResourceDescriptor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceRef>,
}

impl CommandOutput {
    pub fn new(items: impl IntoIterator<Item = ResourceDescriptor>) -> Self {
        let items = items.into_iter().collect::<Vec<_>>();
        let resources = items.iter().filter_map(|item| {
            let path = item.attributes.get("filesystem_path")?.as_str()?;
            let resource_type = ResourceType::parse(item.kind.as_str())?;
            let path = PathBuf::from(path);
            path.is_absolute().then_some(ResourceRef::new(path, resource_type))
        }).collect();
        Self {
            schema_version: COMMAND_OUTPUT_SCHEMA_VERSION,
            items,
            resources,
        }
    }

    /// Build output for a filesystem provider while also publishing the
    /// canonical provider-neutral descriptors.
    pub fn filesystem(resources: impl IntoIterator<Item = ResourceRef>) -> Self {
        Self::new(resources.into_iter().map(|resource| resource.descriptor()))
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.schema_version == 1 || self.schema_version == COMMAND_OUTPUT_SCHEMA_VERSION,
            "unsupported command output schema version {}; this bro build supports versions 1 and {}",
            self.schema_version,
            COMMAND_OUTPUT_SCHEMA_VERSION
        );
        for item in &self.items {
            anyhow::ensure!(!item.id.trim().is_empty(), "command output resource identity cannot be empty");
            anyhow::ensure!(!item.kind.as_str().trim().is_empty(), "command output resource kind cannot be empty");
        }
        for resource in &self.resources {
            anyhow::ensure!(
                resource.path.is_absolute(),
                "filesystem compatibility output paths must be absolute: {}",
                resource.path.display()
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_a_versioned_filesystem_output_and_compatibility_projection() {
        let output = CommandOutput::filesystem([ResourceRef::new("/workspace/src", ResourceType::Directory)]);
        let value = serde_json::to_value(&output).expect("contract should serialize");
        assert_eq!(value["schema_version"], COMMAND_OUTPUT_SCHEMA_VERSION);
        assert_eq!(value["items"][0]["kind"], "directory");
        assert_eq!(value["items"][0]["location"], "/workspace/src");
        assert_eq!(value["resources"][0]["resource_type"], "directory");
        assert_eq!(value["resources"][0]["path"], "/workspace/src");
        let decoded: CommandOutput = serde_json::from_value(value).expect("contract should deserialize");
        assert_eq!(decoded, output);
    }

    #[test]
    fn supports_non_filesystem_resources_without_path_assumptions() -> anyhow::Result<()> {
        let row = ResourceDescriptor::new("users/42", "database_row", Some("postgres://app/users/42"))?
            .with_attribute("table", "users")
            .with_attribute("primary_key", 42);
        let response = CommandOutput::new([row]);
        response.validate()?;
        let value = serde_json::to_value(&response)?;
        assert_eq!(value["items"][0]["kind"], "database_row");
        assert_eq!(value["items"][0]["location"], "postgres://app/users/42");
        assert_eq!(value["items"][0]["attributes"]["primary_key"], 42);
        assert!(value.get("resources").is_none(), "non-filesystem output must not fabricate paths");
        let decoded: CommandOutput = serde_json::from_value(value)?;
        assert_eq!(decoded.items[0].kind.as_str(), "database_row");
        Ok(())
    }

    #[test]
    fn supports_resources_without_a_location() -> anyhow::Result<()> {
        let resource = ResourceDescriptor::new("job-17", "background_job", None::<String>)?;
        let output = CommandOutput::new([resource]);
        output.validate()?;
        assert_eq!(output.items[0].location, None);
        Ok(())
    }

    #[test]
    fn accepts_legacy_version_one_filesystem_output() {
        let legacy = CommandOutput {
            schema_version: 1,
            items: Vec::new(),
            resources: vec![ResourceRef::new("/workspace/legacy.txt", ResourceType::File)],
        };
        assert!(legacy.validate().is_ok());
    }

    #[test]
    fn rejects_relative_legacy_filesystem_paths() {
        let output = CommandOutput::filesystem([ResourceRef::new("relative/path", ResourceType::File)]);
        assert!(output.validate().is_err());
    }

    #[test]
    fn rejects_unknown_contract_versions() {
        let output = CommandOutput {
            schema_version: COMMAND_OUTPUT_SCHEMA_VERSION + 1,
            items: Vec::new(),
            resources: Vec::new(),
        };
        assert!(output.validate().is_err());
    }

    #[test]
    fn rejects_empty_resource_identity_and_kind() {
        assert!(ResourceDescriptor::new("", "object", None::<String>).is_err());
        assert!(ResourceDescriptor::new("object-1", "", None::<String>).is_err());
    }
}
