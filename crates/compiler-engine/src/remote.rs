//! Synchronous CompilerEngine adapter for remote BCEP v1 providers.
//!
//! The adapter negotiates the provider descriptor once, then translates the
//! transport-neutral request/response contract to the generated gRPC binding.
//! Network work runs on a dedicated Tokio runtime thread so callers may use
//! this trait from synchronous hosts without nesting Tokio runtimes.

use crate::{
    transport::proto::{
        compiler_engine_client::CompilerEngineClient, compile_event,
        CompileRequest as WireCompileRequest, DescribeRequest, HealthRequest, CancelRequest,
        CancelStatus, CompilerTarget as WireTarget, DiagnosticSeverity as WireSeverity,
    },
    CompilerArtifact, CompilerDiagnostic, CompilerEngine, CompilerEngineDescriptor,
    CompilerHostError, CompilerTarget, CompileRequest, CompileResponse, DiagnosticSeverity,
    ProtocolVersion, BCEP_MAJOR, BCEP_MINOR,
};
use std::{collections::{BTreeMap, BTreeSet}, time::Duration};
use crate::RemoteTransportSecurity;
use tonic::transport::{Channel, Endpoint};

/// Resource limits applied while receiving a remote compilation response.
#[derive(Debug, Clone)]
pub struct RemoteCompilerLimits {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_artifact_bytes: usize,
    pub max_response_bytes: usize,
    pub max_events: usize,
}

impl Default for RemoteCompilerLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(300),
            max_artifact_bytes: 256 * 1024 * 1024,
            max_response_bytes: 512 * 1024 * 1024,
            max_events: 100_000,
        }
    }
}

impl RemoteCompilerLimits {
    fn validate(&self) -> Result<(), CompilerHostError> {
        if self.connect_timeout.is_zero() || self.request_timeout.is_zero() {
            return Err(CompilerHostError::new(
                "BCEP_REMOTE_LIMITS_INVALID",
                "connection and request deadlines must be greater than zero",
            ));
        }
        if self.max_artifact_bytes > self.max_response_bytes || self.max_events == 0 {
            return Err(CompilerHostError::new(
                "BCEP_REMOTE_LIMITS_INVALID",
                "artifact limit cannot exceed the response limit and event limit must be non-zero",
            ));
        }
        Ok(())
    }
}

/// A remote provider that conforms to the BCEP gRPC service.
#[derive(Clone)]
pub struct RemoteCompilerEngine {
    channel: Channel,
    descriptor: CompilerEngineDescriptor,
    limits: RemoteCompilerLimits,
}

impl RemoteCompilerEngine {
    /// Connects to a provider, obtains its descriptor, and rejects incompatible
    /// protocol versions before the provider can be registered with a host.
    pub async fn connect(
        uri: impl Into<String>,
        limits: RemoteCompilerLimits,
    ) -> Result<Self, CompilerHostError> {
        Self::connect_with_security(uri, limits, RemoteTransportSecurity::default()).await
    }

    /// Connects using an explicit transport trust policy. HTTPS certificate
    /// verification is always enabled; there is no insecure-skip-verify mode.
    pub async fn connect_with_security(
        uri: impl Into<String>,
        limits: RemoteCompilerLimits,
        security: RemoteTransportSecurity,
    ) -> Result<Self, CompilerHostError> {
        limits.validate()?;
        let uri = uri.into();
        let endpoint = Endpoint::from_shared(uri.clone())
            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_ENDPOINT_INVALID", error.to_string()))?;
        let endpoint = security.configure_endpoint(&uri, endpoint)?
            .connect_timeout(limits.connect_timeout)
            .timeout(limits.request_timeout);
        let channel = tokio::time::timeout(limits.connect_timeout, endpoint.connect())
            .await
            .map_err(|_| CompilerHostError::new("BCEP_REMOTE_CONNECT_TIMEOUT", "provider connection timed out"))?
            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_CONNECT_FAILED", error.to_string()))?;

        let mut client = CompilerEngineClient::new(channel.clone());
        let wire = tokio::time::timeout(
            limits.request_timeout,
            client.describe(DescribeRequest {}),
        )
        .await
        .map_err(|_| CompilerHostError::new("BCEP_REMOTE_DESCRIBE_TIMEOUT", "provider descriptor request timed out"))?
        .map_err(|error| CompilerHostError::new("BCEP_REMOTE_DESCRIBE_FAILED", error.to_string()))?
        .into_inner();

        let protocol = wire.protocol.ok_or_else(|| {
            CompilerHostError::new("BCEP_REMOTE_DESCRIPTOR_INVALID", "provider omitted its protocol version")
        })?;
        let descriptor = CompilerEngineDescriptor {
            provider_id: wire.provider_id,
            provider_version: wire.provider_version,
            protocol: ProtocolVersion { major: protocol.major, minor: protocol.minor },
            supported_ir_schemas: wire.supported_ir_schemas.into_iter().collect(),
            targets: wire.targets.into_iter().map(|target| CompilerTarget {
                triple: target.triple,
                abi: target.abi,
                artifact_format: target.artifact_format,
            }).collect(),
            supported_dialects: wire.supported_dialects.into_iter()
                .map(|dialect| (dialect.dialect_id, dialect.contract_version))
                .collect::<BTreeMap<_, _>>(),
            capabilities: wire.capabilities.into_iter().collect::<BTreeSet<_>>(),
        };
        descriptor.validate()?;
        security.validate_provider(&uri, &descriptor)?;
        if descriptor.protocol.major != BCEP_MAJOR {
            return Err(CompilerHostError::new(
                "BCEP_PROTOCOL_MAJOR_UNSUPPORTED",
                format!("remote provider implements BCEP major {}, host supports {}", descriptor.protocol.major, BCEP_MAJOR),
            ));
        }
        if descriptor.protocol.minor > BCEP_MINOR {
            return Err(CompilerHostError::new(
                "BCEP_PROTOCOL_MINOR_UNSUPPORTED",
                format!("remote provider requires BCEP minor {}, host supports {}", descriptor.protocol.minor, BCEP_MINOR),
            ));
        }

        Ok(Self { channel, descriptor, limits })
    }

    /// Returns the negotiated immutable descriptor.
    pub fn negotiated_descriptor(&self) -> &CompilerEngineDescriptor {
        &self.descriptor
    }

    /// Checks provider readiness using the negotiated endpoint and request deadline.
    pub async fn health(&self) -> Result<(), CompilerHostError> {
        let mut client = CompilerEngineClient::new(self.channel.clone());
        let response = tokio::time::timeout(
            self.limits.request_timeout,
            client.health(HealthRequest {}),
        )
        .await
        .map_err(|_| CompilerHostError::new("BCEP_REMOTE_HEALTH_TIMEOUT", "provider health check timed out"))?
        .map_err(|error| CompilerHostError::new("BCEP_REMOTE_HEALTH_FAILED", error.to_string()))?
        .into_inner();
        if !response.ready {
            return Err(CompilerHostError::new(
                "BCEP_REMOTE_NOT_READY",
                if response.status.is_empty() { "provider is not ready".into() } else { response.status },
            ));
        }
        Ok(())
    }

    async fn compile_remote(
        channel: Channel,
        descriptor: CompilerEngineDescriptor,
        limits: RemoteCompilerLimits,
        request: CompileRequest,
        context: crate::CompileContext,
    ) -> Result<CompileResponse, CompilerHostError> {
        let module = serde_json::to_vec(&request.module)
            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_REQUEST_ENCODE", error.to_string()))?;
        let dialect_contracts_json = request.dialects.iter()
            .map(serde_json::to_vec)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_REQUEST_ENCODE", error.to_string()))?;
        let canonical_options_json = serde_json::to_vec(&request.options)
            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_REQUEST_ENCODE", error.to_string()))?;
        let wire_request = WireCompileRequest {
            request_id: request.request_id.clone(),
            verified_program_ir_json: module,
            ir_schema: request.ir_schema,
            target: Some(WireTarget {
                triple: request.target.triple.clone(),
                abi: request.target.abi.clone(),
                artifact_format: request.target.artifact_format.clone(),
            }),
            required_capabilities: request.required_capabilities.iter().cloned().collect(),
            canonical_options_json,
            source_provenance_json: "{}".into(),
            dialect_contracts_json,
        };

        let mut client = CompilerEngineClient::new(channel.clone());
        let deadline = tokio::time::Instant::now() + limits.request_timeout;
        let mut compile_call = Box::pin(client.compile(wire_request));
        let mut cancellation_sent = false;
        let response = tokio::select! {
            result = tokio::time::timeout_at(deadline, &mut compile_call) => {
                result
                    .map_err(|_| CompilerHostError::new("BCEP_REMOTE_COMPILE_TIMEOUT", "remote compilation exceeded its deadline"))?
                    .map_err(|error| CompilerHostError::new("BCEP_REMOTE_COMPILE_FAILED", error.to_string()))?
            }
            _ = wait_for_cancellation(context.clone()) => {
                loop {
                    match send_cancel(channel.clone(), request.request_id.clone(), deadline).await? {
                        CancelStatus::CancelAccepted => return Err(CompilerHostError::new(
                            "BCEP_REMOTE_COMPILE_CANCELLED",
                            "provider accepted the cancellation request",
                        )),
                        CancelStatus::AlreadyCompleted | CancelStatus::UnknownRequest => {
                            // The compile RPC may not have registered its active
                            // request yet, or completion may have won the race.
                            // Keep the original RPC future alive and retry Cancel.
                            tokio::select! {
                                result = tokio::time::timeout_at(deadline, &mut compile_call) => {
                                    break result
                                        .map_err(|_| CompilerHostError::new("BCEP_REMOTE_COMPILE_TIMEOUT", "remote compilation exceeded its deadline"))?
                                        .map_err(|error| CompilerHostError::new("BCEP_REMOTE_COMPILE_FAILED", error.to_string()))?;
                                }
                                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
                            }
                        }
                        CancelStatus::CancellationUnsupported => return Err(CompilerHostError::new(
                            "BCEP_REMOTE_CANCELLATION_UNSUPPORTED",
                            "remote provider does not support request cancellation",
                        )),
                        CancelStatus::Unspecified => return Err(CompilerHostError::new(
                            "BCEP_REMOTE_CANCEL_STATUS_INVALID",
                            "provider returned an unspecified cancellation status",
                        )),
                    }
                }
            }
        };
        // A cancellation signal observed after the provider has completed must
        // not cause a second Cancel request while the terminal stream is read.
        if context.is_cancelled() {
            cancellation_sent = true;
        }
        let mut stream = response.into_inner();
        let mut diagnostics = Vec::new();
        let mut artifacts = Vec::new();
        let mut response_bytes = 0usize;
        let mut event_count = 0usize;
        let mut terminal = None;
        loop {
            let event = if cancellation_sent {
                tokio::time::timeout_at(deadline, stream.message())
                    .await
                    .map_err(|_| CompilerHostError::new("BCEP_REMOTE_STREAM_TIMEOUT", "remote compile stream stalled beyond its deadline"))?
                    .map_err(|error| CompilerHostError::new("BCEP_REMOTE_STREAM_FAILED", error.to_string()))?
            } else {
                tokio::select! {
                    result = tokio::time::timeout_at(deadline, stream.message()) => {
                        result
                            .map_err(|_| CompilerHostError::new("BCEP_REMOTE_STREAM_TIMEOUT", "remote compile stream stalled beyond its deadline"))?
                            .map_err(|error| CompilerHostError::new("BCEP_REMOTE_STREAM_FAILED", error.to_string()))?
                    }
                    _ = wait_for_cancellation(context.clone()) => {
                        let status = send_cancel(channel.clone(), request.request_id.clone(), deadline).await?;
                        match status {
                            CancelStatus::CancelAccepted => return Err(CompilerHostError::new(
                                "BCEP_REMOTE_COMPILE_CANCELLED",
                                "provider accepted the cancellation request",
                            )),
                            CancelStatus::AlreadyCompleted | CancelStatus::UnknownRequest => {
                                // Completion won the race. Keep consuming the stream so
                                // the caller receives the authoritative terminal result.
                                cancellation_sent = true;
                                continue;
                            }
                            CancelStatus::CancellationUnsupported => return Err(CompilerHostError::new(
                                "BCEP_REMOTE_CANCELLATION_UNSUPPORTED",
                                "remote provider does not support request cancellation",
                            )),
                            CancelStatus::Unspecified => return Err(CompilerHostError::new(
                                "BCEP_REMOTE_CANCEL_STATUS_INVALID",
                                "provider returned an unspecified cancellation status",
                            )),
                        }
                    }
                }
            };
            let Some(event) = event else { break };
            if terminal.is_some() {
                return Err(CompilerHostError::new("BCEP_REMOTE_EVENT_AFTER_FINISH", "provider emitted an event after its terminal result"));
            }
            event_count = event_count.checked_add(1)
                .ok_or_else(|| CompilerHostError::new("BCEP_REMOTE_EVENT_LIMIT", "event count overflowed"))?;
            if event_count > limits.max_events {
                return Err(CompilerHostError::new("BCEP_REMOTE_EVENT_LIMIT", format!("compile stream exceeds the {} event limit", limits.max_events)));
            }
            match event.event {
                Some(compile_event::Event::Progress(progress)) => {
                    response_bytes = response_bytes.saturating_add(progress.message.len());
                    if response_bytes > limits.max_response_bytes {
                        return Err(CompilerHostError::new("BCEP_REMOTE_RESPONSE_LIMIT", format!("response exceeds the {} byte limit", limits.max_response_bytes)));
                    }
                    if progress.percent > 100 {
                        return Err(CompilerHostError::new("BCEP_REMOTE_PROGRESS_INVALID", "provider progress exceeded 100 percent"));
                    }
                }
                Some(compile_event::Event::Diagnostic(diagnostic)) => {
                    response_bytes = response_bytes
                        .saturating_add(diagnostic.code.len())
                        .saturating_add(diagnostic.message.len())
                        .saturating_add(diagnostic.function.len())
                        .saturating_add(diagnostic.block.len())
                        .saturating_add(diagnostic.source_id.len());
                    if response_bytes > limits.max_response_bytes {
                        return Err(CompilerHostError::new("BCEP_REMOTE_RESPONSE_LIMIT", format!("response exceeds the {} byte limit", limits.max_response_bytes)));
                    }
                    let severity = match WireSeverity::try_from(diagnostic.severity).ok() {
                        Some(WireSeverity::DiagnosticInfo) => DiagnosticSeverity::Info,
                        Some(WireSeverity::DiagnosticWarning) => DiagnosticSeverity::Warning,
                        Some(WireSeverity::DiagnosticError) => DiagnosticSeverity::Error,
                        _ => return Err(CompilerHostError::new("BCEP_REMOTE_DIAGNOSTIC_INVALID", "provider emitted an unspecified diagnostic severity")),
                    };
                    diagnostics.push(CompilerDiagnostic {
                        severity,
                        code: diagnostic.code,
                        message: diagnostic.message,
                        function: (!diagnostic.function.is_empty()).then_some(diagnostic.function),
                        block: (!diagnostic.block.is_empty()).then_some(diagnostic.block),
                    });
                }
                Some(compile_event::Event::Artifact(artifact)) => {
                    let artifact_size = artifact.content.len();
                    if artifact_size > limits.max_artifact_bytes {
                        return Err(CompilerHostError::new("BCEP_REMOTE_ARTIFACT_LIMIT", format!("artifact exceeds the {} byte limit", limits.max_artifact_bytes)));
                    }
                    response_bytes = response_bytes.checked_add(artifact_size)
                        .ok_or_else(|| CompilerHostError::new("BCEP_REMOTE_RESPONSE_LIMIT", "response byte count overflowed"))?;
                    if response_bytes > limits.max_response_bytes {
                        return Err(CompilerHostError::new("BCEP_REMOTE_RESPONSE_LIMIT", format!("response exceeds the {} byte limit", limits.max_response_bytes)));
                    }
                    let target = artifact.target.ok_or_else(|| {
                        CompilerHostError::new("BCEP_REMOTE_ARTIFACT_INVALID", "provider artifact omitted its target")
                    })?;
                    artifacts.push(CompilerArtifact {
                        artifact_id: artifact.artifact_id,
                        media_type: artifact.media_type,
                        target: CompilerTarget {
                            triple: target.triple,
                            abi: target.abi,
                            artifact_format: target.artifact_format,
                        },
                        content_sha256: artifact.content_sha256,
                        bytes: artifact.content,
                    });
                }
                Some(compile_event::Event::Finished(finished)) => {
                    if finished.request_id != request.request_id
                        || finished.provider_id != descriptor.provider_id
                        || finished.provider_version != descriptor.provider_version
                    {
                        return Err(CompilerHostError::new("BCEP_REMOTE_FINISH_IDENTITY", "terminal result identity does not match the negotiated provider and request"));
                    }
                    terminal = Some(finished.success);
                }
                None => return Err(CompilerHostError::new("BCEP_REMOTE_EVENT_EMPTY", "provider emitted an empty compile event")),
            }
        }

        let success = terminal.ok_or_else(|| {
            CompilerHostError::new("BCEP_REMOTE_TERMINAL_MISSING", "provider closed the compile stream without a terminal result")
        })?;
        for artifact in &artifacts {
            if artifact.artifact_id.trim().is_empty() || artifact.media_type.trim().is_empty() {
                return Err(CompilerHostError::new("BCEP_REMOTE_ARTIFACT_INVALID", "artifact id and media type must be non-empty"));
            }
            if artifact.target != request.target {
                return Err(CompilerHostError::new("BCEP_REMOTE_ARTIFACT_TARGET", "remote provider returned an artifact for a different target or ABI"));
            }
            if !artifact.validate_digest() {
                return Err(CompilerHostError::new("BCEP_REMOTE_ARTIFACT_DIGEST", format!("remote artifact '{}' failed SHA-256 validation", artifact.artifact_id)));
            }
        }
        let has_error = diagnostics.iter().any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error);
        if success && (artifacts.is_empty() || has_error) {
            return Err(CompilerHostError::new("BCEP_REMOTE_SUCCESS_INVALID", "provider marked compilation successful without artifacts or with error diagnostics"));
        }
        if !success && (!artifacts.is_empty() || !has_error) {
            return Err(CompilerHostError::new("BCEP_REMOTE_FAILURE_INVALID", "failed compilation must include an error diagnostic and no artifacts"));
        }
        // Preserve structured diagnostics for the shared host registry to validate.
        Ok(CompileResponse {
            request_id: request.request_id,
            provider_id: descriptor.provider_id,
            provider_version: descriptor.provider_version,
            artifacts,
            diagnostics,
        })
    }
}

impl CompilerEngine for RemoteCompilerEngine {
    fn descriptor(&self) -> CompilerEngineDescriptor {
        self.descriptor.clone()
    }

    fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError> {
        self.compile_with_context(request, &crate::CompileContext::new())
    }

    fn compile_with_context(
        &self,
        request: &CompileRequest,
        context: &crate::CompileContext,
    ) -> Result<CompileResponse, CompilerHostError> {
        context.check_cancelled()?;
        let channel = self.channel.clone();
        let descriptor = self.descriptor.clone();
        let limits = self.limits.clone();
        let request = request.clone();
        let context = context.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| CompilerHostError::new("BCEP_REMOTE_RUNTIME", error.to_string()))?;
            runtime.block_on(Self::compile_remote(channel, descriptor, limits, request, context))
        })
        .join()
        .map_err(|_| CompilerHostError::new("BCEP_REMOTE_THREAD_PANIC", "remote compiler worker thread panicked"))?
    }
}


async fn wait_for_cancellation(context: crate::CompileContext) {
    while !context.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn send_cancel(
    channel: Channel,
    request_id: String,
    deadline: tokio::time::Instant,
) -> Result<CancelStatus, CompilerHostError> {
    let mut client = CompilerEngineClient::new(channel);
    let response = tokio::time::timeout_at(
        deadline,
        client.cancel(CancelRequest { request_id }),
    ).await
        .map_err(|_| CompilerHostError::new("BCEP_REMOTE_CANCEL_TIMEOUT", "provider cancellation request timed out"))?
        .map_err(|error| CompilerHostError::new("BCEP_REMOTE_CANCEL_FAILED", error.to_string()))?
        .into_inner();
    CancelStatus::try_from(response.status).map_err(|_| CompilerHostError::new(
        "BCEP_REMOTE_CANCEL_STATUS_INVALID",
        format!("provider returned unknown cancellation status {}", response.status),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limits_bound_individual_and_aggregate_artifacts() {
        let limits = RemoteCompilerLimits::default();
        assert!(limits.max_artifact_bytes <= limits.max_response_bytes);
        assert!(limits.max_events > 0);
        assert!(limits.connect_timeout < limits.request_timeout);
    }

    #[test]
    fn wire_diagnostic_severity_is_not_silently_defaulted() {
        assert_eq!(WireSeverity::try_from(99).ok(), None);
    }

    #[test]
    fn rejects_inconsistent_remote_resource_limits() {
        let defaults = RemoteCompilerLimits::default();
        let limits = RemoteCompilerLimits {
            max_artifact_bytes: defaults.max_response_bytes + 1,
            ..defaults
        };
        assert_eq!(limits.validate().unwrap_err().code, "BCEP_REMOTE_LIMITS_INVALID");

        let limits = RemoteCompilerLimits {
            request_timeout: Duration::ZERO,
            ..RemoteCompilerLimits::default()
        };
        assert_eq!(limits.validate().unwrap_err().code, "BCEP_REMOTE_LIMITS_INVALID");
    }
}
