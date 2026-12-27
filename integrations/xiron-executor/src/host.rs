//! Production process bootstrap for the optional Xiron IPC host.
//!
//! The embedding application supplies its ExecutionEngine and capability
//! policy. This module owns only adapter/session/server composition and
//! process-local socket lifecycle; provider selection and engine construction
//! remain host responsibilities.
use crate::{
    ipc::XironIpcServer, LogicalOperationIdentityV2, OperationIdentityStrategy,
    XironExecutorAdapter, XironExecutorSession, XironHostCapabilities,
    XironShutdownResponse,
};
use execution::ExecutionEngine;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Owns the serving thread and session lifecycle for one local Xiron host.
pub struct XironHostRuntime {
    socket_path: PathBuf,
    server: XironIpcServer,
    worker: Option<JoinHandle<anyhow::Result<()>>>,
}

impl XironHostRuntime {
    /// Start a host using Bro's default delivery-aware operation identity.
    pub fn start(
        socket_path: impl AsRef<Path>,
        engine: Arc<dyn ExecutionEngine>,
        capabilities: XironHostCapabilities,
        startup_timeout: Duration,
    ) -> anyhow::Result<Self> {
        Self::start_with_identity(
            socket_path,
            engine,
            Arc::new(LogicalOperationIdentityV2),
            capabilities,
            startup_timeout,
        )
    }

    /// Start a host with an explicitly replaceable identity strategy.
    pub fn start_with_identity(
        socket_path: impl AsRef<Path>,
        engine: Arc<dyn ExecutionEngine>,
        identity: Arc<dyn OperationIdentityStrategy>,
        capabilities: XironHostCapabilities,
        startup_timeout: Duration,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!socket_path.as_ref().as_os_str().is_empty(), "Xiron host socket path is required");
        anyhow::ensure!(!startup_timeout.is_zero(), "Xiron host startup timeout must be positive");
        let socket_path = socket_path.as_ref().to_path_buf();
        let adapter = XironExecutorAdapter::with_identity_strategy(engine, identity)
            .with_host_capabilities(capabilities);
        let server = XironIpcServer::new(XironExecutorSession::new(adapter));
        let serving = server.clone();
        let path = socket_path.clone();
        let worker = thread::Builder::new()
            .name("bro-xiron-host".into())
            .spawn(move || serving.serve_unix(path))
            .map_err(|error| anyhow::anyhow!("spawn Xiron host server: {error}"))?;

        let deadline = Instant::now() + startup_timeout;
        loop {
            if worker.is_finished() {
                server.stop_accepting();
                let result = worker.join().map_err(|_| anyhow::anyhow!("Xiron host server thread panicked"))?;
                return Err(result.err().unwrap_or_else(|| anyhow::anyhow!("Xiron host server stopped before becoming ready")));
            }
            match std::os::unix::net::UnixStream::connect(&socket_path) {
                Ok(stream) => {
                    drop(stream);
                    return Ok(Self { socket_path, server, worker: Some(worker) });
                }
                Err(error) if Instant::now() < deadline => {
                    let _ = error;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => {
                    server.stop_accepting();
                    let _ = worker.join();
                    return Err(anyhow::anyhow!(
                        "Xiron host socket '{}' did not become ready: {error}", socket_path.display()
                    ));
                }
            }
        }
    }

    pub fn socket_path(&self) -> &Path { &self.socket_path }


    /// Wait for a remote IPC shutdown request and join the serving thread.
    /// This is intended for process entry points that delegate shutdown to
    /// the Go SDK host's Shutdown callback.
    pub fn wait(mut self) -> anyhow::Result<()> {
        self.join_server()
    }

    /// Gracefully stop accepting work and join the server thread.
    /// If the drain deadline expires, the returned error reports outstanding
    /// work; accepted operations are not force-killed.
    pub fn shutdown(mut self, drain_timeout: Duration) -> anyhow::Result<XironShutdownResponse> {
        let response = self.server.shutdown(drain_timeout);
        self.join_server()?;
        if response.draining {
            anyhow::bail!(
                "Xiron host shutdown timed out with {} active executions",
                response.active_executions
            );
        }
        Ok(response)
    }

    fn join_server(&mut self) -> anyhow::Result<()> {
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| anyhow::anyhow!("Xiron host server thread panicked"))??;
        }
        Ok(())
    }
}

impl Drop for XironHostRuntime {
    fn drop(&mut self) {
        self.server.stop_accepting();
        let _ = self.join_server();
    }
}
