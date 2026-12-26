//! Filesystem-backed implementation of Bro's provider contract.
//!
//! This adapter deliberately delegates mutations to the existing command
//! managers. Their batch validation, rollback, recovery, dry-run and symlink
//! protections remain the single source of filesystem safety semantics.

use super::{
    copy::CopyManager,
    create::CreateManager,
    delete::DeleteManager,
    r#move::MoveManager,
    write::WriteManager,
};
use crate::{
    app::context::AppContext,
    language::PipelineStage,
    output::{
        contract::ResourceDescriptor,
        filesystem::ResourceType,
        report::CommandReport,
    },
    provider::{
        OperationKind, PlannedOperation, ProviderCapabilities, ResourceProvider,
    },
};
use anyhow::{Context, bail};
use serde_json::Value;
use std::path::PathBuf;

pub(crate) struct FilesystemProvider {
    context: AppContext,
}

impl FilesystemProvider {
    pub(crate) fn new(context: AppContext) -> Self {
        Self { context }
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

    fn report_output(report: CommandReport, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(
            report.exit_code == 0,
            "filesystem {} operation failed: {}",
            operation.request.kind.as_str(),
            report.messages.iter().map(|message| message.text.as_str()).collect::<Vec<_>>().join("; ")
        );
        let output = report.output.with_context(|| format!(
            "filesystem {} operation did not return typed resource output",
            operation.request.kind.as_str()
        ))?;
        output.validate()?;
        Ok(output.items)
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
        ])
    }

    fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
        anyhow::ensure!(operation.provider == self.id(),
            "filesystem provider received operation for '{}'", operation.provider);
        let paths = self.paths(&operation.request.inputs)?;
        let report = match operation.request.kind {
            OperationKind::Copy => {
                let destination = PathBuf::from(Self::string_parameter(operation, "destination")?);
                CopyManager.execute_pipeline(&self.context, paths, destination)?
            }
            OperationKind::Move => {
                let destination = PathBuf::from(Self::string_parameter(operation, "destination")?);
                MoveManager.execute_pipeline(&self.context, paths, destination)?
            }
            OperationKind::Delete => {
                let expected = operation.request.parameters.get("kind")
                    .and_then(Value::as_str)
                    .map(|kind| ResourceType::parse(kind)
                        .with_context(|| format!("unsupported filesystem delete kind '{kind}'")))
                    .transpose()?;
                DeleteManager.execute_pipeline(&self.context, paths, expected)?
            }
            OperationKind::Create => {
                let kind = Self::string_parameter(operation, "kind")?;
                let resource_type = ResourceType::parse(kind)
                    .with_context(|| format!("unsupported filesystem create kind '{kind}'"))?;
                let name = Self::string_parameter(operation, "name")?;
                let targets = paths.into_iter().map(|path| path.join(name)).collect();
                CreateManager.execute_pipeline(&self.context, targets, resource_type)?
            }
            OperationKind::Write => {
                let content = Self::string_parameter(operation, "content")?.to_owned();
                WriteManager.execute_pipeline(&self.context, paths, content)?
            }
            OperationKind::Discover | OperationKind::Read => {
                bail!("filesystem provider does not yet expose '{}' through the resource provider API",
                    operation.request.kind.as_str())
            }
        };
        Self::report_output(report, operation)
    }
}

/// Translate a filesystem pipeline stage into a provider request. Selection
/// stages intentionally return None because they are pure language operations.
pub(crate) fn request_for_stage(
    stage: &PipelineStage,
    resources: &[ResourceDescriptor],
) -> anyhow::Result<Option<crate::provider::OperationRequest>> {
    use crate::provider::OperationRequest;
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
    Ok(Some(request.with_inputs(resources.iter().cloned())))
}
