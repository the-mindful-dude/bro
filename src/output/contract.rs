use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Version of the machine-readable command output contract.
pub const COMMAND_OUTPUT_SCHEMA_VERSION: u32 = 1;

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

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "dir",
        }
    }
}

/// A filesystem resource produced by a command.
///
/// Paths are resolved paths, not shell fragments. Consumers must pass them as
/// path values and must not interpret them as shell syntax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRef {
    pub path: PathBuf,
    pub resource_type: ResourceType,
}

impl ResourceRef {
    pub fn new(path: impl Into<PathBuf>, resource_type: ResourceType) -> Self {
        Self { path: path.into(), resource_type }
    }
}

/// Typed output shared by command execution, JSON clients, and pipelines.
///
/// The output schema is versioned independently from the outer response
/// envelope and the command-specific data payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub schema_version: u32,
    pub resources: Vec<ResourceRef>,
}

impl CommandOutput {
    pub fn filesystem(resources: impl IntoIterator<Item = ResourceRef>) -> Self {
        Self {
            schema_version: COMMAND_OUTPUT_SCHEMA_VERSION,
            resources: resources.into_iter().collect(),
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.schema_version == COMMAND_OUTPUT_SCHEMA_VERSION,
            "unsupported command output schema version {}; this bro build supports version {}",
            self.schema_version,
            COMMAND_OUTPUT_SCHEMA_VERSION
        );
        for resource in &self.resources {
            anyhow::ensure!(
                resource.path.is_absolute(),
                "command output resource paths must be absolute: {}",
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
    fn serializes_a_versioned_typed_filesystem_output() {
        let output = CommandOutput::filesystem([ResourceRef::new("/workspace/src", ResourceType::Directory)]);
        let value = serde_json::to_value(&output).expect("contract should serialize");
        assert_eq!(value["schema_version"], COMMAND_OUTPUT_SCHEMA_VERSION);
        assert_eq!(value["resources"][0]["resource_type"], "directory");
        assert_eq!(value["resources"][0]["path"], "/workspace/src");
        let decoded: CommandOutput = serde_json::from_value(value).expect("contract should deserialize");
        assert_eq!(decoded, output);
    }

    #[test]
    fn rejects_relative_resource_paths() {
        let output = CommandOutput::filesystem([ResourceRef::new("relative/path", ResourceType::File)]);
        assert!(output.validate().is_err());
    }

    #[test]
    fn rejects_unknown_contract_versions() {
        let output = CommandOutput { schema_version: COMMAND_OUTPUT_SCHEMA_VERSION + 1, resources: Vec::new() };
        assert!(output.validate().is_err());
    }
}
