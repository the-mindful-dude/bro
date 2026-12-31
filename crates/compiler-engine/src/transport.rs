//! gRPC adapter for the normative BCEP v1 protobuf service.
//!
//! The adapter delegates to the same deterministic registry used by native
//! providers. It does not introduce a second provider-selection path.

use crate::{
    CompilerDiagnostic, CompilerEngineDescriptor, CompilerRegistry, DiagnosticSeverity,
    ProtocolVersion, BCEP_MAJOR, BCEP_MINOR,
};
use futures_core::Stream;
use std::{collections::{BTreeMap, HashMap, HashSet, VecDeque}, pin::Pin, sync::{Arc, Mutex}};
use tonic::{Request, Response, Status};

#[allow(clippy::result_large_err)]
pub mod proto {
    tonic::include_proto!("bro.bcep.v1");
}

use proto::{
    compiler_engine_server::CompilerEngine as CompilerEngineRpc,
    compile_event, CancelStatus, CompileEvent, CompileFinished, CompilerArtifact as WireArtifact,
    CompilerDiagnostic as WireDiagnostic, CompilerEngineDescriptor as WireDescriptor,
    CompilerTarget as WireTarget, DiagnosticSeverity as WireSeverity,
};

type CompileStream = Pin<Box<dyn Stream<Item = Result<CompileEvent, Status>> + Send + 'static>>;

/// Retains a bounded history so Cancel can distinguish a completed request from
/// an ID that has never been observed, without allowing unbounded memory growth.
const COMPLETED_REQUEST_HISTORY: usize = 4096;

#[derive(Default)]
struct RequestTracker {
    active: HashMap<String, crate::CompileContext>,
    completed: HashSet<String>,
    completion_order: VecDeque<String>,
}

impl RequestTracker {
    fn begin(&mut self, request_id: String, context: crate::CompileContext) -> bool {
        if self.active.contains_key(&request_id) || self.completed.contains(&request_id) {
            return false;
        }
        self.active.insert(request_id, context);
        true
    }

    fn finish(&mut self, request_id: String) {
        self.active.remove(&request_id);
        if self.completed.insert(request_id.clone()) {
            self.completion_order.push_back(request_id);
        }
        while self.completion_order.len() > COMPLETED_REQUEST_HISTORY {
            if let Some(expired) = self.completion_order.pop_front() {
                self.completed.remove(&expired);
            }
        }
    }

    fn cancel(&self, request_id: &str) -> CancelStatus {
        if let Some(context) = self.active.get(request_id) {
            context.cancel();
            CancelStatus::CancelAccepted
        } else if self.completed.contains(request_id) {
            CancelStatus::AlreadyCompleted
        } else {
            CancelStatus::UnknownRequest
        }
    }
}

/// A BCEP service bound to one explicitly selected provider in the host registry.
pub struct BcepGrpcService {
    registry: Arc<CompilerRegistry>,
    provider_id: String,
    descriptor: CompilerEngineDescriptor,
    requests: Arc<Mutex<RequestTracker>>,
}

impl BcepGrpcService {
    pub fn new(
        registry: Arc<CompilerRegistry>,
        provider_id: impl Into<String>,
    ) -> Result<Self, crate::CompilerHostError> {
        let provider_id = provider_id.into();
        let descriptor = registry
            .descriptors()
            .into_iter()
            .find(|descriptor| descriptor.provider_id == provider_id)
            .ok_or_else(|| crate::CompilerHostError::new(
                "BCEP_PROVIDER_NOT_FOUND",
                format!("compiler provider '{}' is not registered", provider_id),
            ))?;
        Ok(Self { registry, provider_id, descriptor, requests: Arc::new(Mutex::new(RequestTracker::default())) })
    }

    pub fn descriptor(&self) -> &CompilerEngineDescriptor {
        &self.descriptor
    }
}

fn target_to_wire(target: &crate::CompilerTarget) -> WireTarget {
    WireTarget {
        triple: target.triple.clone(),
        abi: target.abi.clone(),
        artifact_format: target.artifact_format.clone(),
    }
}

fn descriptor_to_wire(descriptor: &CompilerEngineDescriptor) -> WireDescriptor {
    WireDescriptor {
        provider_id: descriptor.provider_id.clone(),
        provider_version: descriptor.provider_version.clone(),
        protocol: Some(proto::ProtocolVersion {
            major: descriptor.protocol.major,
            minor: descriptor.protocol.minor,
        }),
        supported_ir_schemas: descriptor.supported_ir_schemas.iter().copied().collect(),
        targets: descriptor.targets.iter().map(target_to_wire).collect(),
        capabilities: descriptor.capabilities.iter().cloned().collect(),
        supported_dialects: descriptor.supported_dialects.iter().map(|(dialect_id, contract_version)| {
            proto::DialectSupport { dialect_id: dialect_id.clone(), contract_version: *contract_version }
        }).collect(),
    }
}

fn diagnostic_to_wire(diagnostic: &CompilerDiagnostic) -> WireDiagnostic {
    WireDiagnostic {
        severity: match diagnostic.severity {
            DiagnosticSeverity::Info => WireSeverity::DiagnosticInfo as i32,
            DiagnosticSeverity::Warning => WireSeverity::DiagnosticWarning as i32,
            DiagnosticSeverity::Error => WireSeverity::DiagnosticError as i32,
        },
        code: diagnostic.code.clone(),
        message: diagnostic.message.clone(),
        function: diagnostic.function.clone().unwrap_or_default(),
        block: diagnostic.block.clone().unwrap_or_default(),
        source_id: String::new(),
        start_byte: 0,
        end_byte: 0,
    }
}

#[tonic::async_trait]
impl CompilerEngineRpc for BcepGrpcService {
    type CompileStream = CompileStream;

    async fn describe(
        &self,
        _request: Request<proto::DescribeRequest>,
    ) -> Result<Response<WireDescriptor>, Status> {
        Ok(Response::new(descriptor_to_wire(&self.descriptor)))
    }

    async fn compile(
        &self,
        request: Request<proto::CompileRequest>,
    ) -> Result<Response<Self::CompileStream>, Status> {
        let wire = request.into_inner();
        if wire.request_id.trim().is_empty() {
            return Err(Status::invalid_argument("request_id cannot be empty"));
        }
        let target = wire.target.ok_or_else(|| Status::invalid_argument("target is required"))?;
        let module = serde_json::from_slice(&wire.verified_program_ir_json)
            .map_err(|error| Status::invalid_argument(format!("invalid ProgramIR JSON: {error}")))?;
        let mut dialects = Vec::with_capacity(wire.dialect_contracts_json.len());
        for contract in wire.dialect_contracts_json {
            dialects.push(serde_json::from_slice(&contract)
                .map_err(|error| Status::invalid_argument(format!("invalid dialect contract JSON: {error}")))?);
        }
        let options: BTreeMap<String, serde_json::Value> = if wire.canonical_options_json.is_empty() {
            BTreeMap::new()
        } else {
            serde_json::from_slice(&wire.canonical_options_json)
                .map_err(|error| Status::invalid_argument(format!("invalid canonical options JSON: {error}")))?
        };
        let compile_request = crate::CompileRequest {
            request_id: wire.request_id.clone(),
            module,
            ir_schema: wire.ir_schema,
            target: crate::CompilerTarget {
                triple: target.triple,
                abi: target.abi,
                artifact_format: target.artifact_format,
            },
            dialects,
            required_capabilities: wire.required_capabilities.into_iter().collect(),
            options,
        };

        let registry = Arc::clone(&self.registry);
        let provider_id = self.provider_id.clone();
        let descriptor = self.descriptor.clone();
        let request_id = wire.request_id;
        let context = crate::CompileContext::new();
        self.requests.lock()
            .map_err(|_| Status::internal("request tracker is poisoned"))?
            .begin(request_id.clone(), context.clone());
        if !self.requests.lock()
            .map_err(|_| Status::internal("request tracker is poisoned"))?
            .active.contains_key(&request_id) {
            return Err(Status::already_exists("request_id has already been used"));
        }
        let result = tokio::task::spawn_blocking(move || registry.compile_with_context(&provider_id, &compile_request, &context))
            .await
            .map_err(|error| Status::internal(format!("compiler task failed: {error}")));
        self.requests.lock()
            .map_err(|_| Status::internal("request tracker is poisoned"))?
            .finish(request_id.clone());
        let result = result?;

        let (diagnostics, artifacts, success) = match result {
            Ok(response) => {
                let success = !response.artifacts.is_empty()
                    && !response.diagnostics.iter().any(|item| item.severity == DiagnosticSeverity::Error);
                (response.diagnostics, response.artifacts, success)
            }
            Err(error) => (
                vec![CompilerDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: error.code,
                    message: error.message,
                    function: None,
                    block: None,
                }],
                Vec::new(),
                false,
            ),
        };

        let mut events = Vec::with_capacity(diagnostics.len() + artifacts.len() + 1);
        for diagnostic in &diagnostics {
            events.push(Ok(CompileEvent {
                event: Some(compile_event::Event::Diagnostic(diagnostic_to_wire(diagnostic))),
            }));
        }
        for artifact in artifacts {
            events.push(Ok(CompileEvent {
                event: Some(compile_event::Event::Artifact(WireArtifact {
                    artifact_id: artifact.artifact_id,
                    media_type: artifact.media_type,
                    target: Some(target_to_wire(&artifact.target)),
                    content: artifact.bytes,
                    content_sha256: artifact.content_sha256,
                })),
            }));
        }
        events.push(Ok(CompileEvent {
            event: Some(compile_event::Event::Finished(CompileFinished {
                request_id,
                provider_id: descriptor.provider_id,
                provider_version: descriptor.provider_version,
                success,
            })),
        }));
        Ok(Response::new(Box::pin(tokio_stream::iter(events))))
    }

    async fn cancel(&self, request: Request<proto::CancelRequest>) -> Result<Response<proto::CancelResponse>, Status> {
        let request_id = request.into_inner().request_id;
        if request_id.trim().is_empty() { return Err(Status::invalid_argument("request_id cannot be empty")); }
        let status = self.requests.lock()
            .map_err(|_| Status::internal("request tracker is poisoned"))?
            .cancel(&request_id);
        Ok(Response::new(proto::CancelResponse { status: status as i32 }))
    }

    async fn health(
        &self,
        _request: Request<proto::HealthRequest>,
    ) -> Result<Response<proto::HealthResponse>, Status> {
        Ok(Response::new(proto::HealthResponse {
            ready: true,
            status: format!("ready:{}", self.descriptor.provider_id),
        }))
    }
}

/// Convert the host's protocol version to the wire representation used by clients.
pub fn host_protocol_version() -> ProtocolVersion {
    ProtocolVersion { major: BCEP_MAJOR, minor: BCEP_MINOR }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompilerTarget, ProtocolVersion};
    use std::collections::{BTreeMap, BTreeSet};

    fn descriptor() -> CompilerEngineDescriptor {
        CompilerEngineDescriptor {
            provider_id: "test.provider".into(),
            provider_version: "1.2.3".into(),
            protocol: ProtocolVersion::default(),
            supported_ir_schemas: [1].into_iter().collect(),
            targets: vec![CompilerTarget {
                triple: "bro-portable".into(),
                abi: "bro-vm-v1".into(),
                artifact_format: "bro-bytecode-v1".into(),
            }],
            supported_dialects: BTreeMap::new(),
            capabilities: BTreeSet::new(),
        }
    }

    #[test]
    fn request_tracker_distinguishes_active_completed_and_unknown_ids() {
        let mut tracker = RequestTracker::default();
        assert_eq!(tracker.cancel("missing"), CancelStatus::UnknownRequest);
        let context = crate::CompileContext::new();
        assert!(tracker.begin("compile-1".into(), context.clone()));
        assert_eq!(tracker.cancel("compile-1"), CancelStatus::CancelAccepted);
        assert!(context.is_cancelled());
        tracker.finish("compile-1".into());
        assert_eq!(tracker.cancel("compile-1"), CancelStatus::AlreadyCompleted);
        assert!(!tracker.begin("compile-1".into(), crate::CompileContext::new()));
    }

    #[test]
    fn request_tracker_bounds_completed_request_history() {
        let mut tracker = RequestTracker::default();
        for index in 0..=COMPLETED_REQUEST_HISTORY {
            let request_id = format!("request-{index}");
            assert!(tracker.begin(request_id.clone(), crate::CompileContext::new()));
            tracker.finish(request_id);
        }
        assert_eq!(tracker.completion_order.len(), COMPLETED_REQUEST_HISTORY);
        assert_eq!(tracker.cancel("request-0"), CancelStatus::UnknownRequest);
        assert_eq!(
            tracker.cancel(&format!("request-{COMPLETED_REQUEST_HISTORY}")),
            CancelStatus::AlreadyCompleted
        );
    }

    #[test]
    fn descriptor_mapping_preserves_all_negotiated_contracts() {
        let mut descriptor = descriptor();
        descriptor.supported_dialects.insert("sample.math".into(), 2);
        descriptor.capabilities.insert("debug-info".into());
        let wire = descriptor_to_wire(&descriptor);
        assert_eq!(wire.provider_id, "test.provider");
        assert_eq!(wire.protocol.unwrap().major, 1);
        assert_eq!(wire.supported_ir_schemas, vec![1]);
        assert_eq!(wire.supported_dialects[0].contract_version, 2);
        assert_eq!(wire.capabilities, vec!["debug-info"]);
        assert_eq!(wire.targets[0].abi, "bro-vm-v1");
    }

    #[test]
    fn diagnostic_mapping_preserves_severity_and_identity() {
        let diagnostic = CompilerDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "BCEP_TEST".into(),
            message: "expected".into(),
            function: Some("main".into()),
            block: Some("entry".into()),
        };
        let wire = diagnostic_to_wire(&diagnostic);
        assert_eq!(wire.severity, WireSeverity::DiagnosticError as i32);
        assert_eq!(wire.code, "BCEP_TEST");
        assert_eq!(wire.function, "main");
        assert_eq!(wire.block, "entry");
    }
}
