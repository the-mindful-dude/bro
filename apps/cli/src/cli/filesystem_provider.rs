//! Filesystem-backed implementation of Bro's provider contract.
//!
//! This adapter deliberately delegates mutations to the existing command
//! managers. Their batch validation, rollback, recovery, dry-run and symlink
//! protections remain the single source of filesystem safety semantics.

use super::{
    copy::CopyManager,
    find::FindManager,
    create::CreateManager,
    delete::DeleteManager,
    r#move::MoveManager,
    write::WriteManager,
};
use crate::{
    app::context::AppContext,
    language::PipelineStage,
    output::{
        filesystem::{ResourceRef, ResourceType},
        report::CommandReport,
    },
};
use platform::provider::{ExecutionStepResult, OperationKind, PlannedOperation, ProviderCapabilities, ProviderExecutionOutput, ResourcePayload, ResourceProvider};
use anyhow::{Context, bail};
use platform::resource::ResourceDescriptor;
use serde_json::{Value, json};
use std::{io::Read, path::{Component, Path, PathBuf}};

pub(crate) struct FilesystemProvider {
    context: AppContext,
}

impl FilesystemProvider {
    pub(crate) fn new(context: AppContext) -> Self {
        Self { context }
    }

    /// Rehydrate the CLI report from structured provider execution metadata.
    pub(crate) fn report_from_execution(result: &ExecutionStepResult) -> anyhow::Result<CommandReport> {
        let metadata = result.metadata.as_ref()
            .context("filesystem provider omitted command report metadata")?;
        let mut report = CommandReport::empty();
        if let Some(messages) = metadata.get("messages").and_then(Value::as_array) {
            for message in messages {
                let level = message.get("level").and_then(Value::as_str)
                    .context("filesystem report message has no level")?;
                let text = message.get("text").and_then(Value::as_str)
                    .context("filesystem report message has no text")?;
                match level {
                    "info" => report.info(text),
                    "success" => report.success(text),
                    "error" => report.error(text),
                    other => bail!("filesystem report contains unknown message level '{other}'"),
                }
            }
        }
        report.exit_code = metadata.get("exit_code").and_then(Value::as_i64)
            .context("filesystem report metadata has no valid exit_code")? as i32;
        report.data = metadata.get("data").cloned().filter(|value| !value.is_null());
        report.output = Some(crate::output::contract::CommandOutput::new(result.output.clone()));
        if metadata.get("streamed").and_then(Value::as_bool).unwrap_or(false) {
            report.mark_streamed();
        }
        Ok(report)
    }

    fn report_metadata(report: &CommandReport) -> Value {
        let messages = report.messages.iter().map(|message| {
            let level = match message.level {
                crate::output::report::MessageLevel::Info => "info",
                crate::output::report::MessageLevel::Success => "success",
                crate::output::report::MessageLevel::Error => "error",
            };
            json!({ "level": level, "text": message.text })
        }).collect::<Vec<_>>();
        json!({
            "exit_code": report.exit_code,
            "data": report.data,
            "messages": messages,
            "streamed": report.streamed,
        })
    }

    fn report_resources(report: &CommandReport) -> anyhow::Result<Vec<ResourceDescriptor>> {
        let output = report.output.as_ref()
            .context("filesystem operation did not return typed resource output")?;
        output.validate()?;
        output.items.iter().map(|resource| {
            Ok(ResourceDescriptor {
                id: resource.id.clone(),
                kind: platform::resource::ResourceKind(resource.kind.0.clone()),
                provider: resource.provider.clone(),
                location: resource.location.clone(),
                attributes: resource.attributes.clone(),
            })
        }).collect()
    }

    fn paths(&self, resources: &[ResourceDescriptor]) -> anyhow::Result<Vec<PathBuf>> {
        resources.iter().map(|resource| {
            anyhow::ensure!(
                resource.provider.as_deref() == Some("filesystem"),
                "filesystem provider cannot operate on '{}' owned by {:?}",
                resource.id,
                resource.provider
            );
            let location = resource.location.as_deref()
                .with_context(|| format!("filesystem resource '{}' has no location", resource.id))?;
            let path = PathBuf::from(location);
            anyhow::ensure!(
                path.is_absolute(),
                "filesystem resource '{}' has a non-absolute location: {}",
                resource.id,
                path.display()
            );
            Ok(path)
        }).collect()
    }

    fn string_parameter<'a>(operation: &'a PlannedOperation, key: &str) -> anyhow::Result<&'a str> {
        operation.request.parameters.get(key)
            .and_then(Value::as_str)
            .with_context(|| format!("filesystem {} operation requires string parameter '{}'",
                operation.request.kind.as_str(), key))
    }

}

impl ResourceProvider for FilesystemProvider {
    fn id(&self) -> &str { "filesystem" }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::new([
            OperationKind::Create,
            OperationKind::Copy,
            OperationKind::Move,
            OperationKind::Delete,
            OperationKind::Write,
            OperationKind::Discover,
            OperationKind::Read,
            OperationKind::Search,
        ])
    }

    fn validate(&self, operation: &PlannedOperation) -> anyhow::Result<()> {
        anyhow::ensure!(operation.provider == self.id(),
            "filesystem provider received operation for '{}'", operation.provider);
        self.paths(&operation.request.inputs)?;
        match operation.request.kind {
            OperationKind::Copy | OperationKind::Move => {
                let destination = Self::string_parameter(operation, "destination")?;
                anyhow::ensure!(!destination.trim().is_empty(),
                    "filesystem {} destination cannot be empty", operation.request.kind.as_str());
                if let Some(kind) = operation.request.parameters.get("kind") {
                    let kind = kind.as_str().context("filesystem operation kind must be a string")?;
                    anyhow::ensure!(ResourceType::parse(kind).is_some(),
                        "unsupported filesystem {} kind '{kind}'", operation.request.kind.as_str());
                }
            }
            OperationKind::Delete => {
                if let Some(kind) = operation.request.parameters.get("kind") {
                    let kind = kind.as_str().context("filesystem delete kind must be a string")?;
                    anyhow::ensure!(ResourceType::parse(kind).is_some(),
                        "unsupported filesystem delete kind '{kind}'");
                }
                if let Some(permanent) = operation.request.parameters.get("permanent") {
                    anyhow::ensure!(permanent.is_boolean(),
                        "filesystem delete permanent parameter must be a boolean");
                }
            }
            OperationKind::Create => {
                if let Some(targets) = operation.request.parameters.get("targets") {
                    let targets = targets.as_array().context("filesystem create targets must be an array")?;
                    anyhow::ensure!(!targets.is_empty(), "filesystem create requires at least one target");
                    for target in targets {
                        let target = target.as_str().context("filesystem create targets must contain only strings")?;
                        let path = Path::new(target);
                        anyhow::ensure!(path.is_absolute() && path.file_name().is_some(),
                            "filesystem create target must be an absolute path with a file name: '{target}'");
                    }
                    if let Some(kind) = operation.request.parameters.get("kind") {
                        let kind = kind.as_str().context("filesystem create kind must be a string")?;
                        anyhow::ensure!(ResourceType::parse(kind).is_some(),
                            "unsupported filesystem create kind '{kind}'");
                    }
                } else {
                    let kind = Self::string_parameter(operation, "kind")?;
                    anyhow::ensure!(ResourceType::parse(kind).is_some(),
                        "unsupported filesystem create kind '{kind}'");
                    let name = Self::string_parameter(operation, "name")?;
                    let path = Path::new(name);
                    anyhow::ensure!(
                        !name.trim().is_empty()
                            && !path.is_absolute()
                            && path.components().count() == 1
                            && matches!(path.components().next(), Some(Component::Normal(_))),
                        "filesystem create name must be one child name, not a path: '{name}'"
                    );
                }
            }
            OperationKind::Write => {
                let _ = Self::string_parameter(operation, "content")?;
            }
            OperationKind::Discover => {
                let root = Self::string_parameter(operation, "root")?;
                let root = Path::new(root);
                anyhow::ensure!(root.is_absolute(),
                    "filesystem discover root must be an absolute path: {}", root.display());
                if let Some(kind) = operation.request.parameters.get("kind") {
                    let kind = kind.as_str().context("filesystem discover kind must be a string")?;
                    anyhow::ensure!(ResourceType::parse(kind).is_some(),
                        "unsupported filesystem discover kind '{kind}'");
                }
                if let Some(recursive) = operation.request.parameters.get("recursive") {
                    anyhow::ensure!(recursive.is_boolean(),
                        "filesystem discover recursive parameter must be a boolean");
                }
            }
            OperationKind::Read => {
                anyhow::ensure!(!operation.request.inputs.is_empty(),
                    "filesystem read requires at least one file resource");
                for resource in &operation.request.inputs {
                    anyhow::ensure!(resource.kind.as_str() == "file",
                        "filesystem read only supports file resources; '{}' is a {}",
                        resource.id, resource.kind.as_str());
                }
                if let Some(limit) = operation.request.parameters.get("max_bytes") {
                    let limit = limit.as_u64().context("filesystem read max_bytes must be a positive integer")?;
                    anyhow::ensure!(limit > 0, "filesystem read max_bytes must be greater than zero");
                }
            }
            OperationKind::Search => {
                let root = Self::string_parameter(operation, "root")?;
                let root = Path::new(root);
                anyhow::ensure!(root.is_absolute(),
                    "filesystem search root must be an absolute path: {}", root.display());
                let query = operation.request.parameters.get("query")
                    .context("filesystem search requires a query parameter (use null to match all)")?;
                {
                    anyhow::ensure!(query.is_null() || query.is_string(),
                        "filesystem search query must be a string or null");
                    if let Some(query) = query.as_str() {
                        anyhow::ensure!(!query.is_empty(), "filesystem search query cannot be empty");
                    }
                }
                if let Some(kind) = operation.request.parameters.get("kind") {
                    let kind = kind.as_str().context("filesystem search kind must be a string")?;
                    anyhow::ensure!(ResourceType::parse(kind).is_some(),
                        "unsupported filesystem search kind '{kind}'");
                }
                if let Some(case_insensitive) = operation.request.parameters.get("case_insensitive") {
                    anyhow::ensure!(case_insensitive.is_boolean(),
                        "filesystem search case_insensitive parameter must be a boolean");
                }
            }
        }
        Ok(())
    }

    fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        if operation.request.kind == OperationKind::Read {
            return Ok(self.read_output(operation)?.resources);
        }
        let report = self.execute_report(operation)?;
        Self::report_resources(&report)
    }

    fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        if operation.request.kind == OperationKind::Read {
            return self.read_output(operation);
        }
        let report = self.execute_report(operation)?;
        Ok(ProviderExecutionOutput {
            resources: Self::report_resources(&report)?,
            payloads: Vec::new(),
            metadata: Some(Self::report_metadata(&report)),
        })
    }
}

impl FilesystemProvider {
    /// Read regular files as opaque bytes. A bounded default protects the CLI
    /// and embedded hosts from accidentally loading very large resources.
    fn read_output(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
        self.validate(operation)?;
        let max_bytes = operation.request.parameters.get("max_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(16 * 1024 * 1024);
        let paths = self.paths(&operation.request.inputs)?;
        let mut payloads = Vec::with_capacity(paths.len());
        let mut total_bytes = 0_u64;
        for (resource, path) in operation.request.inputs.iter().zip(paths) {
            let remaining_bytes = max_bytes.saturating_sub(total_bytes);
            let metadata = std::fs::symlink_metadata(&path)
                .with_context(|| format!("could not inspect file resource '{}'", path.display()))?;
            anyhow::ensure!(!metadata.file_type().is_symlink() && metadata.is_file(),
                "filesystem read refuses non-regular or symbolic-link resource '{}'",
                path.display());
            anyhow::ensure!(metadata.len() <= remaining_bytes,
                "filesystem read request limit exceeded at '{}': {} bytes remain out of max_bytes {}",
                path.display(), remaining_bytes, max_bytes);
            let file = std::fs::File::open(&path)
                .with_context(|| format!("could not read file resource '{}'", path.display()))?;
            anyhow::ensure!(file.metadata()?.is_file(),
                "filesystem read refuses non-regular resource '{}'", path.display());
            let mut limited = file.take(remaining_bytes.saturating_add(1));
            let mut bytes = Vec::new();
            limited.read_to_end(&mut bytes)
                .with_context(|| format!("could not read file resource '{}'", path.display()))?;
            let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            anyhow::ensure!(bytes_read <= remaining_bytes,
                "filesystem read request limit exceeded while reading '{}': batch content grew beyond max_bytes {}",
                path.display(), max_bytes);
            total_bytes = total_bytes.saturating_add(bytes_read);
            let final_metadata = std::fs::symlink_metadata(&path)?;
            anyhow::ensure!(!final_metadata.file_type().is_symlink() && final_metadata.is_file(),
                "filesystem read refuses a resource that changed to a symbolic link: '{}'",
                path.display());
            let payload = ResourcePayload::new(resource.id.clone(), bytes)?
                .with_media_type(media_type_for_path(&path))?;
            payloads.push(payload);
        }
        Ok(ProviderExecutionOutput {
            resources: operation.request.inputs.clone(),
            payloads,
            metadata: None,
        })
    }

    fn discover_report(&self, operation: &PlannedOperation) -> anyhow::Result<CommandReport> {
        let root = PathBuf::from(Self::string_parameter(operation, "root")?);
        let metadata = std::fs::symlink_metadata(&root)
            .with_context(|| format!("could not inspect filesystem discovery root '{}'", root.display()))?;
        anyhow::ensure!(metadata.is_dir() && !metadata.file_type().is_symlink(),
            "filesystem discovery root must be a real directory: {}", root.display());

        let recursive = operation.request.parameters.get("recursive")
            .and_then(Value::as_bool).unwrap_or(self.context.recursive);
        let expected = operation.request.parameters.get("kind")
            .and_then(Value::as_str)
            .map(|kind| ResourceType::parse(kind)
                .with_context(|| format!("unsupported filesystem discover kind '{kind}'")))
            .transpose()?;

        let mut pending = vec![root.clone()];
        let mut discovered = Vec::new();
        while let Some(directory) = pending.pop() {
            let mut entries = std::fs::read_dir(&directory)
                .with_context(|| format!("could not read directory '{}'", directory.display()))?
                .collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                if self.context.is_excluded(&root, &path) { continue; }
                let metadata = std::fs::symlink_metadata(&path)?;
                let file_type = metadata.file_type();
                if file_type.is_symlink() { continue; }
                let resource_type = if file_type.is_file() {
                    Some(ResourceType::File)
                } else if file_type.is_dir() {
                    Some(ResourceType::Directory)
                } else {
                    None
                };
                let Some(resource_type) = resource_type else { continue; };
                if expected.is_none_or(|kind| kind == resource_type) {
                    discovered.push(ResourceRef::new(path.clone(), resource_type));
                }
                if recursive && resource_type == ResourceType::Directory {
                    pending.push(path);
                }
            }
        }

        discovered.sort_by(|left, right| left.path.cmp(&right.path));
        let output = crate::output::filesystem::output(discovered.iter().cloned());
        let mut report = CommandReport::empty();
        report.info(format!("Discovered {} filesystem resource(s)", output.items.len()));
        report.data = Some(json!({
            "root": root.display().to_string(),
            "recursive": recursive,
            "total": output.items.len(),
            "items": output.items.iter().map(|resource| json!({
                "id": resource.id,
                "kind": resource.kind.as_str(),
                "location": resource.location,
                "attributes": resource.attributes,
            })).collect::<Vec<_>>(),
        }));
        report.output = Some(output);
        Ok(report)
    }

    fn execute_report(&self, operation: &PlannedOperation) -> anyhow::Result<CommandReport> {
        self.validate(operation)?;
        anyhow::ensure!(operation.provider == self.id(),
            "filesystem provider received operation for '{}'", operation.provider);
        let paths = self.paths(&operation.request.inputs)?;
        let report = match operation.request.kind {
            OperationKind::Copy => {
                let destination = PathBuf::from(Self::string_parameter(operation, "destination")?);
                let expected = operation.request.parameters.get("kind")
                    .and_then(Value::as_str)
                    .map(|kind| ResourceType::parse(kind)
                        .with_context(|| format!("unsupported filesystem copy kind '{kind}'")))
                    .transpose()?;
                CopyManager.execute_provider(&self.context, paths, destination, expected)?
            }
            OperationKind::Move => {
                let destination = PathBuf::from(Self::string_parameter(operation, "destination")?);
                let expected = operation.request.parameters.get("kind")
                    .and_then(Value::as_str)
                    .map(|kind| ResourceType::parse(kind)
                        .with_context(|| format!("unsupported filesystem move kind '{kind}'")))
                    .transpose()?;
                MoveManager.execute_provider(&self.context, paths, destination, expected)?
            }
            OperationKind::Delete => {
                let expected = operation.request.parameters.get("kind")
                    .and_then(Value::as_str)
                    .map(|kind| ResourceType::parse(kind)
                        .with_context(|| format!("unsupported filesystem delete kind '{kind}'")))
                    .transpose()?;
                let permanent = operation.request.parameters.get("permanent")
                    .and_then(Value::as_bool).unwrap_or(false);
                let expected = expected.map(|kind| match kind {
                    ResourceType::File => crate::output::filesystem::ResourceType::File,
                    ResourceType::Directory => crate::output::filesystem::ResourceType::Directory,
                });
                DeleteManager.execute_provider(&self.context, paths, expected, permanent)?
            }
            OperationKind::Create => {
                if let Some(targets) = operation.request.parameters.get("targets") {
                    let targets = targets.as_array().context("filesystem create targets must be an array")?
                        .iter().map(|target| {
                            let target = target.as_str().context("filesystem create target must be a string")?;
                            Ok(PathBuf::from(target))
                        }).collect::<anyhow::Result<Vec<_>>>()?;
                    let expected = operation.request.parameters.get("kind")
                        .and_then(Value::as_str)
                        .map(|kind| ResourceType::parse(kind)
                            .with_context(|| format!("unsupported filesystem create kind '{kind}'")))
                        .transpose()?
                        .map(|kind| match kind {
                            ResourceType::File => crate::output::filesystem::ResourceType::File,
                            ResourceType::Directory => crate::output::filesystem::ResourceType::Directory,
                        });
                    CreateManager.execute_provider_targets(&self.context, targets, expected)?
                } else {
                    let kind = Self::string_parameter(operation, "kind")?;
                    let resource_type = ResourceType::parse(kind)
                        .with_context(|| format!("unsupported filesystem create kind '{kind}'"))?;
                    let name = Self::string_parameter(operation, "name")?;
                    let targets = paths.into_iter().map(|path| path.join(name)).collect();
                    CreateManager.execute_pipeline(&self.context, targets, resource_type)?
                }
            }
            OperationKind::Write => {
                let content = Self::string_parameter(operation, "content")?.to_owned();
                WriteManager.execute_pipeline(&self.context, paths, content)?
            }
            OperationKind::Discover => self.discover_report(operation)?,
            OperationKind::Search => FindManager.execute_provider(&self.context, operation)?,
            OperationKind::Read => bail!("filesystem provider does not support 'read' operations"),
        };
        Ok(report)
    }
}

fn media_type_for_path(path: &Path) -> String {
    match path.extension().and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase).as_deref()
    {
        Some("txt" | "md" | "rs" | "ts" | "tsx" | "js" | "jsx" | "toml" | "yaml" | "yml" | "xml" | "csv" | "css" | "sql" | "sh") => "text/plain",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }.to_owned()
}

/// Translate a filesystem pipeline stage into a provider request. Selection
/// stages intentionally return None because they are pure language operations.
pub(crate) fn request_for_stage(
    stage: &PipelineStage,
    resources: &[crate::output::contract::ResourceDescriptor],
) -> anyhow::Result<Option<platform::provider::OperationRequest>> {
    use platform::provider::OperationRequest;
    let request = match stage {
        PipelineStage::CopyTo(destination) =>
            OperationRequest::new(OperationKind::Copy)
                .with_parameter("destination", destination.to_string_lossy().into_owned()),
        PipelineStage::MoveTo(destination) =>
            OperationRequest::new(OperationKind::Move)
                .with_parameter("destination", destination.to_string_lossy().into_owned()),
        PipelineStage::Delete(kind) => {
            let mut request = OperationRequest::new(OperationKind::Delete);
            if let Some(kind) = kind { request = request.with_parameter("kind", kind.clone()); }
            request
        }
        PipelineStage::Create(kind, name) =>
            OperationRequest::new(OperationKind::Create)
                .with_parameter("kind", kind.clone())
                .with_parameter("name", name.to_string_lossy().into_owned()),
        PipelineStage::Write(content) =>
            OperationRequest::new(OperationKind::Write)
                .with_parameter("content", content.clone()),
        PipelineStage::Where(_) | PipelineStage::Take(_) | PipelineStage::Skip(_)
        | PipelineStage::Reverse | PipelineStage::Sort(_, _) => return Ok(None),
    };
    let inputs = resources.iter().map(|resource| ResourceDescriptor {
        id: resource.id.clone(),
        kind: platform::resource::ResourceKind(resource.kind.0.clone()),
        provider: resource.provider.clone(),
        location: resource.location.clone(),
        attributes: resource.attributes.clone(),
    }).collect::<Vec<_>>();
    Ok(Some(request.with_inputs(inputs)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::ConfigFile,
        utils::ui::Ui,
    };
    use platform::provider::{ExecutionPlan, OperationRequest, ProviderRegistry, plan_operation};
    use serde_json::Map;
    use std::sync::Arc;
    use tempfile::tempdir;

    fn context(cwd: PathBuf, dry_run: bool) -> AppContext {
        AppContext {
            cwd,
            config_path: None,
            config: ConfigFile::default(),
            env: Map::new(),
            verbose: false,
            quiet: true,
            force: true,
            recursive: true,
            yes: true,
            json: true,
            dry_run,
            excludes: Vec::new(),
            exclude_defaults: false,
            ui: Ui::new(true, false),
        }
    }

    fn resource(path: &std::path::Path, kind: &str) -> ResourceDescriptor {
        ResourceDescriptor::new(
            path.to_string_lossy().into_owned(),
            kind,
            Some(path.to_string_lossy().into_owned()),
        ).unwrap().with_provider("filesystem")
    }

    fn execute(
        registry: &ProviderRegistry,
        provider: &dyn ResourceProvider,
        request: OperationRequest,
    ) -> anyhow::Result<Vec<ResourceDescriptor>> {
        let mut plan = ExecutionPlan::new();
        plan.push(plan_operation(provider, request)?);
        let mut results = registry.execute(&plan)?;
        Ok(results.pop().expect("one step was planned").output)
    }

    fn registry(context: AppContext) -> (ProviderRegistry, Arc<FilesystemProvider>) {
        let provider = Arc::new(FilesystemProvider::new(context));
        let mut registry = ProviderRegistry::new();
        registry.register(provider.clone()).unwrap();
        (registry, provider)
    }

    #[test]
    fn registry_results_carry_cli_report_metadata_without_mutable_side_channels() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let filesystem = Arc::new(FilesystemProvider::new(context(temp.path().to_path_buf(), false)));
        let mut registry = ProviderRegistry::new();
        registry.register(filesystem.clone())?;

        let target = temp.path().join("created.txt");
        let request = OperationRequest::new(OperationKind::Create)
            .with_parameter("targets", json!([target.to_string_lossy().into_owned()]));
        let planned = plan_operation(filesystem.as_ref(), request)?;
        let mut plan = ExecutionPlan::new();
        plan.push(planned);

        let results = registry.execute(&plan)?;
        assert_eq!(results.len(), 1);
        let metadata = results[0].metadata.as_ref().expect("filesystem report metadata");
        assert_eq!(metadata["exit_code"], 0);
        assert_eq!(metadata["data"]["total"], 1);
        assert_eq!(metadata["messages"][0]["level"], "success");

        let report = FilesystemProvider::report_from_execution(&results[0])?;
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.data.as_ref().unwrap()["total"], 1);
        assert_eq!(report.output.as_ref().unwrap().items.len(), 1);
        assert!(report.messages.iter().any(|message| message.text.contains("Created file")));
        assert!(target.is_file());
        Ok(())
    }

    #[test]
    fn registry_executes_create_write_copy_move_and_reversible_delete() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        let source_dir = root.join("source");
        let copies = root.join("copies");
        std::fs::create_dir_all(&source_dir)?;
        std::fs::create_dir_all(&copies)?;
        let (registry, provider) = registry(context(root.to_path_buf(), false));

        let created = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Create)
                .with_inputs([resource(&source_dir, "directory")])
                .with_parameter("kind", "file")
                .with_parameter("name", "note.txt"),
        )?;
        assert_eq!(created.len(), 1);
        let created_path = PathBuf::from(created[0].location.as_deref().unwrap());
        assert!(created_path.is_file());

        let written = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Write)
                .with_inputs(created.clone())
                .with_parameter("content", "provider-backed content"),
        )?;
        assert_eq!(std::fs::read_to_string(&created_path)?, "provider-backed content");

        let copied = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Copy)
                .with_inputs(written)
                .with_parameter("destination", copies.to_string_lossy().into_owned()),
        )?;
        let copied_path = PathBuf::from(copied[0].location.as_deref().unwrap());
        assert_eq!(std::fs::read_to_string(&copied_path)?, "provider-backed content");

        let moved_path = root.join("moved.txt");
        let moved = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Move)
                .with_inputs(copied)
                .with_parameter("destination", moved_path.to_string_lossy().into_owned()),
        )?;
        assert!(!copied_path.exists());
        assert_eq!(moved[0].location.as_deref(), Some(moved_path.to_string_lossy().as_ref()));

        let deleted = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Delete)
                .with_inputs(moved)
                .with_parameter("kind", "file"),
        )?;
        assert!(!moved_path.exists());
        // Delete intentionally emits no live resource output: its detailed
        // recovery location remains in the command report's data contract.
        assert!(deleted.is_empty());
        let recovery_entries = std::fs::read_dir(root)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".bro-trash-"))
            .collect::<Vec<_>>();
        assert_eq!(recovery_entries.len(), 1);
        assert!(recovery_entries[0].path().exists());
        Ok(())
    }

    #[test]
    fn provider_dry_run_returns_planned_resources_without_mutating_filesystem() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        let source = root.join("source.txt");
        let destination = root.join("destination.txt");
        std::fs::write(&source, "unchanged")?;
        let (registry, provider) = registry(context(root.to_path_buf(), true));

        let output = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Copy)
                .with_inputs([resource(&source, "file")])
                .with_parameter("destination", destination.to_string_lossy().into_owned()),
        )?;

        assert_eq!(std::fs::read_to_string(&source)?, "unchanged");
        assert!(!destination.exists());
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].location.as_deref(), Some(destination.to_string_lossy().as_ref()));
        Ok(())
    }

    #[test]
    fn provider_rejects_foreign_and_relative_resources_before_manager_dispatch() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let (registry, provider) = registry(context(temp.path().to_path_buf(), false));
        let foreign = ResourceDescriptor::new("db/1", "row", Some("db://1"))?
            .with_provider("postgres");
        let error = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Delete).with_inputs([foreign]),
        ).unwrap_err();
        assert!(error.to_string().contains("belongs to provider"));

        let relative = ResourceDescriptor::new("relative", "file", Some("relative/file"))?
            .with_provider("filesystem");
        let error = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Delete).with_inputs([relative]),
        ).unwrap_err();
        assert!(error.to_string().contains("non-absolute location"));
        Ok(())
    }

    #[test]
    fn discover_provider_returns_sorted_typed_resources_and_honors_filters() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        std::fs::create_dir_all(root.join("nested"))?;
        std::fs::write(root.join("zeta.txt"), "z")?;
        std::fs::write(root.join("alpha.log"), "a")?;
        std::fs::write(root.join("nested/beta.txt"), "b")?;

        let mut ctx = context(root.to_path_buf(), false);
        ctx.excludes = vec!["*.log".to_owned()];
        let (registry, provider) = registry(ctx);
        let output = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Discover)
                .with_parameter("root", root.to_string_lossy().into_owned())
                .with_parameter("recursive", true)
                .with_parameter("kind", "file"),
        )?;

        let locations = output.iter().map(|resource| resource.location.as_deref().unwrap()).collect::<Vec<_>>();
        assert_eq!(locations, vec![
            root.join("nested/beta.txt").to_string_lossy().as_ref(),
            root.join("zeta.txt").to_string_lossy().as_ref(),
        ]);
        assert!(output.iter().all(|resource| resource.kind.as_str() == "file"));
        assert!(output.iter().all(|resource| resource.provider.as_deref() == Some("filesystem")));
        Ok(())
    }

    #[test]
    fn discover_provider_does_not_follow_symlinks_or_descend_without_recursive_flag() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let root = temp.path();
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested)?;
        std::fs::write(nested.join("inside.txt"), "inside")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&nested, root.join("linked"))?;
        }
        let (registry, provider) = registry(context(root.to_path_buf(), false));
        let output = execute(
            &registry,
            provider.as_ref(),
            OperationRequest::new(OperationKind::Discover)
                .with_parameter("root", root.to_string_lossy().into_owned())
                .with_parameter("recursive", false),
        )?;
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].kind.as_str(), "directory");
        assert_eq!(output[0].location.as_deref(), Some(nested.to_string_lossy().as_ref()));
        Ok(())
    }

    #[test]
    fn provider_preflight_rejects_invalid_operation_parameters_without_io() {
        let temp = tempdir().unwrap();
        let (registry, _) = registry(context(temp.path().to_path_buf(), false));
        let mut plan = ExecutionPlan::new();
        plan.push(platform::provider::PlannedOperation {
            provider: "filesystem".to_owned(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("kind", "database")
                .with_parameter("name", "child"),
        });
        let error = registry.preview(&plan).unwrap_err();
        assert!(format!("{error:#}").contains("unsupported filesystem create kind"));
        assert!(!temp.path().join("child").exists());
    }

    #[test]
    fn provider_preflight_rejects_read_without_resources_before_execution() {
        let temp = tempdir().unwrap();
        let (registry, _) = registry(context(temp.path().to_path_buf(), false));
        let mut plan = ExecutionPlan::new();
        plan.push(platform::provider::PlannedOperation {
            provider: "filesystem".to_owned(),
            request: OperationRequest::new(OperationKind::Read),
        });
        assert!(format!("{:#}", registry.preview(&plan).unwrap_err())
            .contains("requires at least one file resource"));
    }
    #[test]
    fn filesystem_read_returns_binary_payload_without_polluting_resource_attributes() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("asset.bin");
        let bytes = vec![0, 255, 10, 13, 128];
        std::fs::write(&path, &bytes)?;
        let (registry, provider) = registry(context(temp.path().to_path_buf(), false));
        let resource = resource(&path, "file").with_attribute("purpose", "fixture");
        let mut plan = ExecutionPlan::new();
        plan.push(plan_operation(
            provider.as_ref(),
            OperationRequest::new(OperationKind::Read).with_inputs([resource.clone()]),
        )?);
        let results = registry.execute(&plan)?;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].output, vec![resource.clone()]);
        assert_eq!(results[0].payloads.len(), 1);
        assert_eq!(results[0].payloads[0].resource_id, resource.id);
        assert_eq!(results[0].payloads[0].bytes, bytes);
        assert_eq!(results[0].payloads[0].media_type.as_deref(), Some("application/octet-stream"));
        assert_eq!(results[0].output[0].attributes["purpose"], "fixture");
        Ok(())
    }

    #[test]
    fn filesystem_read_enforces_explicit_byte_limit() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let path = temp.path().join("large.txt");
        std::fs::write(&path, b"12345")?;
        let (registry, provider) = registry(context(temp.path().to_path_buf(), false));
        let request = OperationRequest::new(OperationKind::Read)
            .with_inputs([resource(&path, "file")])
            .with_parameter("max_bytes", 4);
        let mut plan = ExecutionPlan::new();
        plan.push(plan_operation(provider.as_ref(), request)?);
        let error = registry.execute(&plan).unwrap_err();
        assert!(format!("{error:#}").contains("max_bytes 4"));
        Ok(())
    }

    #[test]
    fn filesystem_read_limit_applies_to_the_entire_batch() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let first = temp.path().join("first.txt");
        let second = temp.path().join("second.txt");
        std::fs::write(&first, b"123")?;
        std::fs::write(&second, b"456")?;
        let (registry, provider) = registry(context(temp.path().to_path_buf(), false));
        let mut plan = ExecutionPlan::new();
        plan.push(plan_operation(
            provider.as_ref(),
            OperationRequest::new(OperationKind::Read)
                .with_inputs([resource(&first, "file"), resource(&second, "file")])
                .with_parameter("max_bytes", 5),
        )?);
        let error = registry.execute(&plan).unwrap_err();
        assert!(format!("{error:#}").contains("max_bytes 5"));
        Ok(())
    }

    #[test]
    fn filesystem_read_preflight_rejects_directories_and_empty_requests() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let directory = temp.path().join("folder");
        std::fs::create_dir(&directory)?;
        let (registry, _) = registry(context(temp.path().to_path_buf(), false));
        for request in [
            OperationRequest::new(OperationKind::Read),
            OperationRequest::new(OperationKind::Read).with_inputs([resource(&directory, "directory")]),
        ] {
            let mut plan = ExecutionPlan::new();
            plan.push(platform::provider::PlannedOperation {
                provider: "filesystem".to_owned(),
                request,
            });
            assert!(registry.preview(&plan).is_err());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn filesystem_read_refuses_symbolic_links() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempdir()?;
        let target = temp.path().join("target.txt");
        let link = temp.path().join("link.txt");
        std::fs::write(&target, "secret")?;
        symlink(&target, &link)?;
        let (registry, provider) = registry(context(temp.path().to_path_buf(), false));
        let mut plan = ExecutionPlan::new();
        plan.push(plan_operation(
            provider.as_ref(),
            OperationRequest::new(OperationKind::Read).with_inputs([resource(&link, "file")]),
        )?);
        let error = registry.execute(&plan).unwrap_err();
        assert!(format!("{error:#}").contains("symbolic-link"));
        Ok(())
    }

}
