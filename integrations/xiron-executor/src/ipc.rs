//! Versioned Unix-domain-socket transport between the native Xiron Go SDK
//! host and Bro's replaceable Rust XironExecutorSession.
//!
//! One connection carries one request/response. Execute connections remain
//! bidirectional so the Go host can send a cancellation control frame while
//! the Rust engine is executing. This transport is optional and Unix-only.
use crate::{
    CancellationToken, XironExecutorRequestContext, XironExecutorResponse,
    XironHealthResponse, XironInitializeRequest, XironInitializeResponse,
    XironShutdownResponse, XironExecutorSession,
    XIRON_IPC_PROTOCOL_VERSION,
};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::FileTypeExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
        Arc,
    },
    thread,
    time::Duration,
};

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const READ_POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_DRAIN_TIMEOUT_MS: u64 = 600_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum IpcRequest {
    Initialize {
        protocol_version: u32,
        request_id: String,
        request: XironInitializeRequest,
    },
    Execute {
        protocol_version: u32,
        request_id: String,
        context: XironExecutorRequestContext,
        params: Value,
    },
    Cancel {
        protocol_version: u32,
        request_id: String,
        target_request_id: String,
    },
    Health {
        protocol_version: u32,
        request_id: String,
    },
    Shutdown {
        protocol_version: u32,
        request_id: String,
        drain_timeout_ms: u64,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum IpcResponse {
    Initialize {
        protocol_version: u32,
        request_id: String,
        response: XironInitializeResponse,
    },
    Execute {
        protocol_version: u32,
        request_id: String,
        response: Box<XironExecutorResponse>,
    },
    Health {
        protocol_version: u32,
        request_id: String,
        response: XironHealthResponse,
    },
    Shutdown {
        protocol_version: u32,
        request_id: String,
        response: XironShutdownResponse,
    },
    Error {
        protocol_version: u32,
        request_id: String,
        error: String,
    },
}

impl IpcResponse {
    fn error(request_id: String, error: impl Into<String>) -> Self {
        Self::Error {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION,
            request_id,
            error: error.into(),
        }
    }
}

/// Serves a Bro Xiron session over a local Unix socket.
///
/// The server does not own the ExecutionEngine, provider registry, or durable
/// workflow state. It only provides a versioned transport to the injected
/// session. Each accepted connection is isolated on its own worker thread.
#[derive(Clone)]
pub struct XironIpcServer {
    session: XironExecutorSession,
    stopping: Arc<AtomicBool>,
}

impl XironIpcServer {
    pub fn new(session: XironExecutorSession) -> Self {
        Self {
            session,
            stopping: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Bind and serve a Unix socket. A pre-existing path is removed only when
    /// it is a socket; regular files and symlinks are never overwritten.
    pub fn serve_unix(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        let path = path.as_ref();
        if let Ok(metadata) = fs::symlink_metadata(path) {
            anyhow::ensure!(metadata.file_type().is_socket(),
                "refusing to replace non-socket IPC path '{}'", path.display());
            match UnixStream::connect(path) {
                Ok(_) => anyhow::bail!("Xiron IPC socket '{}' is already accepting connections", path.display()),
                Err(error) if matches!(error.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound) => {
                    fs::remove_file(path).with_context(|| format!("remove stale IPC socket '{}'", path.display()))?;
                }
                Err(error) => return Err(error).with_context(|| format!("probe existing IPC socket '{}'", path.display())),
            }
        }
        let listener = UnixListener::bind(path)
            .with_context(|| format!("bind Xiron IPC socket '{}'", path.display()))?;
        let result = self.serve(listener);
        let _ = fs::remove_file(path);
        result
    }

    /// Stop admission, wait for accepted work up to the supplied deadline,
    /// then stop accepting new IPC connections.
    pub fn shutdown(&self, drain_timeout: Duration) -> crate::XironShutdownResponse {
        self.session.shutdown();
        let drained = self.session.wait_for_drain(drain_timeout);
        let health = self.session.health();
        self.stopping.store(true, Ordering::Release);
        crate::XironShutdownResponse {
            draining: !drained,
            active_executions: health.active_executions,
        }
    }

    pub(crate) fn stop_accepting(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    /// Serve an already-bound listener. This form is useful for supervisors
    /// that own socket creation and permissions.
    pub fn serve(&self, listener: UnixListener) -> anyhow::Result<()> {
        listener.set_nonblocking(true).context("set Xiron IPC listener nonblocking")?;
        while !self.stopping.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let session = self.session.clone();
                    let stopping = self.stopping.clone();
                    thread::Builder::new()
                        .name("bro-xiron-ipc".into())
                        .spawn(move || {
                            let _ = handle_connection(stream, session, stopping);
                        })
                        .context("spawn Xiron IPC connection worker")?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(READ_POLL_INTERVAL);
                }
                Err(error) => return Err(error).context("accept Xiron IPC connection"),
            }
        }
        Ok(())
    }
}

fn handle_connection(
    stream: UnixStream,
    session: XironExecutorSession,
    stopping: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    stream.set_read_timeout(Some(READ_POLL_INTERVAL))?;
    let reader_stream = stream.try_clone()?;
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    let Some(first_frame) = read_frame(&mut reader)? else {
        return Ok(());
    };
    let request: IpcRequest = match serde_json::from_str(&first_frame) {
        Ok(request) => request,
        Err(error) => {
            write_response(&mut writer, &IpcResponse::error(String::new(), format!("invalid request frame: {error}")))?;
            return Ok(());
        }
    };

    match request {
        IpcRequest::Initialize { protocol_version, request_id, request } => {
            if let Err(error) = validate_envelope(protocol_version, &request_id) {
                write_response(&mut writer, &IpcResponse::error(request_id, error.to_string()))?;
                return Ok(());
            }
            match session.initialize(&request) {
                Ok(response) => write_response(&mut writer, &IpcResponse::Initialize {
                    protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id, response,
                })?,
                Err(error) => write_response(&mut writer, &IpcResponse::error(request_id, format!("{error:#}")))?,
            }
        }
        IpcRequest::Execute { protocol_version, request_id, context, params } => {
            if let Err(error) = validate_envelope(protocol_version, &request_id) {
                write_response(&mut writer, &IpcResponse::error(request_id, error.to_string()))?;
                return Ok(());
            }
            if !session.is_initialized() {
                write_response(&mut writer, &IpcResponse::error(request_id, "Xiron IPC session is not initialized"))?;
                return Ok(());
            }
            let cancellation_supported = session.supports_cancellation();
            let cancellation = CancellationToken::new();
            let worker_token = cancellation.clone();
            let worker_session = session.clone();
            let (sender, receiver) = mpsc::channel();
            thread::Builder::new()
                .name("bro-xiron-execute".into())
                .spawn(move || {
                    let response = worker_session.execute_request(
                        context,
                        &params,
                        cancellation_supported.then_some(worker_token),
                    );
                    let _ = sender.send(response);
                })
                .context("spawn Xiron execution worker")?;

            loop {
                match receiver.try_recv() {
                    Ok(response) => {
                        write_response(&mut writer, &IpcResponse::Execute {
                            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id, response: Box::new(response),
                        })?;
                        return Ok(());
                    }
                    Err(TryRecvError::Disconnected) => return Ok(()),
                    Err(TryRecvError::Empty) => {}
                }

                match read_frame(&mut reader) {
                    Ok(Some(frame)) => {
                        let control: IpcRequest = match serde_json::from_str(&frame) {
                            Ok(control) => control,
                            Err(error) => {
                                cancellation.cancel();
                                write_response(&mut writer, &IpcResponse::error(
                                    request_id, format!("invalid control frame: {error}"),
                                ))?;
                                return Ok(());
                            }
                        };
                        match control {
                            IpcRequest::Cancel { protocol_version, request_id: control_id, target_request_id }
                                if protocol_version == XIRON_IPC_PROTOCOL_VERSION
                                    && control_id == request_id
                                    && target_request_id == request_id =>
                            {
                                if cancellation_supported {
                                    cancellation.cancel();
                                } else {
                                    write_response(&mut writer, &IpcResponse::error(
                                        request_id, "cancellation was not negotiated",
                                    ))?;
                                    return Ok(());
                                }
                            }
                            _ => {
                                cancellation.cancel();
                                write_response(&mut writer, &IpcResponse::error(
                                    request_id, "only a matching cancel control frame is valid during execution",
                                ))?;
                                return Ok(());
                            }
                        }
                    }
                    Ok(None) => {
                        if cancellation_supported { cancellation.cancel(); }
                        return Ok(());
                    }
                    Err(error) if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                    Err(_) => {
                        if cancellation_supported { cancellation.cancel(); }
                        return Ok(());
                    }
                }
            }
        }
        IpcRequest::Health { protocol_version, request_id } => {
            if let Err(error) = validate_envelope(protocol_version, &request_id) {
                write_response(&mut writer, &IpcResponse::error(request_id, error.to_string()))?;
                return Ok(());
            }
            write_response(&mut writer, &IpcResponse::Health {
                protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id,
                response: session.health(),
            })?;
        }
        IpcRequest::Shutdown { protocol_version, request_id, drain_timeout_ms } => {
            if let Err(error) = validate_envelope(protocol_version, &request_id) {
                write_response(&mut writer, &IpcResponse::error(request_id, error.to_string()))?;
                return Ok(());
            }
            if drain_timeout_ms > MAX_DRAIN_TIMEOUT_MS {
                write_response(&mut writer, &IpcResponse::error(request_id, "drain_timeout_ms exceeds the 10 minute limit"))?;
                return Ok(());
            }
            session.shutdown();
            let drained = session.wait_for_drain(Duration::from_millis(drain_timeout_ms));
            let health = session.health();
            let response = XironShutdownResponse {
                draining: !drained,
                active_executions: health.active_executions,
            };
            // Publish the shutdown response before stopping the accept loop.
            // The process supervisor may exit as soon as the serving thread
            // returns, so the control worker must finish its final write first.
            write_response(&mut writer, &IpcResponse::Shutdown {
                protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id, response,
            })?;
            stopping.store(true, Ordering::Release);
        }
        IpcRequest::Cancel { request_id, .. } => {
            write_response(&mut writer, &IpcResponse::error(
                request_id, "cancel is valid only on an active execute connection",
            ))?;
        }
    }
    Ok(())
}

fn validate_envelope(protocol_version: u32, request_id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(protocol_version == XIRON_IPC_PROTOCOL_VERSION,
        "unsupported Bro IPC protocol version {protocol_version}");
    anyhow::ensure!(!request_id.trim().is_empty(), "IPC request_id is required");
    anyhow::ensure!(request_id.len() <= 128, "IPC request_id exceeds 128 bytes");
    Ok(())
}

fn read_frame(reader: &mut BufReader<UnixStream>) -> std::io::Result<Option<String>> {
    let mut frame = String::new();
    let bytes = reader.take((MAX_FRAME_BYTES + 1) as u64).read_line(&mut frame)?;
    if bytes == 0 { return Ok(None); }
    if bytes > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "IPC frame exceeds 8 MiB"));
    }
    if !frame.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "IPC frame must end with newline"));
    }
    Ok(Some(frame))
}

fn write_response(writer: &mut UnixStream, response: &IpcResponse) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(response)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "IPC response exceeds 8 MiB"));
    }
    writer.write_all(&bytes)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        XironExecutorAdapter, XironHostCapabilities,
        XIRON_EXECUTOR_PROTOCOL_VERSION,
    };
    use execution::ExecutionEngine;
    use provider::ExecutionStepResult;
    use provider::{ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview, PlannedOperation, ProviderOperationStatus};
    use std::{collections::BTreeMap, sync::{Arc, atomic::{AtomicUsize, Ordering}}};

    struct TestEngine { calls: AtomicUsize }
    impl ExecutionEngine for TestEngine {
        fn id(&self) -> &str { "ipc.test-engine" }
        fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
            Ok(ExecutionPlanPreview { version: plan.version, steps: plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionPlanStepPreview {
                step_index, provider: step.provider.clone(), operation: step.request.kind,
                inputs: step.request.inputs.clone(), parameters: step.request.parameters.clone(),
                idempotency_key: step.request.idempotency_key.clone(),
            }).collect() })
        }
        fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionStepResult {
                step_index, provider: step.provider.clone(), output: step.request.inputs.clone(),
                payloads: Vec::new(), metadata: None,
            }).collect())
        }
        fn operation_status(&self, _: &PlannedOperation) -> anyhow::Result<ProviderOperationStatus> {
            Ok(ProviderOperationStatus::Unknown)
        }
    }

    fn session() -> XironExecutorSession {
        let adapter = XironExecutorAdapter::new(Arc::new(TestEngine { calls: AtomicUsize::new(0) }))
            .with_host_capabilities(XironHostCapabilities { cancellation: true, suspend: true, max_concurrent_executions: 4 });
        XironExecutorSession::new(adapter)
    }

    fn round_trip(request: IpcRequest, session: XironExecutorSession) -> IpcResponse {
        let (server, mut client) = UnixStream::pair().unwrap();
        let server_session = session.clone();
        let worker = thread::spawn(move || handle_connection(server, server_session, Arc::new(AtomicBool::new(false))).unwrap());
        serde_json::to_writer(&mut client, &request).unwrap();
        client.write_all(b"\n").unwrap();
        client.flush().unwrap();
        let mut reader = BufReader::new(client);
        let mut response = String::new();
        reader.read_line(&mut response).unwrap();
        drop(reader);
        worker.join().unwrap();
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn initialize_health_and_shutdown_use_versioned_envelopes() {
        let session = session();
        let initialized = round_trip(IpcRequest::Initialize {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id: "init-1".into(),
            request: XironInitializeRequest {
                protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(), metadata: BTreeMap::new(),
            },
        }, session.clone());
        assert!(matches!(initialized, IpcResponse::Initialize { .. }));
        let health = round_trip(IpcRequest::Health {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id: "health-1".into(),
        }, session.clone());
        assert!(matches!(health, IpcResponse::Health { response: XironHealthResponse { ready: true, .. }, .. }));
        let shutdown = round_trip(IpcRequest::Shutdown {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id: "shutdown-1".into(), drain_timeout_ms: 10,
        }, session);
        assert!(matches!(shutdown, IpcResponse::Shutdown { response: XironShutdownResponse { draining: false, .. }, .. }));
    }

    #[test]
    fn execute_envelope_preserves_native_context_and_returns_controlled_response() {
        let session = session();
        let _ = round_trip(IpcRequest::Initialize {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id: "init-exec".into(),
            request: XironInitializeRequest {
                protocol_version: XIRON_EXECUTOR_PROTOCOL_VERSION.into(), metadata: BTreeMap::new(),
            },
        }, session.clone());
        let response = round_trip(IpcRequest::Execute {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION,
            request_id: "execute-1".into(),
            context: XironExecutorRequestContext {
                execution_id: "exec-1".into(), correlation_id: "corr-1".into(),
                attempt_id: "attempt-2".into(), logical_operation_id: "logical-1".into(),
                timeout_ms: 1000,
                resume: Some(crate::XironResumeRequest {
                    cause: "signal".into(), signal_name: "approval".into(),
                    delivery_id: "delivery-1".into(), payload: BTreeMap::new(),
                }),
            },
            params: serde_json::json!({}),
        }, session);
        match response {
            IpcResponse::Execute { response, .. } => {
                assert!(response.error.unwrap().contains("missing params.bro"));
            }
            other => panic!("unexpected IPC response: {other:?}"),
        }
    }

    #[test]
    fn host_runtime_bootstraps_real_socket_and_owns_shutdown() {
        use crate::{host::XironHostRuntime, XironHostCapabilities};
        use std::time::Duration;

        let directory = std::env::temp_dir().join(format!("bro-xiron-runtime-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("host.sock");
        let runtime = XironHostRuntime::start(
            &path,
            Arc::new(TestEngine { calls: AtomicUsize::new(0) }),
            XironHostCapabilities { cancellation: true, suspend: true, max_concurrent_executions: 2 },
            Duration::from_secs(2),
        ).unwrap();
        assert_eq!(runtime.socket_path(), path);

        let mut client = UnixStream::connect(&path).unwrap();
        serde_json::to_writer(&mut client, &serde_json::json!({
            "operation":"initialize","protocol_version":XIRON_IPC_PROTOCOL_VERSION,
            "request_id":"runtime-init","request":{
                "protocol_version":XIRON_EXECUTOR_PROTOCOL_VERSION,"metadata":{}
            }
        })).unwrap();
        client.write_all(b"\n").unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        let response: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["kind"], "initialize");
        assert_eq!(response["response"]["features"], serde_json::json!(["cancellation","suspend"]));

        let stopped = runtime.shutdown(Duration::from_secs(2)).unwrap();
        assert!(!stopped.draining);
        assert!(!path.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn refuses_to_take_over_an_active_socket_path() {
        let directory = std::env::temp_dir().join(format!("bro-xiron-active-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("active.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = XironIpcServer::new(session());
        assert!(server.serve_unix(&path).is_err());
        assert!(UnixStream::connect(&path).is_ok());
        drop(listener);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn refuses_to_replace_regular_files_with_socket_paths() {
        let directory = std::env::temp_dir().join(format!("bro-xiron-ipc-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("not-a-socket");
        fs::write(&path, "preserve").unwrap();
        let server = XironIpcServer::new(session());
        assert!(server.serve_unix(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "preserve");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn rejects_oversized_response_frames_before_writing() {
        let (mut writer, mut reader) = UnixStream::pair().unwrap();
        let response = IpcResponse::error("large".into(), "x".repeat(MAX_FRAME_BYTES));
        let error = write_response(&mut writer, &response).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        drop(writer);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert!(bytes.is_empty());
    }

    #[test]
    fn rejects_wrong_protocol_and_oversized_request_identity() {
        let wrong = round_trip(IpcRequest::Health {
            protocol_version: 99, request_id: "bad".into(),
        }, session());
        assert!(matches!(wrong, IpcResponse::Error { .. }));
        let invalid = round_trip(IpcRequest::Health {
            protocol_version: XIRON_IPC_PROTOCOL_VERSION, request_id: "x".repeat(129),
        }, session());
        assert!(matches!(invalid, IpcResponse::Error { .. }));
    }
}
