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
use execution::{ExecutionEngine, ProviderExecutionEngine};
use provider::{ProviderRegistry, ResourceProvider};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};


/// Host-owned composition builder for a production Xiron executor process.
/// Supply either a custom ExecutionEngine or one or more ResourceProviders.
/// No filesystem provider or persistence backend is installed implicitly.
pub struct XironHostBuilder {
    socket_path: PathBuf,
    engine: Option<Arc<dyn ExecutionEngine>>,
    providers: Vec<Arc<dyn ResourceProvider>>,
    identity: Arc<dyn OperationIdentityStrategy>,
    capabilities: XironHostCapabilities,
    startup_timeout: Duration,
}

impl XironHostBuilder {
    pub fn new(socket_path: impl AsRef<Path>) -> Self {
        Self {
            socket_path: socket_path.as_ref().to_path_buf(),
            engine: None,
            providers: Vec::new(),
            identity: Arc::new(LogicalOperationIdentityV2),
            capabilities: XironHostCapabilities::default(),
            startup_timeout: Duration::from_secs(10),
        }
    }

    pub fn with_provider(mut self, provider: Arc<dyn ResourceProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    pub fn with_engine(mut self, engine: Arc<dyn ExecutionEngine>) -> Self {
        self.engine = Some(engine);
        self
    }

    pub fn with_identity_strategy(mut self, identity: Arc<dyn OperationIdentityStrategy>) -> Self {
        self.identity = identity;
        self
    }

    pub fn with_capabilities(mut self, capabilities: XironHostCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn with_startup_timeout(mut self, timeout: Duration) -> Self {
        self.startup_timeout = timeout;
        self
    }

    pub fn start(self) -> anyhow::Result<XironHostRuntime> {
        anyhow::ensure!(!self.socket_path.as_os_str().is_empty(), "Xiron host socket path is required");
        anyhow::ensure!(!self.startup_timeout.is_zero(), "Xiron host startup timeout must be positive");
        let engine = self.resolve_engine()?;
        XironHostRuntime::start_with_identity(
            self.socket_path, engine, self.identity, self.capabilities, self.startup_timeout,
        )
    }

    fn resolve_engine(&self) -> anyhow::Result<Arc<dyn ExecutionEngine>> {
        if let Some(engine) = &self.engine {
            anyhow::ensure!(self.providers.is_empty(),
                "Xiron host cannot combine a custom ExecutionEngine with provider registrations");
            anyhow::ensure!(!engine.id().trim().is_empty(),
                "Xiron host ExecutionEngine identifier cannot be empty");
            return Ok(engine.clone());
        }
        anyhow::ensure!(!self.providers.is_empty(),
            "Xiron host requires a custom ExecutionEngine or at least one ResourceProvider");
        let mut registry = ProviderRegistry::new();
        for provider in &self.providers {
            registry.register(provider.clone())?;
        }
        Ok(Arc::new(ProviderExecutionEngine::new(registry)))
    }
}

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


#[cfg(test)]
mod tests {
    use super::*;
    use provider::{
        memory::MemoryProvider, ExecutionPlan, OperationKind, OperationRequest,
        PlannedOperation, ProviderOperationStatus,
    };
    use resource::ResourceDescriptor;

    #[test]
    fn provider_builder_executes_and_reconciles_real_mutation() -> anyhow::Result<()> {
        let memory = Arc::new(MemoryProvider::new());
        let engine = XironHostBuilder::new("unused.sock")
            .with_provider(memory.clone()).resolve_engine()?;
        assert_eq!(engine.id(), "bro.provider-engine");
        let resource = ResourceDescriptor::new(
            "records/production-host", "record", Some("memory://records/production-host")
        )?;
        let operation = PlannedOperation {
            provider: "memory".into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(resource)?)
                .with_idempotency_key("host-builder-create-v1"),
        };
        let mut plan = ExecutionPlan::new();
        plan.push(operation.clone());
        assert_eq!(engine.preview(&plan)?.steps.len(), 1);
        let results = engine.execute(&plan)?;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].output[0].provider.as_deref(), Some("memory"));
        assert_eq!(memory.len()?, 1);
        match engine.operation_status(&operation)? {
            ProviderOperationStatus::Committed(output) => {
                assert_eq!(output.resources[0].id, "records/production-host");
            }
            status => anyhow::bail!("expected committed provider status, got {status:?}"),
        }
        Ok(())
    }

    #[test]
    fn provider_builder_rejects_duplicate_provider_identities() {
        let builder = XironHostBuilder::new("unused.sock")
            .with_provider(Arc::new(MemoryProvider::new()))
            .with_provider(Arc::new(MemoryProvider::new()));
        assert!(builder.resolve_engine().is_err());
    }

    #[test]
    fn provider_builder_rejects_missing_or_ambiguous_engine_configuration() {
        assert!(XironHostBuilder::new("unused.sock").resolve_engine().is_err());
        let builder = XironHostBuilder::new("unused.sock")
            .with_provider(Arc::new(MemoryProvider::new()))
            .with_engine(Arc::new(ProviderExecutionEngine::empty()));
        assert!(builder.resolve_engine().is_err());
    }
}
