//! Supervised lifecycle for out-of-process BCEP compiler providers.
//!
//! The supervisor owns the child process and a stable registry-facing provider
//! handle. A provider restart swaps the remote channel behind that handle, so
//! CompilerRegistry registration does not need to change.

use compiler_engine::{
    CompilerEngine, CompilerEngineDescriptor, CompilerHostError, CompileRequest,
    CompileResponse, RemoteCompilerEngine, RemoteCompilerLimits, RemoteTransportSecurity,
};
use crate::sandbox::{PreparedIsolation, ProviderIsolationPolicy};
use crate::cgroup::{CgroupV2Limits, PreparedCgroup};
use crate::identity::ProviderExecutionIdentity;
use crate::network::ProviderNetworkPolicy;
use crate::seccomp::ProviderSeccompPolicy;
use crate::capabilities::ProviderCapabilityPolicy;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::PathBuf,
    process::ExitStatus,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{Instant, sleep, timeout_at},
};

#[derive(Debug, Clone)]
pub struct RestartPolicy {
    /// Number of additional process starts allowed after the initial start.
    pub max_restarts: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            max_restarts: 3,
            initial_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderProcessSpec {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    /// Explicit provider environment variables.
    pub env: BTreeMap<OsString, OsString>,
    /// Whether to inherit the host environment in addition to explicit entries.
    /// Defaults to false to prevent accidental credential/environment leakage.
    pub inherit_environment: bool,
    pub endpoint: String,
    pub remote_limits: RemoteCompilerLimits,
    pub remote_security: RemoteTransportSecurity,
    pub startup_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub health_interval: Duration,
    pub restart_policy: RestartPolicy,
    /// Kernel-enforced per-process resource ceilings. None preserves OS defaults.
    pub resource_limits: ProcessResourceLimits,
    /// Optional host-owned OS filesystem confinement policy.
    pub isolation: ProviderIsolationPolicy,
    /// Optional aggregate Linux cgroup v2 limits for the provider process tree.
    pub cgroup_limits: Option<CgroupV2Limits>,
    /// Optional unprivileged Linux UID/GID for the provider process tree.
    pub execution_identity: Option<ProviderExecutionIdentity>,
    /// Optional host-owned network isolation policy.
    pub network: ProviderNetworkPolicy,
    /// Optional Linux seccomp syscall filtering profile.
    pub seccomp: ProviderSeccompPolicy,
    /// Optional Linux capability bounding-set reduction.
    pub capabilities: ProviderCapabilityPolicy,
}

/// Optional kernel-enforced limits applied before executing a provider.
/// Limits are inherited by descendants. Values are hard ceilings, not hints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessResourceLimits {
    /// Maximum CPU time in seconds (RLIMIT_CPU on Unix).
    pub cpu_time_seconds: Option<u64>,
    /// Maximum virtual address space in bytes (RLIMIT_AS on Unix).
    pub address_space_bytes: Option<u64>,
    /// Maximum size of an individual file the provider may create (RLIMIT_FSIZE).
    pub file_size_bytes: Option<u64>,
    /// Maximum number of open file descriptors (RLIMIT_NOFILE).
    pub open_files: Option<u64>,
    /// Maximum number of processes for the provider's user (RLIMIT_NPROC, Linux).
    pub process_count: Option<u64>,
}

impl ProviderProcessSpec {
    pub fn new(executable: impl Into<PathBuf>, endpoint: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            inherit_environment: false,
            endpoint: endpoint.into(),
            remote_limits: RemoteCompilerLimits::default(),
            remote_security: RemoteTransportSecurity::default(),
            startup_timeout: Duration::from_secs(20),
            shutdown_timeout: Duration::from_secs(5),
            health_interval: Duration::from_secs(2),
            restart_policy: RestartPolicy::default(),
            resource_limits: ProcessResourceLimits::default(),
            isolation: ProviderIsolationPolicy::default(),
            cgroup_limits: None,
            execution_identity: None,
            network: ProviderNetworkPolicy::Disabled,
            seccomp: ProviderSeccompPolicy::Disabled,
            capabilities: ProviderCapabilityPolicy::Disabled,
        }
    }
}

/// Stable provider handle suitable for ordinary CompilerRegistry registration.
/// The supervisor replaces the underlying channel after a successful restart.
#[derive(Clone)]
pub struct ManagedCompilerEngine {
    descriptor: CompilerEngineDescriptor,
    remote: Arc<RwLock<RemoteCompilerEngine>>,
}

impl ManagedCompilerEngine {
    fn new(remote: RemoteCompilerEngine) -> Self {
        Self {
            descriptor: remote.negotiated_descriptor().clone(),
            remote: Arc::new(RwLock::new(remote)),
        }
    }

    fn replace(&self, remote: RemoteCompilerEngine) -> Result<(), CompilerHostError> {
        let next = remote.negotiated_descriptor();
        if next != &self.descriptor {
            return Err(CompilerHostError::new(
                "BCEP_SUPERVISOR_DESCRIPTOR_CHANGED",
                "restarted provider descriptor differs from the initially negotiated contract",
            ));
        }
        *self.remote.write().map_err(|_| {
            CompilerHostError::new("BCEP_SUPERVISOR_LOCK_POISONED", "managed provider lock was poisoned")
        })? = remote;
        Ok(())
    }

    pub async fn health(&self) -> Result<(), CompilerHostError> {
        let remote = self.remote.read().map_err(|_| {
            CompilerHostError::new("BCEP_SUPERVISOR_LOCK_POISONED", "managed provider lock was poisoned")
        })?.clone();
        remote.health().await
    }
}

impl CompilerEngine for ManagedCompilerEngine {
    fn descriptor(&self) -> CompilerEngineDescriptor {
        self.descriptor.clone()
    }

    fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompilerHostError> {
        self.compile_with_context(request, &compiler_engine::CompileContext::new())
    }

    fn compile_with_context(
        &self,
        request: &CompileRequest,
        context: &compiler_engine::CompileContext,
    ) -> Result<CompileResponse, CompilerHostError> {
        // Clone the channel adapter while holding the lock only briefly. A
        // concurrent supervisor restart can then rebind the stable handle
        // without blocking an in-flight compile or losing its cancellation.
        let remote = self.remote.read().map_err(|_| {
            CompilerHostError::new("BCEP_SUPERVISOR_LOCK_POISONED", "managed provider lock was poisoned")
        })?.clone();
        remote.compile_with_context(request, context)
    }
}

/// Owns a compiler child, negotiates readiness, monitors exit state, and
/// performs bounded restart/shutdown operations.
pub struct CompilerProcessSupervisor {
    spec: ProviderProcessSpec,
    child: Option<Child>,
    cgroup: Option<PreparedCgroup>,
    provider: ManagedCompilerEngine,
    restart_count: u32,
    last_exit: Option<ExitStatus>,
}

impl CompilerProcessSupervisor {
    pub async fn start(spec: ProviderProcessSpec) -> Result<Self, CompilerHostError> {
        validate_spec(&spec)?;
        let (child, remote, cgroup) = spawn_and_connect(&spec).await?;
        Ok(Self {
            spec,
            child: Some(child),
            cgroup,
            provider: ManagedCompilerEngine::new(remote),
            restart_count: 0,
            last_exit: None,
        })
    }

    pub fn provider(&self) -> ManagedCompilerEngine {
        self.provider.clone()
    }

    pub fn restart_count(&self) -> u32 {
        self.restart_count
    }

    pub fn last_exit(&self) -> Option<ExitStatus> {
        self.last_exit
    }

    /// Checks both the child-process state and the provider Health RPC.
    pub async fn health(&mut self) -> Result<(), CompilerHostError> {
        let (_pid, status) = {
            let child = self.child.as_mut().ok_or_else(|| {
                CompilerHostError::new("BCEP_SUPERVISOR_STOPPED", "provider process is stopped")
            })?;
            let pid = child.id();
            let status = child.try_wait().map_err(|error| {
                CompilerHostError::new("BCEP_SUPERVISOR_WAIT_FAILED", error.to_string())
            })?;
            (pid, status)
        };
        if let Some(status) = status {
            #[cfg(unix)]
            if let Some(pid) = _pid {
                kill_process_group(pid)?;
            }
            if let Some(cgroup) = self.cgroup.as_mut() {
                let _ = cgroup.kill_all();
                let _ = cgroup.cleanup(self.spec.shutdown_timeout).await;
            }
            self.last_exit = Some(status);
            self.child = None;
            self.cgroup = None;
            return Err(CompilerHostError::new(
                "BCEP_SUPERVISOR_PROCESS_EXITED",
                format!("compiler provider exited unexpectedly with status {status}"),
            ));
        }
        self.provider.health().await
    }

    /// Restarts the child with bounded exponential backoff. The stable provider
    /// handle remains registered and is atomically rebound to the new channel.
    pub async fn restart(&mut self) -> Result<(), CompilerHostError> {
        let mut stop_error = None;
        if let Some(cgroup) = self.cgroup.as_mut() {
            if let Err(error) = cgroup.kill_all() { stop_error = Some(error); }
        }
        let child_stop = if let Some(mut child) = self.child.take() {
            terminate(&mut child, self.spec.shutdown_timeout).await
        } else {
            Ok(())
        };
        if let Some(cgroup) = self.cgroup.as_mut() {
            if let Err(error) = cgroup.cleanup(self.spec.shutdown_timeout).await {
                if stop_error.is_none() { stop_error = Some(error); }
            }
        }
        self.cgroup = None;
        if let Some(error) = stop_error { return Err(error); }
        child_stop?;

        let policy = self.spec.restart_policy.clone();
        let mut last_error = None;
        for attempt in 0..policy.max_restarts {
            if attempt > 0 {
                let multiplier = 1u32.checked_shl(attempt.saturating_sub(1)).unwrap_or(u32::MAX);
                let delay = policy.initial_backoff.saturating_mul(multiplier).min(policy.max_backoff);
                sleep(delay).await;
            }

            match spawn_and_connect(&self.spec).await {
                Ok((child, remote, cgroup)) => {
                    if let Err(error) = self.provider.replace(remote) {
                        let mut child = child;
                        let _ = terminate(&mut child, self.spec.shutdown_timeout).await;
                        return Err(error);
                    }
                    self.child = Some(child);
                    self.cgroup = cgroup;
                    self.restart_count = self.restart_count.saturating_add(1);
                    self.last_exit = None;
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
        }

        Err(last_error.unwrap_or_else(|| {
            CompilerHostError::new("BCEP_SUPERVISOR_RESTART_FAILED", "provider restart policy exhausted")
        }))
    }

    /// Restarts only when the child has exited; healthy providers are untouched.
    pub async fn ensure_ready(&mut self) -> Result<(), CompilerHostError> {
        match self.health().await {
            Ok(()) => Ok(()),
            Err(error) if is_recoverable_provider_error(&error) => self.restart().await,
            Err(error) => Err(error),
        }
    }

    /// Runs periodic process/Health checks until the shutdown signal changes to
    /// true or its sender is dropped. Failed process checks invoke the bounded
    /// restart policy; unrecoverable restart failures are returned to the host.
    pub async fn monitor(
        &mut self,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), CompilerHostError> {
        if *shutdown.borrow() {
            return self.shutdown().await;
        }
        loop {
            tokio::select! {
                _ = sleep(self.spec.health_interval) => {
                    self.ensure_ready().await?;
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        return self.shutdown().await;
                    }
                }
            }
        }
    }

    /// Terminates and reaps the child within the configured shutdown deadline.
    pub async fn shutdown(&mut self) -> Result<(), CompilerHostError> {
        let mut stop_error = None;
        if let Some(cgroup) = self.cgroup.as_mut() {
            if let Err(error) = cgroup.kill_all() { stop_error = Some(error); }
        }
        let child_stop = if let Some(mut child) = self.child.take() {
            terminate(&mut child, self.spec.shutdown_timeout).await
        } else {
            Ok(())
        };
        if let Some(cgroup) = self.cgroup.as_mut() {
            if let Err(error) = cgroup.cleanup(self.spec.shutdown_timeout).await {
                if stop_error.is_none() { stop_error = Some(error); }
            }
        }
        self.cgroup = None;
        if let Some(error) = stop_error { return Err(error); }
        child_stop?;
        Ok(())
    }
}

impl Drop for CompilerProcessSupervisor {
    fn drop(&mut self) {
        // kill_on_drop covers the direct child; terminate its process group as
        // well so provider-spawned workers do not survive an abandoned host.
        #[cfg(unix)]
        if let Some(cgroup) = self.cgroup.as_mut() { let _ = cgroup.kill_all(); }
        if let Some(pid) = self.child.as_ref().and_then(Child::id) {
            let _ = kill_process_group(pid);
        }
        let _ = self.child.take();
        self.cgroup = None;
    }
}

fn validate_spec(spec: &ProviderProcessSpec) -> Result<(), CompilerHostError> {
    if spec.executable.as_os_str().is_empty() || spec.endpoint.trim().is_empty() {
        return Err(CompilerHostError::new(
            "BCEP_SUPERVISOR_SPEC_INVALID",
            "provider executable and endpoint must be non-empty",
        ));
    }
    if spec.startup_timeout.is_zero() || spec.shutdown_timeout.is_zero() || spec.health_interval.is_zero() {
        return Err(CompilerHostError::new(
            "BCEP_SUPERVISOR_SPEC_INVALID",
            "startup, shutdown, and health-check intervals must be greater than zero",
        ));
    }
    if spec.restart_policy.max_backoff < spec.restart_policy.initial_backoff {
        return Err(CompilerHostError::new(
            "BCEP_SUPERVISOR_SPEC_INVALID",
            "maximum restart backoff cannot be less than initial backoff",
        ));
    }
    if let Some(limits) = &spec.cgroup_limits {
        limits.validate()?;
    }
    if let Some(identity) = &spec.execution_identity {
        identity.validate()?;
    }
    spec.network.validate()?;
    spec.seccomp.validate()?;
    let _ = spec.capabilities.prepare()?;
    for (name, value) in [
        ("CPU time", spec.resource_limits.cpu_time_seconds),
        ("address space", spec.resource_limits.address_space_bytes),
        ("file size", spec.resource_limits.file_size_bytes),
        ("open files", spec.resource_limits.open_files),
        ("process count", spec.resource_limits.process_count),
    ] {
        if value == Some(0) {
            return Err(CompilerHostError::new(
                "BCEP_SUPERVISOR_SPEC_INVALID",
                format!("{name} resource limit must be greater than zero"),
            ));
        }
        #[cfg(unix)]
        if value.is_some_and(|value| libc::rlim_t::try_from(value).is_err()) {
            return Err(CompilerHostError::new(
                "BCEP_SUPERVISOR_SPEC_INVALID",
                format!("{name} resource limit exceeds the host platform range"),
            ));
        }
    }
    Ok(())
}

async fn spawn_and_connect(
    spec: &ProviderProcessSpec,
) -> Result<(Child, RemoteCompilerEngine, Option<PreparedCgroup>), CompilerHostError> {
    let isolation = PreparedIsolation::prepare(
        &spec.isolation,
        &spec.executable,
        spec.execution_identity.as_ref().map(|identity| identity.uid),
    )?;
    let cgroup = spec.cgroup_limits.as_ref().map(PreparedCgroup::prepare).transpose()?;
    let mut command = Command::new(&spec.executable);
    if !spec.inherit_environment {
        command.env_clear();
    }
    command
        .args(&spec.args)
        .envs(spec.env.iter());
    if let Some(isolation) = isolation.as_ref() {
        command
            .current_dir(isolation.workspace())
            .env("HOME", isolation.workspace())
            .env("TMPDIR", isolation.workspace())
            .env("TMP", isolation.workspace())
            .env("TEMP", isolation.workspace());
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    configure_child_process(
        &mut command,
        ChildProcessConfig {
            limits: &spec.resource_limits,
            isolation: isolation.as_ref(),
            cgroup: cgroup.as_ref(),
            identity: spec.execution_identity.as_ref(),
            network: spec.network.clone(),
            seccomp: spec.seccomp,
            capabilities: spec.capabilities,
        },
    )?;
    let mut child = command.spawn().map_err(|error| {
        CompilerHostError::new(
            "BCEP_SUPERVISOR_SPAWN_FAILED",
            format!("cannot launch '{}': {error}", spec.executable.display()),
        )
    })?;

    let deadline = Instant::now() + spec.startup_timeout;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| {
            CompilerHostError::new("BCEP_SUPERVISOR_WAIT_FAILED", error.to_string())
        })? {
            return Err(CompilerHostError::new(
                "BCEP_SUPERVISOR_STARTUP_EXITED",
                format!("provider exited during startup with status {status}"),
            ));
        }

        match timeout_at(
            deadline,
            RemoteCompilerEngine::connect_with_security(spec.endpoint.clone(), spec.remote_limits.clone(), spec.remote_security.clone()),
        ).await {
            Ok(Ok(remote)) => loop {
                match timeout_at(deadline, remote.health()).await {
                    Ok(Ok(())) => return Ok((child, remote, cgroup)),
                    Ok(Err(error)) if is_retryable_health_error(&error)
                        && Instant::now() < deadline => sleep(Duration::from_millis(100)).await,
                    Ok(Err(error)) => {
                        let _ = terminate(&mut child, spec.shutdown_timeout).await;
                        return Err(error);
                    }
                    Err(_) => {
                        let _ = terminate(&mut child, spec.shutdown_timeout).await;
                        return Err(CompilerHostError::new(
                            "BCEP_SUPERVISOR_STARTUP_TIMEOUT",
                            "provider Health RPC exceeded the startup deadline",
                        ));
                    }
                }
            },
            Ok(Err(error)) if is_retryable_connect_error(&error)
                && Instant::now() < deadline => sleep(Duration::from_millis(100)).await,
            Ok(Err(error)) => {
                let _ = terminate(&mut child, spec.shutdown_timeout).await;
                return Err(error);
            }
            Err(_) => {
                let _ = terminate(&mut child, spec.shutdown_timeout).await;
                return Err(CompilerHostError::new(
                    "BCEP_SUPERVISOR_STARTUP_TIMEOUT",
                    "provider did not become ready before the startup deadline",
                ));
            }
        }
    }
}

/// Classifies failures for which replacing the supervised provider process
/// is a valid recovery action. Configuration, descriptor, and host-internal
/// failures remain visible to the caller rather than triggering restart loops.
fn is_recoverable_provider_error(error: &CompilerHostError) -> bool {
    matches!(
        error.code.as_str(),
        "BCEP_SUPERVISOR_PROCESS_EXITED"
            | "BCEP_SUPERVISOR_STOPPED"
            | "BCEP_REMOTE_HEALTH_FAILED"
            | "BCEP_REMOTE_HEALTH_TIMEOUT"
            | "BCEP_REMOTE_NOT_READY"
    )
}

fn is_retryable_connect_error(error: &CompilerHostError) -> bool {
    matches!(
        error.code.as_str(),
        "BCEP_REMOTE_CONNECT_FAILED"
            | "BCEP_REMOTE_CONNECT_TIMEOUT"
            | "BCEP_REMOTE_DESCRIBE_FAILED"
            | "BCEP_REMOTE_DESCRIBE_TIMEOUT"
    )
}

fn is_retryable_health_error(error: &CompilerHostError) -> bool {
    matches!(
        error.code.as_str(),
        "BCEP_REMOTE_HEALTH_FAILED"
            | "BCEP_REMOTE_HEALTH_TIMEOUT"
            | "BCEP_REMOTE_NOT_READY"
    )
}

struct ChildProcessConfig<'a> {
    limits: &'a ProcessResourceLimits,
    isolation: Option<&'a PreparedIsolation>,
    cgroup: Option<&'a PreparedCgroup>,
    identity: Option<&'a ProviderExecutionIdentity>,
    network: ProviderNetworkPolicy,
    seccomp: ProviderSeccompPolicy,
    capabilities: ProviderCapabilityPolicy,
}

fn configure_child_process(
    command: &mut Command,
    config: ChildProcessConfig<'_>,
) -> Result<(), CompilerHostError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let limits = config.limits.clone();
        let isolation_policy = config.isolation.map(PreparedIsolation::child_policy);
        let cgroup_policy = config.cgroup.map(PreparedCgroup::child_policy);
        let identity_policy = config.identity.copied();
        let network_policy = config.network;
        let seccomp_policy = config.seccomp.prepare()?;
        let capability_policy = config.capabilities.prepare()?;
        // SAFETY: the hook invokes only async-signal-safe syscalls and uses
        // parent-opened descriptors; it performs no allocation or locking.
        unsafe {
            command.as_std_mut().pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                apply_unix_resource_limits(&limits)?;
                if let Some(policy) = &isolation_policy {
                    policy.apply_in_child()?;
                }
                if let Some(policy) = &cgroup_policy {
                    policy.join_in_child()?;
                }
                network_policy.apply_in_child()?;
                if let Some(policy) = capability_policy {
                    policy.apply_in_child()?;
                }
                if let Some(policy) = &identity_policy {
                    policy.apply_in_child()?;
                }
                if let Some(policy) = &seccomp_policy {
                    policy.apply_in_child()?;
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    if config.limits != &ProcessResourceLimits::default() || config.cgroup.is_some() || config.identity.is_some() || config.network != ProviderNetworkPolicy::Disabled || config.seccomp != ProviderSeccompPolicy::Disabled || config.capabilities != ProviderCapabilityPolicy::Disabled {
        return Err(CompilerHostError::new(
            "BCEP_SUPERVISOR_LIMITS_UNSUPPORTED",
            "kernel resource limits and cgroup v2 enforcement are supported only on Unix/Linux hosts",
        ));
    }
    #[cfg(not(unix))]
    if config.isolation.is_some() {
        return Err(CompilerHostError::new(
            "BCEP_SANDBOX_UNSUPPORTED",
            "the selected filesystem isolation policy is not supported on this host",
        ));
    }
    Ok(())
}

/// Test-only bridge for the sandbox module's process-level integration test.
#[cfg(test)]
pub(crate) fn configure_child_process_for_test(
    command: &mut Command,
    isolation: &PreparedIsolation,
) -> Result<(), CompilerHostError> {
    configure_child_process(
        command,
        ChildProcessConfig {
            limits: &ProcessResourceLimits::default(),
            isolation: Some(isolation),
            cgroup: None,
            identity: None,
            network: ProviderNetworkPolicy::Disabled,
            seccomp: ProviderSeccompPolicy::Disabled,
            capabilities: ProviderCapabilityPolicy::Disabled,
        },
    )
}

#[cfg(unix)]
fn apply_unix_resource_limits(limits: &ProcessResourceLimits) -> std::io::Result<()> {
    fn set(resource: libc::__rlimit_resource_t, value: Option<u64>) -> std::io::Result<()> {
        if let Some(value) = value {
            // The value was range-checked by validate_spec before process creation.
            let limit = value as libc::rlim_t;
            let setting = libc::rlimit { rlim_cur: limit, rlim_max: limit };
            // SAFETY: setting is a valid initialized rlimit structure.
            if unsafe { libc::setrlimit(resource, &setting) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    set(libc::RLIMIT_CPU, limits.cpu_time_seconds)?;
    set(libc::RLIMIT_AS, limits.address_space_bytes)?;
    set(libc::RLIMIT_FSIZE, limits.file_size_bytes)?;
    set(libc::RLIMIT_NOFILE, limits.open_files)?;
    #[cfg(target_os = "linux")]
    set(libc::RLIMIT_NPROC, limits.process_count)?;
    #[cfg(not(target_os = "linux"))]
    if limits.process_count.is_some() {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "process-count limits are currently supported only on Linux"));
    }
    Ok(())
}

#[cfg(unix)]
fn kill_process_group(pid: u32) -> Result<(), CompilerHostError> {
    // SAFETY: every supervised Unix provider is launched in a new session,
    // making its PID the process-group ID for the lifetime of that group.
    let result = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(CompilerHostError::new("BCEP_SUPERVISOR_KILL_FAILED", error.to_string()));
        }
    }
    Ok(())
}

async fn terminate(child: &mut Child, deadline: Duration) -> Result<(), CompilerHostError> {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        kill_process_group(pid)?;
    }
    #[cfg(not(unix))]
    if child.try_wait().map_err(|error| CompilerHostError::new("BCEP_SUPERVISOR_WAIT_FAILED", error.to_string()))?.is_none() {
        child.start_kill().map_err(|error| CompilerHostError::new("BCEP_SUPERVISOR_KILL_FAILED", error.to_string()))?;
    }
    timeout_at(Instant::now() + deadline, child.wait()).await
        .map_err(|_| CompilerHostError::new(
            "BCEP_SUPERVISOR_SHUTDOWN_TIMEOUT",
            "provider process did not exit before the shutdown deadline",
        ))?
        .map_err(|error| CompilerHostError::new("BCEP_SUPERVISOR_REAP_FAILED", error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn termination_reaps_the_entire_provider_process_group() {
        let marker = std::env::temp_dir().join(format!("bro-provider-descendant-{}.pid", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut command = Command::new("sh");
        command.args(["-c", &format!("sleep 30 & echo $! > '{}' ; wait", marker.display())]);
        command.kill_on_drop(true);
        configure_child_process(
            &mut command,
            ChildProcessConfig {
                limits: &ProcessResourceLimits::default(),
                isolation: None,
                cgroup: None,
                identity: None,
                network: ProviderNetworkPolicy::Disabled,
                seccomp: ProviderSeccompPolicy::Disabled,
                capabilities: ProviderCapabilityPolicy::Disabled,
            },
        ).unwrap();
        let mut child = command.spawn().unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !marker.exists() { sleep(Duration::from_millis(10)).await; }
        }).await.unwrap();
        let descendant: libc::pid_t = std::fs::read_to_string(&marker).unwrap().trim().parse().unwrap();
        terminate(&mut child, Duration::from_secs(2)).await.unwrap();
        // A killed descendant may briefly remain as a zombie until its init
        // process reaps it; kill(pid, 0) therefore accepts ESRCH only.
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                // SAFETY: signal zero only probes whether the process still exists.
                let state = std::fs::read_to_string(format!("/proc/{descendant}/stat"))
                    .ok()
                    .and_then(|stat| stat.rsplit_once(')').map(|(_, rest)| rest.trim().to_owned()))
                    .and_then(|rest| rest.split_whitespace().next().map(str::to_owned));
                if state.as_deref().is_none_or(|value| value == "Z" || value == "X") {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
        }).await.expect("provider descendant must not survive supervisor termination");
        let _ = std::fs::remove_file(marker);
    }

    #[test]
    fn provider_health_failures_are_recoverable_but_host_failures_are_not() {
        for code in [
            "BCEP_SUPERVISOR_PROCESS_EXITED",
            "BCEP_SUPERVISOR_STOPPED",
            "BCEP_REMOTE_HEALTH_FAILED",
            "BCEP_REMOTE_HEALTH_TIMEOUT",
            "BCEP_REMOTE_NOT_READY",
        ] {
            assert!(is_recoverable_provider_error(&CompilerHostError::new(code, "failed")));
        }
        for code in [
            "BCEP_SUPERVISOR_LOCK_POISONED",
            "BCEP_REMOTE_PROVIDER_UNTRUSTED",
            "BCEP_REMOTE_DESCRIPTOR_INVALID",
        ] {
            assert!(!is_recoverable_provider_error(&CompilerHostError::new(code, "failed")));
        }
    }

    #[test]
    fn rejects_zero_resource_limits() {
        let mut spec = ProviderProcessSpec::new("provider", "http://127.0.0.1:50051");
        spec.resource_limits.open_files = Some(0);
        assert_eq!(validate_spec(&spec).unwrap_err().code, "BCEP_SUPERVISOR_SPEC_INVALID");
    }

    #[test]
    fn rejects_invalid_process_supervision_policy() {
        let mut spec = ProviderProcessSpec::new("provider", "http://127.0.0.1:50051");
        spec.startup_timeout = Duration::ZERO;
        assert_eq!(validate_spec(&spec).unwrap_err().code, "BCEP_SUPERVISOR_SPEC_INVALID");

        let mut spec = ProviderProcessSpec::new("provider", "http://127.0.0.1:50051");
        spec.restart_policy.initial_backoff = Duration::from_secs(2);
        spec.restart_policy.max_backoff = Duration::from_secs(1);
        assert_eq!(validate_spec(&spec).unwrap_err().code, "BCEP_SUPERVISOR_SPEC_INVALID");
    }
}
