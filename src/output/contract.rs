use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// Current version of the provider-neutral machine-readable output contract.
pub const COMMAND_OUTPUT_SCHEMA_VERSION: u32 = 2;

/// An extensible resource kind. Providers define their own kind names.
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

/// Provider-neutral resource identity, location, and attributes.
///
/// A location is an opaque provider locator. It may be a URI, a logical key,
/// a database address, a path, or absent entirely. The contract does not
/// require filesystem semantics.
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

/// Typed, provider-neutral output shared by command execution, JSON clients,
/// and pipelines. Filesystem-specific compatibility decoding is isolated at
/// the deserialization boundary and is not part of the public data model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandOutput {
    pub schema_version: u32,
    pub items: Vec<ResourceDescriptor>,
}

impl CommandOutput {
    pub fn new(items: impl IntoIterator<Item = ResourceDescriptor>) -> Self {
        Self {
            schema_version: COMMAND_OUTPUT_SCHEMA_VERSION,
            items: items.into_iter().collect(),
        }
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
            if let Some(path) = item.attributes.get("filesystem_path").and_then(Value::as_str) {
                anyhow::ensure!(
                    std::path::Path::new(path).is_absolute(),
                    "filesystem adapter paths must be absolute: {path}"
                );
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct CommandOutputWire {
    schema_version: u32,
    #[serde(default)]
    items: Vec<ResourceDescriptor>,
    // Version 1 used a closed filesystem-specific resources array. Decode
    // it at the boundary into generic descriptors, then discard the old shape.
    #[serde(default)]
    resources: Vec<LegacyFilesystemResource>,
}

#[derive(Deserialize)]
struct LegacyFilesystemResource {
    path: String,
    resource_type: String,
}

impl<'de> Deserialize<'de> for CommandOutput {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = CommandOutputWire::deserialize(deserializer)?;
        let is_legacy_filesystem_output = wire.items.is_empty() && !wire.resources.is_empty();
        let items = if is_legacy_filesystem_output {
            wire.resources.into_iter().map(|legacy| {
                let kind = match legacy.resource_type.as_str() {
                    "dir" | "directory" => "directory",
                    other => other,
                };
                let mut attributes = Map::new();
                attributes.insert("path".to_owned(), Value::String(legacy.path.clone()));
                attributes.insert("filesystem_path".to_owned(), Value::String(legacy.path.clone()));
                if let Some(name) = std::path::Path::new(&legacy.path).file_name() {
                    attributes.insert("name".to_owned(), Value::String(name.to_string_lossy().into_owned()));
                }
                if kind == "file" {
                    if let Some(extension) = std::path::Path::new(&legacy.path).extension() {
                        attributes.insert("extension".to_owned(), Value::String(extension.to_string_lossy().into_owned()));
                    }
                }
                ResourceDescriptor {
                    id: legacy.path.clone(),
                    kind: ResourceKind(kind.to_owned()),
                    location: Some(legacy.path),
                    attributes,
                }
            }).collect()
        } else {
            wire.items
        };
        let schema_version = if is_legacy_filesystem_output {
            COMMAND_OUTPUT_SCHEMA_VERSION
        } else {
            wire.schema_version
        };
        Ok(Self { schema_version, items })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_a_versioned_provider_neutral_output() -> anyhow::Result<()> {
        let output = CommandOutput::new([
            ResourceDescriptor::new("packages", "directory", Some("file:///workspace/packages"))?,
            ResourceDescriptor::new("users/42", "database_row", Some("db://users/42"))?,
        ]);
        let value = serde_json::to_value(&output)?;
        assert_eq!(value["schema_version"], COMMAND_OUTPUT_SCHEMA_VERSION);
        assert_eq!(value["items"][0]["kind"], "directory");
        assert_eq!(value["items"][1]["kind"], "database_row");
        assert!(value.get("resources").is_none());
        let decoded: CommandOutput = serde_json::from_value(value)?;
        assert_eq!(decoded, output);
        Ok(())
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
        assert!(value.get("resources").is_none());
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
    fn normalizes_legacy_version_one_filesystem_output_into_generic_items() -> anyhow::Result<()> {
        let legacy = serde_json::json!({
            "schema_version": 1,
            "resources": [
                { "path": "/workspace/legacy.txt", "resource_type": "file" },
                { "path": "/workspace/packages", "resource_type": "directory" }
            ]
        });
        let decoded: CommandOutput = serde_json::from_value(legacy)?;
        assert_eq!(decoded.schema_version, COMMAND_OUTPUT_SCHEMA_VERSION);
        assert_eq!(decoded.items.len(), 2);
        assert_eq!(decoded.items[0].kind.as_str(), "file");
        assert_eq!(decoded.items[0].attributes["filesystem_path"], "/workspace/legacy.txt");
        assert_eq!(decoded.items[1].kind.as_str(), "directory");
        decoded.validate()?;
        Ok(())
    }

    #[test]
    fn rejects_relative_filesystem_adapter_paths() -> anyhow::Result<()> {
        let output = CommandOutput::new([
            ResourceDescriptor::new("relative", "file", Some("relative/file.txt"))?
                .with_attribute("filesystem_path", "relative/file.txt"),
        ]);
        assert!(output.validate().is_err());
        Ok(())
    }

    #[test]
    fn rejects_unknown_contract_versions() {
        let output = CommandOutput { schema_version: 999, items: Vec::new() };
        assert!(output.validate().is_err());
    }

    #[test]
    fn rejects_empty_resource_identity_and_kind() {
        assert!(ResourceDescriptor::new("", "object", None::<String>).is_err());
        assert!(ResourceDescriptor::new("object-1", "", None::<String>).is_err());
    }
}
