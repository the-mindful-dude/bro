//! Filesystem compatibility adapters for the provider-neutral output model.
//!
//! Filesystem command managers may continue to build ResourceRef values while
//! publishing only generic ResourceDescriptor items in CommandOutput.

use super::contract::{CommandOutput, ResourceDescriptor};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// Legacy convenience value used by built-in filesystem command managers.
#[derive(Debug, Clone, PartialEq, Eq)]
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
        let mut descriptor = ResourceDescriptor::new(
            location.clone(),
            self.resource_type.label(),
            Some(location),
        ).expect("filesystem resource kinds are always valid").with_provider("filesystem");
        for (key, value) in attributes {
            descriptor = descriptor.with_attribute(key, value);
        }
        descriptor
    }
}

impl From<ResourceRef> for ResourceDescriptor {
    fn from(resource: ResourceRef) -> Self {
        resource.descriptor()
    }
}

/// Adapt filesystem command results to the provider-neutral output contract.
///
/// This adapter is deliberately separate from `CommandOutput`: generic
/// consumers never need to know that filesystem resources exist.
pub fn output(resources: impl IntoIterator<Item = ResourceRef>) -> CommandOutput {
    CommandOutput::new(resources.into_iter().map(|resource| resource.descriptor()))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filesystem_adapter_uses_provider_and_location_not_reserved_path_attributes() {
        let resource = ResourceRef::new("workspace/src/main.rs", ResourceType::File).descriptor();
        assert_eq!(resource.provider.as_deref(), Some("filesystem"));
        assert_eq!(resource.location.as_deref(), Some("workspace/src/main.rs"));
        assert!(!resource.attributes.contains_key("filesystem_path"));
        assert!(!resource.attributes.contains_key("path"));
        assert_eq!(resource.attributes.get("name").and_then(Value::as_str), Some("main.rs"));
    }
}
