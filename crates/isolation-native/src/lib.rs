//! First-party Linux process isolation provider.
//! Each invocation runs in a fresh process group with Landlock and bounded resources.

mod cgroup;
pub use cgroup::CpuBandwidthLimit;
use cgroup::PreparedNativeCgroup;
use isolation::{
    ExecutionOutput, IsolationError, IsolationGuarantee, IsolationProvider,
    IsolationProviderDescriptor, IsolationRequest, IsolationSession, PlatformDescriptor,
    PreparedIsolation, ResourceBudget, SerializedInput, ISOLATION_CONTRACT_MAJOR,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, atomic::{AtomicU64, Ordering}, mpsc},
    thread,
    time::{Duration, Instant},
};

pub const NATIVE_PROVIDER_ID: &str = "bro.native.linux";
pub const NATIVE_PROFILE_ID: &str = "native-landlock-v1";
pub const NATIVE_PROFILE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderExecutionIdentity {
    pub uid: u32,
    pub gid: u32,
    pub clear_supplementary_groups: bool,
}

impl ProviderExecutionIdentity {
    pub fn new(uid: u32, gid: u32) -> Self {
        Self { uid, gid, clear_supplementary_groups: true }
    }
}
const DEFAULT_CPU: Duration = Duration::from_secs(10);
const DEFAULT_WALL: Duration = Duration::from_secs(15);
const DEFAULT_MEMORY: u64 = 256 * 1024 * 1024;
const DEFAULT_INPUT: u64 = 4 * 1024 * 1024;
const DEFAULT_OUTPUT: u64 = 4 * 1024 * 1024;
const STDERR_LIMIT: usize = 16 * 1024;
static NEXT_WORKSPACE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TmpfsWorkspaceLimit {
    pub max_bytes: u64,
    pub max_files: u64,
}

pub struct NativeProviderConfig {
    pub executable: PathBuf,
    pub args: Vec<OsString>,
    pub environment: BTreeMap<OsString, OsString>,
    pub workspace_root: PathBuf,
    pub read_only_paths: Vec<PathBuf>,
    pub max_cpu_time: Duration,
    pub max_wall_time: Duration,
    pub max_memory_bytes: u64,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
    /// Optional dedicated Unix identity. Requires a privileged Linux supervisor.
    pub execution_identity: Option<ProviderExecutionIdentity>,
    /// Optional delegated cgroup v2 parent for aggregate per-invocation memory, CPU bandwidth, and task limits.
    pub cgroup_parent: Option<PathBuf>,
    /// Optional aggregate CPU bandwidth ceiling. Requires a delegated cgroup v2 cpu controller.
    pub cpu_bandwidth: Option<CpuBandwidthLimit>,
    /// Optional network-deny isolation using a fresh Linux network namespace.
    pub isolate_network: bool,
    /// Optional Linux PID namespace; the worker becomes PID 1 in its namespace.
    pub isolate_pid: bool,
    /// Optional private mount namespace for each invocation.
    pub isolate_mount_namespace: bool,
    /// Optional per-invocation tmpfs workspace with kernel-enforced byte/inode ceilings.
    pub tmpfs_workspace: Option<TmpfsWorkspaceLimit>,
}

impl NativeProviderConfig {
    pub fn new(executable: impl Into<PathBuf>, workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            args: Vec::new(),
            environment: BTreeMap::new(),
            workspace_root: workspace_root.into(),
            read_only_paths: default_runtime_paths(),
            max_cpu_time: DEFAULT_CPU,
            max_wall_time: DEFAULT_WALL,
            max_memory_bytes: DEFAULT_MEMORY,
            max_input_bytes: DEFAULT_INPUT,
            max_output_bytes: DEFAULT_OUTPUT,
            execution_identity: None,
            cgroup_parent: None,
            cpu_bandwidth: None,
            isolate_network: false,
            isolate_pid: false,
            isolate_mount_namespace: false,
            tmpfs_workspace: None,
        }
    }

    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.environment.insert(key.into(), value.into());
        self
    }

    pub fn allow_read_only_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.read_only_paths.push(path.into());
        self
    }

    pub fn limits(
        mut self, cpu_time: Duration, wall_time: Duration,
        memory_bytes: u64, input_bytes: u64, output_bytes: u64,
    ) -> Self {
        self.max_cpu_time = cpu_time;
        self.max_wall_time = wall_time;
        self.max_memory_bytes = memory_bytes;
        self.max_input_bytes = input_bytes;
        self.max_output_bytes = output_bytes;
        self
    }

    pub fn execution_identity(mut self, identity: ProviderExecutionIdentity) -> Self {
        self.execution_identity = Some(identity);
        self
    }

    pub fn cgroup_parent(mut self, parent: impl Into<PathBuf>) -> Self {
        self.cgroup_parent = Some(parent.into());
        self
    }

    pub fn cpu_bandwidth(mut self, quota_micros: u64, period_micros: u64) -> Self {
        self.cpu_bandwidth = Some(CpuBandwidthLimit { quota_micros, period_micros });
        self
    }

    /// Place each worker in a fresh network namespace with no inherited interfaces or routes.
    /// This is network-deny isolation; it does not provide controlled outbound connectivity.
    pub fn isolate_network(mut self, enabled: bool) -> Self {
        self.isolate_network = enabled;
        self
    }

    /// Give each invocation a private tmpfs workspace with kernel-enforced byte and inode quotas.
    /// This also enables a private mount namespace and requires mount namespace privileges.
    pub fn tmpfs_workspace(mut self, max_bytes: u64, max_files: u64) -> Self {
        self.tmpfs_workspace = Some(TmpfsWorkspaceLimit { max_bytes, max_files });
        self.isolate_mount_namespace = true;
        self
    }

    /// Place each invocation in a private mount namespace with private propagation.
    /// Requires permission to create Linux mount namespaces; startup fails closed otherwise.
    pub fn isolate_mount_namespace(mut self, enabled: bool) -> Self {
        self.isolate_mount_namespace = enabled;
        self
    }

    /// Place each worker in a fresh PID namespace. The worker becomes namespace PID 1.
    /// Requires permission to create Linux namespaces; startup fails closed otherwise.
    pub fn isolate_pid(mut self, enabled: bool) -> Self {
        self.isolate_pid = enabled;
        self
    }
}

struct ReadOnlyHandle {
    _file: File,
    fd: i32,
    allowed_access: u64,
}

struct NativeInner {
    executable: PathBuf,
    args: Vec<OsString>,
    environment: BTreeMap<OsString, OsString>,
    workspace_root: PathBuf,
    read_only: Vec<ReadOnlyHandle>,
    max_cpu_time: Duration,
    max_wall_time: Duration,
    max_memory_bytes: u64,
    max_input_bytes: u64,
    max_output_bytes: u64,
    execution_identity: Option<ProviderExecutionIdentity>,
    cap_last_cap: u32,
    cgroup_parent: Option<PathBuf>,
    cpu_bandwidth: Option<CpuBandwidthLimit>,
    isolate_network: bool,
    isolate_pid: bool,
    isolate_mount_namespace: bool,
    tmpfs_workspace: Option<TmpfsWorkspaceLimit>,
}

pub struct NativeIsolationProvider {
    inner: Arc<NativeInner>,
    descriptor: IsolationProviderDescriptor,
}

impl NativeIsolationProvider {
    /// Probes Landlock and validates all host-owned paths before registration.
    pub fn new(config: NativeProviderConfig) -> Result<Self, IsolationError> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = config;
            return Err(err("BRO_ISOLATION_NATIVE_UNSUPPORTED", "native provider currently supports Linux only"));
        }
        #[cfg(target_os = "linux")]
        {
            if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
                return Err(err("BRO_ISOLATION_NATIVE_UNSUPPORTED", "native seccomp process-group guard currently supports x86_64 and aarch64 Linux only"));
            }
            validate_config(&config)?;
            if landlock_abi_version()? < 1 {
                return Err(err("BRO_ISOLATION_LANDLOCK_UNAVAILABLE", "Linux Landlock ABI v1 or newer is required"));
            }
            let executable = fs::canonicalize(&config.executable)
                .map_err(|e| err("BRO_ISOLATION_EXECUTABLE_INVALID", e.to_string()))?;
            if !fs::metadata(&executable).map_err(|e| err("BRO_ISOLATION_EXECUTABLE_INVALID", e.to_string()))?.is_file() {
                return Err(err("BRO_ISOLATION_EXECUTABLE_INVALID", "worker executable must be a regular file"));
            }

            fs::create_dir_all(&config.workspace_root)
                .map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
            let workspace_root = fs::canonicalize(&config.workspace_root)
                .map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
            if workspace_root == Path::new("/") {
                return Err(err("BRO_ISOLATION_WORKSPACE_INVALID", "workspace root cannot be /"));
            }
            use std::os::unix::fs::{MetadataExt, PermissionsExt, OpenOptionsExt};
            let mut metadata = fs::metadata(&workspace_root)
                .map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
            if !metadata.is_dir() {
                return Err(err("BRO_ISOLATION_WORKSPACE_INVALID", "workspace root must be a directory"));
            }
            if let Some(identity) = config.execution_identity {
                if unsafe { libc::geteuid() } != 0 {
                    return Err(err("BRO_ISOLATION_IDENTITY_UNAVAILABLE", "a root supervisor is required to establish a distinct worker identity"));
                }
                let path = std::ffi::CString::new(workspace_root.as_os_str().as_encoded_bytes())
                    .map_err(|_| err("BRO_ISOLATION_WORKSPACE_INVALID", "workspace path contains NUL"))?;
                if unsafe { libc::chown(path.as_ptr(), identity.uid, identity.gid) } != 0 {
                    return Err(err("BRO_ISOLATION_WORKSPACE_INVALID", format!("cannot assign workspace to worker identity: {}", std::io::Error::last_os_error())));
                }
                fs::set_permissions(&workspace_root, fs::Permissions::from_mode(0o700))
                    .map_err(|e| err("BRO_ISOLATION_WORKSPACE_INVALID", e.to_string()))?;
                metadata = fs::metadata(&workspace_root)
                    .map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
                if metadata.uid() != identity.uid || metadata.gid() != identity.gid {
                    return Err(err("BRO_ISOLATION_WORKSPACE_INVALID", "workspace ownership does not match the worker identity"));
                }
            } else {
                if metadata.uid() != unsafe { libc::geteuid() } {
                    return Err(err("BRO_ISOLATION_WORKSPACE_INVALID", "workspace root must be owned by the supervising effective UID"));
                }
                if metadata.permissions().mode() & 0o077 != 0 {
                    fs::set_permissions(&workspace_root, fs::Permissions::from_mode(0o700))
                        .map_err(|e| err("BRO_ISOLATION_WORKSPACE_INVALID", e.to_string()))?;
                }
            }

            let mut paths = config.read_only_paths.clone();
            if let Some(parent) = executable.parent() { paths.push(parent.to_path_buf()); }
            let mut seen = BTreeSet::new();
            let mut read_only = Vec::new();
            for path in paths {
                if !path.exists() { continue; }
                let canonical = fs::canonicalize(&path)
                    .map_err(|e| err("BRO_ISOLATION_READ_PATH_INVALID", format!("{}: {e}", path.display())))?;
                if canonical == Path::new("/") {
                    return Err(err("BRO_ISOLATION_READ_PATH_INVALID", "filesystem root cannot be added to the read-only allowlist"));
                }
                if !seen.insert(canonical.clone()) { continue; }
                if canonical.starts_with(&workspace_root) || workspace_root.starts_with(&canonical) {
                    return Err(err("BRO_ISOLATION_READ_PATH_INVALID", "read-only paths cannot overlap the writable workspace root"));
                }
                let metadata = fs::metadata(&canonical)
                    .map_err(|e| err("BRO_ISOLATION_READ_PATH_INVALID", e.to_string()))?;
                let allowed_access = if metadata.is_dir() {
                    LANDLOCK_EXECUTE | LANDLOCK_READ_FILE | LANDLOCK_READ_DIR
                } else if canonical == Path::new("/dev/null") {
                    LANDLOCK_READ_FILE | LANDLOCK_WRITE_FILE
                } else {
                    LANDLOCK_READ_FILE
                };
                let file = OpenOptions::new().read(true)
                    .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                    .open(&canonical)
                    .map_err(|e| err("BRO_ISOLATION_READ_PATH_INVALID", e.to_string()))?;
                use std::os::fd::AsRawFd;
                read_only.push(ReadOnlyHandle { fd: file.as_raw_fd(), _file: file, allowed_access });
            }

            let cap_last_cap = if config.execution_identity.is_some() { read_cap_last_cap()? } else { 0 };
            if (config.isolate_network && !Path::new("/proc/self/ns/net").exists())
                || (config.isolate_pid && !Path::new("/proc/self/ns/pid").exists()) {
                return Err(err("BRO_ISOLATION_NETWORK_NAMESPACE_UNAVAILABLE", "Linux network namespace support is unavailable"));
            }
            if config.cpu_bandwidth.is_some() && config.cgroup_parent.is_none() {
                return Err(err("BRO_ISOLATION_CGROUP_REQUIRED", "CPU bandwidth limits require a delegated cgroup v2 parent"));
            }
            if let Some(limit) = config.cpu_bandwidth { limit.validate()?; }
            let cgroup_parent = config.cgroup_parent.as_deref()
                .map(|parent| PreparedNativeCgroup::validate_parent(parent, false, config.cpu_bandwidth.is_some()))
                .transpose()?;
            let mut profile_guarantees = [
                IsolationGuarantee::ProcessBoundary,
                IsolationGuarantee::FilesystemConfinement,
                IsolationGuarantee::ResourceLimits,
            ].into_iter().collect::<BTreeSet<_>>();
            if config.execution_identity.is_some() {
                profile_guarantees.insert(IsolationGuarantee::NonRootIdentity);
            }
            let descriptor = IsolationProviderDescriptor {
                provider_id: NATIVE_PROVIDER_ID.into(),
                provider_version: env!("CARGO_PKG_VERSION").into(),
                contract_major: ISOLATION_CONTRACT_MAJOR,
                platforms: vec![PlatformDescriptor {
                    id: format!("linux-{}", std::env::consts::ARCH),
                    minimum_runtime_version: Some("Linux with Landlock ABI v1+".into()),
                }],
                profiles: vec![isolation::IsolationProfileDescriptor {
                    profile_id: NATIVE_PROFILE_ID.into(), profile_version: NATIVE_PROFILE_VERSION,
                    guarantees: profile_guarantees.clone(),
                }],
                features: [
                    "fresh_process_per_invocation".into(),
                    "process_group_cleanup".into(),
                    "landlock_filesystem_confinement".into(),
                    "rlimit_cpu".into(),
                    "rlimit_address_space".into(),
                    "monotonic_wall_deadline".into(),
                    "bounded_stdio".into(),
                    "private_per_invocation_workspace".into(),
                    "process_group_escape_syscalls_blocked".into(),
                    if config.execution_identity.is_some() { "dedicated_uid_gid_identity".into() } else { "supervisor_uid_gid_inherited".into() },
                    if config.execution_identity.is_some() { "capability_bounding_set_cleared".into() } else { "capability_bounding_set_inherited".into() },
                    if cgroup_parent.is_some() { "cgroup_v2_aggregate_memory_limits".into() } else { "per_process_rlimit_memory".into() },
                    if cgroup_parent.is_some() { "cgroup_v2_process_tree_cleanup".into() } else { "process_group_cleanup".into() },
                    if config.cpu_bandwidth.is_some() { "cgroup_v2_cpu_bandwidth_limit".into() } else { "rlimit_cpu_time_only".into() },
                    if config.isolate_network { "fresh_network_namespace_network_denied".into() } else { "supervisor_network_namespace_inherited".into() },
                    if config.isolate_pid { "fresh_pid_namespace".into() } else { "supervisor_pid_namespace_inherited".into() },
                    if config.isolate_mount_namespace { "private_mount_namespace".into() } else { "supervisor_mount_namespace_inherited".into() },
                    if config.tmpfs_workspace.is_some() { "per_invocation_tmpfs_byte_inode_quotas".into() } else { "host_filesystem_workspace".into() },
                ].into(),
            };
            let inner = Arc::new(NativeInner {
                executable, args: config.args, environment: config.environment,
                workspace_root, read_only,
                max_cpu_time: config.max_cpu_time, max_wall_time: config.max_wall_time,
                max_memory_bytes: config.max_memory_bytes, max_input_bytes: config.max_input_bytes,
                max_output_bytes: config.max_output_bytes,
                execution_identity: config.execution_identity,
                cap_last_cap,
                cgroup_parent,
                cpu_bandwidth: config.cpu_bandwidth,
                isolate_network: config.isolate_network,
                isolate_pid: config.isolate_pid,
                isolate_mount_namespace: config.isolate_mount_namespace,
                tmpfs_workspace: config.tmpfs_workspace,
            });
            Ok(Self { inner, descriptor })
        }
    }
}

impl IsolationProvider for NativeIsolationProvider {
    fn descriptor(&self) -> IsolationProviderDescriptor { self.descriptor.clone() }

    fn prepare(&self, request: &IsolationRequest) -> Result<PreparedIsolation, IsolationError> {
        request.validate()?;
        if request.requirement.profile_id != NATIVE_PROFILE_ID || request.requirement.profile_version != NATIVE_PROFILE_VERSION {
            return Err(err("BRO_ISOLATION_PROFILE_UNSUPPORTED", "native provider supports native-landlock-v1 profile version 1"));
        }
        if (request.budget.workspace_bytes.is_some() && self.inner.tmpfs_workspace.is_none())
            || request.budget.cpu_time_millis.is_some_and(|v| v % 1000 != 0)
            || (unsafe { libc::geteuid() } == 0 && self.inner.execution_identity.is_none()
                && self.inner.cgroup_parent.is_none()
                && (request.budget.process_count.is_some() || request.budget.thread_count.is_some())) {
            return Err(err("BRO_ISOLATION_BUDGET_UNSUPPORTED", "workspace quotas require a configured tmpfs workspace; sub-second CPU quotas and root process-count quotas cannot be enforced precisely"));
        }
        let mut guarantees = [
            IsolationGuarantee::ProcessBoundary,
            IsolationGuarantee::FilesystemConfinement,
            IsolationGuarantee::ResourceLimits,
        ].into_iter().collect::<BTreeSet<_>>();
        if self.inner.execution_identity.is_some() {
            guarantees.insert(IsolationGuarantee::NonRootIdentity);
        }
        if let Some(parent) = self.inner.cgroup_parent.as_deref() {
            PreparedNativeCgroup::validate_parent(parent,
                request.budget.process_count.is_some() || request.budget.thread_count.is_some(),
                self.inner.cpu_bandwidth.is_some())?;
        }
        Ok(PreparedIsolation {
            guarantees,
            session: Box::new(NativeSession {
                inner: self.inner.clone(), budget: request.budget.clone(),
                terminated: false, cancelled: false,
            }),
        })
    }
}

struct NativeSession {
    inner: Arc<NativeInner>,
    budget: ResourceBudget,
    terminated: bool,
    cancelled: bool,
}

struct WorkspaceGuard(PathBuf);
impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl IsolationSession for NativeSession {
    fn execute(&mut self, input: SerializedInput) -> Result<ExecutionOutput, IsolationError> {
        if self.terminated { return Err(err("BRO_ISOLATION_SESSION_TERMINATED", "session has been terminated")); }
        if self.cancelled { return Err(err("BRO_ISOLATION_SESSION_CANCELLED", "session has been cancelled")); }
        input.validate()?;
        let input_limit = effective_limit(self.inner.max_input_bytes, self.budget.input_bytes);
        if input.bytes.len() as u64 > input_limit {
            return Err(err("BRO_ISOLATION_INPUT_LIMIT", "input exceeds the configured native provider limit"));
        }
        let id = NEXT_WORKSPACE_ID.fetch_add(1, Ordering::Relaxed);
        let workspace = self.inner.workspace_root.join(format!("run-{}-{id}", std::process::id()));
        fs::create_dir(&workspace).map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
        let _workspace_guard = WorkspaceGuard(workspace.clone());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&workspace, fs::Permissions::from_mode(0o700))
                .map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
            #[cfg(target_os = "linux")]
            if let Some(identity) = self.inner.execution_identity {
                use std::os::unix::ffi::OsStrExt;
                let path = std::ffi::CString::new(workspace.as_os_str().as_bytes())
                    .map_err(|_| err("BRO_ISOLATION_WORKSPACE_INVALID", "invocation workspace path contains NUL"))?;
                if unsafe { libc::chown(path.as_ptr(), identity.uid, identity.gid) } != 0 {
                    return Err(err("BRO_ISOLATION_WORKSPACE_FAILED", format!("cannot assign invocation workspace: {}", std::io::Error::last_os_error())));
                }
            }
        }
        #[cfg(target_os = "linux")]
        let result = execute_child(&self.inner, &self.budget, &workspace, input);
        #[cfg(not(target_os = "linux"))]
        let result: Result<ExecutionOutput, IsolationError> = Err(err("BRO_ISOLATION_NATIVE_UNSUPPORTED", "Linux only"));
        result
    }

    fn cancel(&mut self) -> Result<(), IsolationError> {
        if !self.terminated { self.cancelled = true; }
        Ok(())
    }

    fn terminate(&mut self) -> Result<(), IsolationError> {
        self.terminated = true;
        self.cancelled = true;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn execute_child(
    inner: &NativeInner, budget: &ResourceBudget, workspace: &Path, input: SerializedInput,
) -> Result<ExecutionOutput, IsolationError> {
    use std::{os::fd::AsRawFd, os::unix::process::CommandExt};
    use std::os::unix::fs::OpenOptionsExt;

    let workspace_file = OpenOptions::new().read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
        .open(workspace).map_err(|e| err("BRO_ISOLATION_WORKSPACE_FAILED", e.to_string()))?;
    let workspace_fd = workspace_file.as_raw_fd();
    let readonly: Vec<(i32, u64)> = inner.read_only.iter().map(|r| (r.fd, r.allowed_access)).collect();

    let cpu_seconds = budget.cpu_time_millis.map(|v| v / 1000)
        .unwrap_or(inner.max_cpu_time.as_secs()).min(inner.max_cpu_time.as_secs()).max(1);
    let memory = budget.memory_bytes.map_or(inner.max_memory_bytes, |v| v.min(inner.max_memory_bytes));
    let wall_time = budget.wall_time_millis.map_or(inner.max_wall_time, |v| inner.max_wall_time.min(Duration::from_millis(v)));
    let output_limit = usize::try_from(effective_limit(inner.max_output_bytes, budget.output_bytes)).unwrap_or(usize::MAX);
    let process_limit = match (budget.process_count, budget.thread_count) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };

    let mut cgroup = inner.cgroup_parent.as_deref()
        .map(|parent| PreparedNativeCgroup::prepare(
            parent, memory, process_limit.map(u64::from), inner.cpu_bandwidth,
        ))
        .transpose()?;
    let cgroup_policy = cgroup.as_ref().map(PreparedNativeCgroup::child_policy);
    let execution_identity = inner.execution_identity;
    let cap_last_cap = inner.cap_last_cap;
    let isolate_network = inner.isolate_network;
    let isolate_pid = inner.isolate_pid;
    let isolate_mount_namespace = inner.isolate_mount_namespace;
    let tmpfs_workspace = inner.tmpfs_workspace;
    let workspace_path = workspace.to_path_buf();
    let executable = inner.executable.clone();
    let args = inner.args.clone();
    let environment = inner.environment.clone();
    let mut command = Command::new(&executable);
    command.args(&args).env_clear().current_dir(workspace)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command.process_group(0);
    for (key, value) in environment { command.env(key, value); }
    command.env("HOME", workspace).env("TMPDIR", workspace).env("TMP", workspace);

    // SAFETY: pre_exec only performs libc/syscall operations; all path handles
    // remain owned by the parent until spawn returns.
    unsafe {
        command.pre_exec(move || {
            if let Some(policy) = cgroup_policy {
                policy.join_in_child()
                    .map_err(|e| std::io::Error::new(e.kind(), format!("join invocation cgroup: {e}")))?;
            }
            if isolate_pid {
                enter_pid_namespace()
                    .map_err(|e| std::io::Error::new(e.kind(), format!("create isolated PID namespace: {e}")))?;
            }
            if isolate_mount_namespace {
                enter_private_mount_namespace()
                    .map_err(|e| std::io::Error::new(e.kind(), format!("create private mount namespace: {e}")))?;
            }
            if let Some(limit) = tmpfs_workspace {
                mount_bounded_tmpfs(&workspace_path, limit, budget.workspace_bytes, execution_identity)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("mount bounded invocation tmpfs: {e}")))?;
                let path = std::ffi::CString::new(workspace_path.as_os_str().as_encoded_bytes())
                    .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "workspace path contains NUL"))?;
                if libc::chdir(path.as_ptr()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let fd = libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
                if fd < 0 { return Err(std::io::Error::last_os_error()); }
                let result = apply_landlock(fd, &readonly);
                libc::close(fd);
                result.map_err(|e| std::io::Error::new(e.kind(), format!("Landlock setup on tmpfs: {e}")))?;
            } else {
                apply_landlock(workspace_fd, &readonly)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("Landlock setup: {e}")))?;
            }
            if isolate_network && libc::unshare(libc::CLONE_NEWNET) != 0 {
                let error = std::io::Error::last_os_error();
                return Err(std::io::Error::new(error.kind(), format!("create isolated network namespace: {error}")));
            }
            set_limit(libc::RLIMIT_CPU, cpu_seconds as libc::rlim_t)
                .map_err(|e| std::io::Error::new(e.kind(), format!("RLIMIT_CPU: {e}")))?;
            set_limit(libc::RLIMIT_AS, memory as libc::rlim_t)
                .map_err(|e| std::io::Error::new(e.kind(), format!("RLIMIT_AS: {e}")))?;
            set_limit(libc::RLIMIT_CORE, 0)
                .map_err(|e| std::io::Error::new(e.kind(), format!("RLIMIT_CORE: {e}")))?;
            if let Some(limit) = process_limit {
                set_limit(libc::RLIMIT_NPROC, limit as libc::rlim_t)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("RLIMIT_NPROC: {e}")))?;
            }
            install_process_group_filter()
                .map_err(|e| std::io::Error::new(e.kind(), format!("process-group seccomp filter: {e}")))?;
            if let Some(identity) = execution_identity {
                drop_capability_authority(cap_last_cap)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("capability reduction: {e}")))?;
                if identity.clear_supplementary_groups && libc::setgroups(0, std::ptr::null()) != 0 {
                    let error = std::io::Error::last_os_error();
                    return Err(std::io::Error::new(error.kind(), format!("clear supplementary groups: {error}")));
                }
                if libc::setgid(identity.gid) != 0 {
                    let error = std::io::Error::last_os_error();
                    return Err(std::io::Error::new(error.kind(), format!("setgid: {error}")));
                }
                if libc::setuid(identity.uid) != 0 {
                    let error = std::io::Error::last_os_error();
                    return Err(std::io::Error::new(error.kind(), format!("setuid: {error}")));
                }
                clear_process_capabilities()
                    .map_err(|e| std::io::Error::new(e.kind(), format!("clear effective/permitted/inheritable capabilities: {e}")))?;
            }
            Ok(())
        });
    }

    let mut child = command.spawn().map_err(|e| err("BRO_ISOLATION_PROCESS_START_FAILED", e.to_string()))?;
    let pid = child.id() as i32;
    let stdin = child.stdin.take().ok_or_else(|| err("BRO_ISOLATION_IO_FAILED", "child stdin unavailable"))?;
    let stdout = child.stdout.take().ok_or_else(|| err("BRO_ISOLATION_IO_FAILED", "child stdout unavailable"))?;
    let stderr = child.stderr.take().ok_or_else(|| err("BRO_ISOLATION_IO_FAILED", "child stderr unavailable"))?;

    let input_bytes = input.bytes;
    let writer = thread::spawn(move || { let mut stdin = stdin; let _ = stdin.write_all(&input_bytes); });
    let (overflow_tx, overflow_rx) = mpsc::channel();
    let reader = thread::spawn(move || read_capped(stdout, output_limit, Some(overflow_tx)));
    let stderr_reader = thread::spawn(move || read_capped(stderr, STDERR_LIMIT, None));

    let started = Instant::now();
    let mut timed_out = false;
    let mut overflowed = false;
    let status = loop {
        if started.elapsed() >= wall_time {
            timed_out = true;
            kill_group(&mut child, pid);
            break child.wait().map_err(|e| err("BRO_ISOLATION_WAIT_FAILED", e.to_string()))?;
        }
        if overflow_rx.try_recv().is_ok() {
            overflowed = true;
            kill_group(&mut child, pid);
            break child.wait().map_err(|e| err("BRO_ISOLATION_WAIT_FAILED", e.to_string()))?;
        }
        if let Some(status) = child.try_wait().map_err(|e| err("BRO_ISOLATION_WAIT_FAILED", e.to_string()))? {
            // Kill any descendants that outlive the worker; they share its session group.
            unsafe { libc::kill(-pid, libc::SIGKILL); }
            break status;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let cgroup_cleanup = cgroup.as_mut()
        .map(|group| group.cleanup(Duration::from_secs(2)))
        .transpose();
    let _ = writer.join();
    let (output, output_overflow) = reader.join().unwrap_or_else(|_| (Vec::new(), true));
    let (stderr, _) = stderr_reader.join().unwrap_or_else(|_| (Vec::new(), false));
    cgroup_cleanup?;
    if timed_out { return Err(err("BRO_ISOLATION_WALL_TIMEOUT", "worker exceeded its wall-clock deadline")); }
    if overflowed || output_overflow { return Err(err("BRO_ISOLATION_OUTPUT_LIMIT", "worker exceeded stdout budget and was terminated")); }
    if !status.success() {
        return Err(err("BRO_ISOLATION_WORKER_FAILED", format!("worker exited with {status}: {}", String::from_utf8_lossy(&stderr))));
    }
    Ok(ExecutionOutput { media_type: "application/octet-stream".into(), schema_version: 1, bytes: output })
}

#[cfg(target_os = "linux")]
fn enter_private_mount_namespace() -> std::io::Result<()> {
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // Prevent mount/unmount events in this invocation from propagating to
    // the host or sibling namespaces.
    if unsafe { libc::mount(std::ptr::null(), c"/".as_ptr(), std::ptr::null(),
        (libc::MS_REC | libc::MS_PRIVATE) as libc::c_ulong, std::ptr::null()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn mount_bounded_tmpfs(
    workspace: &Path, limit: TmpfsWorkspaceLimit, requested_bytes: Option<u64>,
    identity: Option<ProviderExecutionIdentity>,
) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    if limit.max_bytes == 0 || limit.max_files == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "tmpfs limits must be non-zero"));
    }
    let target = std::ffi::CString::new(workspace.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "workspace path contains NUL"))?;
    let effective_bytes = requested_bytes.map_or(limit.max_bytes, |requested| requested.min(limit.max_bytes));
    if effective_bytes == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "requested tmpfs byte limit must be non-zero"));
    }
    let options = std::ffi::CString::new(format!(
        "size={},nr_inodes={},mode=0700,uid={},gid={}",
        effective_bytes, limit.max_files,
        identity.map_or_else(|| unsafe { libc::geteuid() }, |value| value.uid),
        identity.map_or_else(|| unsafe { libc::getegid() }, |value| value.gid)
    )).expect("numeric tmpfs options contain no NUL");
    if unsafe { libc::mount(c"tmpfs".as_ptr(), target.as_ptr(), c"tmpfs".as_ptr(),
        (libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC) as libc::c_ulong,
        options.as_ptr().cast()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn enter_pid_namespace() -> std::io::Result<()> {
    // unshare(CLONE_NEWPID) affects future children, not the caller. Fork so
    // the exec'd worker becomes PID 1 while the parent remains host-visible.
    if unsafe { libc::unshare(libc::CLONE_NEWPID) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let child = unsafe { libc::fork() };
    if child < 0 { return Err(std::io::Error::last_os_error()); }
    if child == 0 { return Ok(()); }

    let mut status: libc::c_int = 0;
    loop {
        let waited = unsafe { libc::waitpid(child, &mut status, 0) };
        if waited == child {
            let code = if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else if libc::WIFSIGNALED(status) {
                128 + libc::WTERMSIG(status)
            } else { 1 };
            unsafe { libc::_exit(code); }
        }
        if waited < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted { continue; }
            unsafe { libc::_exit(127); }
        }
    }
}

#[cfg(target_os = "linux")]
fn read_capped<R: Read>(mut reader: R, limit: usize, overflow_tx: Option<mpsc::Sender<()>>) -> (Vec<u8>, bool) {
    let mut output = Vec::with_capacity(limit.min(64 * 1024));
    let mut buffer = [0u8; 8192];
    let mut overflow = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let remaining = limit.saturating_sub(output.len());
                output.extend_from_slice(&buffer[..count.min(remaining)]);
                if count > remaining && !overflow {
                    overflow = true;
                    if let Some(tx) = &overflow_tx { let _ = tx.send(()); }
                }
            }
        }
    }
    (output, overflow)
}

#[cfg(target_os = "linux")]
fn kill_group(child: &mut Child, pid: i32) {
    unsafe { libc::kill(-pid, libc::SIGKILL); }
    let _ = child.kill();
}

#[cfg(target_os = "linux")]
fn set_limit(resource: libc::__rlimit_resource_t, value: libc::rlim_t) -> std::io::Result<()> {
    let limit = libc::rlimit { rlim_cur: value, rlim_max: value };
    if unsafe { libc::setrlimit(resource, &limit) } != 0 {
        Err(std::io::Error::last_os_error())
    } else { Ok(()) }
}

#[cfg(target_os = "linux")]
fn effective_capability_mask() -> Result<u64, IsolationError> {
    let status = fs::read_to_string("/proc/self/status")
        .map_err(|e| err("BRO_ISOLATION_CAPABILITY_PROBE_FAILED", e.to_string()))?;
    let value = status.lines().find_map(|line| line.strip_prefix("CapEff:\t"))
        .ok_or_else(|| err("BRO_ISOLATION_CAPABILITY_PROBE_FAILED", "CapEff is missing from /proc/self/status"))?;
    u64::from_str_radix(value.trim(), 16)
        .map_err(|e| err("BRO_ISOLATION_CAPABILITY_PROBE_FAILED", e.to_string()))
}

#[cfg(target_os = "linux")]
fn read_cap_last_cap() -> Result<u32, IsolationError> {
    let value = fs::read_to_string("/proc/sys/kernel/cap_last_cap")
        .map_err(|e| err("BRO_ISOLATION_CAPABILITY_PROBE_FAILED", e.to_string()))?;
    value.trim().parse::<u32>()
        .map_err(|e| err("BRO_ISOLATION_CAPABILITY_PROBE_FAILED", e.to_string()))
}

#[cfg(target_os = "linux")]
fn clear_process_capabilities() -> std::io::Result<()> {
    #[repr(C)]
    struct CapHeader { version: u32, pid: i32 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CapData { effective: u32, permitted: u32, inheritable: u32 }
    const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
    let header = CapHeader { version: LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let data = [CapData { effective: 0, permitted: 0, inheritable: 0 }; 2];
    if unsafe { libc::syscall(libc::SYS_capset, &header as *const CapHeader, data.as_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn drop_capability_authority(cap_last_cap: u32) -> std::io::Result<()> {
    const PR_CAP_AMBIENT: libc::c_int = 47;
    const PR_CAP_AMBIENT_CLEAR_ALL: libc::c_ulong = 4;
    if unsafe { libc::prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    for capability in 0..=cap_last_cap {
        if unsafe { libc::prctl(libc::PR_CAPBSET_DROP, capability as libc::c_ulong, 0, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_landlock(workspace_fd: i32, readonly: &[(i32, u64)]) -> std::io::Result<()> {
    use std::mem::size_of;
    #[repr(C)] struct RulesetAttr { handled_access_fs: u64 }
    #[repr(C)] struct PathBeneathAttr { allowed_access: u64, parent_fd: i32, reserved: u32 }
    let abi = unsafe { libc::syscall(444, std::ptr::null::<u8>(), 0usize, 1u32) };
    if abi < 1 { return Err(std::io::Error::last_os_error()); }
    let mut handled = (1u64 << 13) - 1;
    if abi >= 2 { handled |= 1u64 << 13; }
    if abi >= 3 { handled |= 1u64 << 14; }
    if abi >= 5 { handled |= 1u64 << 15; }
    let attr = RulesetAttr { handled_access_fs: handled };
    let ruleset = unsafe { libc::syscall(444, &attr as *const RulesetAttr, size_of::<RulesetAttr>(), 0u32) as i32 };
    if ruleset < 0 { return Err(std::io::Error::last_os_error()); }
    let result = (|| {
        for (fd, allowed_access) in readonly {
            let rule = PathBeneathAttr { allowed_access: *allowed_access, parent_fd: *fd, reserved: 0 };
            if unsafe { libc::syscall(445, ruleset, 1u32, &rule as *const PathBeneathAttr, 0u32) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let rule = PathBeneathAttr { allowed_access: handled, parent_fd: workspace_fd, reserved: 0 };
        if unsafe { libc::syscall(445, ruleset, 1u32, &rule as *const PathBeneathAttr, 0u32) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { libc::syscall(446, ruleset, 0u32) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    })();
    unsafe { libc::close(ruleset); }
    result
}

#[cfg(target_os = "linux")]
fn install_process_group_filter() -> std::io::Result<()> {
    // The child already has a dedicated process group. Prevent it from joining
    // the host group or creating a new session that would evade group cleanup.
    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xc000_00b7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "process-group seccomp filter is not defined for this Linux architecture"));

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        const BPF_LD_W_ABS: u16 = 0x20;
        const BPF_JMP_JEQ_K: u16 = 0x15;
        const BPF_ALU_AND_K: u16 = 0x54;
        const BPF_RET_K: u16 = 0x06;
        const RET_KILL_PROCESS: u32 = 0x8000_0000;
        const RET_ERRNO: u32 = 0x0005_0000;
        const RET_ALLOW: u32 = 0x7fff_0000;
        let mut filter = [
            libc::sock_filter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 4 },
            libc::sock_filter { code: BPF_JMP_JEQ_K, jt: 1, jf: 0, k: AUDIT_ARCH },
            libc::sock_filter { code: BPF_RET_K, jt: 0, jf: 0, k: RET_KILL_PROCESS },
            libc::sock_filter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 0 },
            // Strip the x32 syscall-number bit so compatibility ABI calls cannot bypass the deny rules.
            libc::sock_filter { code: BPF_ALU_AND_K, jt: 0, jf: 0, k: 0x3fff_ffff },
            libc::sock_filter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: libc::SYS_setpgid as u32 },
            libc::sock_filter { code: BPF_RET_K, jt: 0, jf: 0, k: RET_ERRNO | libc::EPERM as u32 },
            libc::sock_filter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: libc::SYS_setsid as u32 },
            libc::sock_filter { code: BPF_RET_K, jt: 0, jf: 0, k: RET_ERRNO | libc::EPERM as u32 },
            libc::sock_filter { code: BPF_RET_K, jt: 0, jf: 0, k: RET_ALLOW },
        ];
        let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };
        if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program as *const libc::sock_fprog) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn landlock_abi_version() -> Result<i32, IsolationError> {
    let result = unsafe { libc::syscall(444, std::ptr::null::<u8>(), 0usize, 1u32) };
    if result < 0 { Err(err("BRO_ISOLATION_LANDLOCK_UNAVAILABLE", std::io::Error::last_os_error().to_string())) }
    else { Ok(result as i32) }
}

#[cfg(target_os = "linux")]
const LANDLOCK_EXECUTE: u64 = 1 << 0;
#[cfg(target_os = "linux")]
const LANDLOCK_WRITE_FILE: u64 = 1 << 1;
#[cfg(target_os = "linux")]
const LANDLOCK_READ_FILE: u64 = 1 << 2;
#[cfg(target_os = "linux")]
const LANDLOCK_READ_DIR: u64 = 1 << 3;

fn default_runtime_paths() -> Vec<PathBuf> {
    [
        "/usr", "/bin", "/sbin", "/lib", "/lib64",
        "/etc/ld.so.cache", "/etc/nsswitch.conf", "/etc/passwd", "/etc/group",
        "/etc/hosts", "/etc/resolv.conf", "/etc/ssl/certs",
        "/dev/null", "/dev/urandom", "/dev/random",
    ].into_iter().map(PathBuf::from).collect()
}

fn validate_config(config: &NativeProviderConfig) -> Result<(), IsolationError> {
    if !config.executable.is_absolute() {
        return Err(err("BRO_ISOLATION_EXECUTABLE_INVALID", "worker executable must be an absolute path"));
    }
    if config.max_cpu_time.is_zero() || config.max_cpu_time.subsec_nanos() != 0
        || config.max_wall_time.is_zero() || config.max_memory_bytes == 0
        || config.max_input_bytes == 0 || config.max_output_bytes == 0 {
        return Err(err("BRO_ISOLATION_CONFIG_INVALID", "limits must be non-zero and CPU time must use whole seconds"));
    }
    #[cfg(target_os = "linux")]
    if let Some(limit) = config.cpu_bandwidth { limit.validate()?; }
    if config.tmpfs_workspace.is_some_and(|limit| limit.max_bytes == 0 || limit.max_files == 0) {
        return Err(err("BRO_ISOLATION_TMPFS_LIMIT_INVALID", "tmpfs byte and inode limits must both be non-zero"));
    }
    if config.tmpfs_workspace.is_some() && !config.isolate_mount_namespace {
        return Err(err("BRO_ISOLATION_MOUNT_NAMESPACE_REQUIRED", "bounded tmpfs workspaces require a private mount namespace"));
    }
    #[cfg(target_os = "linux")]
    if config.cpu_bandwidth.is_some() && config.cgroup_parent.is_none() {
        return Err(err("BRO_ISOLATION_CGROUP_REQUIRED", "CPU bandwidth limits require a delegated cgroup v2 parent"));
    }
    #[cfg(target_os = "linux")]
    if let Some(identity) = config.execution_identity {
        if identity.uid == 0 || identity.gid == 0 {
            return Err(err("BRO_ISOLATION_IDENTITY_INVALID", "worker UID and GID must be non-root"));
        }
        if unsafe { libc::geteuid() } != 0 {
            return Err(err("BRO_ISOLATION_IDENTITY_UNAVAILABLE", "distinct worker identities require a privileged root supervisor"));
        }
        let effective = effective_capability_mask()?;
        let required = (1u64 << 6) | (1u64 << 7) | (1u64 << 8);
        if effective & required != required {
            return Err(err("BRO_ISOLATION_IDENTITY_UNAVAILABLE", "supervisor requires effective CAP_SETGID, CAP_SETUID, and CAP_SETPCAP to establish and reduce worker identity"));
        }
    }
    #[cfg(target_os = "linux")]
    if libc::rlim_t::try_from(config.max_memory_bytes).is_err() {
        return Err(err("BRO_ISOLATION_CONFIG_INVALID", "memory limit exceeds the platform rlimit range"));
    }
    for (key, value) in &config.environment {
        if key.is_empty() || key.to_string_lossy().contains('=')
            || key.as_os_str().as_encoded_bytes().contains(&0)
            || value.as_os_str().as_encoded_bytes().contains(&0) {
            return Err(err("BRO_ISOLATION_ENV_INVALID", "environment entries must not contain NUL; keys cannot contain '='"));
        }
    }
    Ok(())
}

fn effective_limit(provider: u64, request: Option<u64>) -> u64 {
    request.map_or(provider, |limit| limit.min(provider))
}

fn err(code: &str, message: impl Into<String>) -> IsolationError {
    IsolationError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use isolation::{IsolationRequirement, ResourceBudget};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn workspace() -> PathBuf {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("bro-native-isolation-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn request(platform: String) -> IsolationRequest {
        IsolationRequest {
            execution_id: "native-test".into(), platform_id: platform,
            requirement: IsolationRequirement {
                profile_id: NATIVE_PROFILE_ID.into(), profile_version: NATIVE_PROFILE_VERSION,
                required_guarantees: [
                    IsolationGuarantee::ProcessBoundary,
                    IsolationGuarantee::FilesystemConfinement,
                    IsolationGuarantee::ResourceLimits,
                ].into(),
            },
            budget: ResourceBudget::default(),
            input: SerializedInput {
                media_type: "application/octet-stream".into(), schema_version: 1,
                bytes: b"bro-native-test".to_vec(),
            },
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_executes_real_child_with_landlock_and_cleans_workspace() {
        let root = workspace();
        let provider = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        let descriptor = provider.descriptor();
        assert_eq!(descriptor.provider_id, NATIVE_PROVIDER_ID);
        assert!(descriptor.profiles[0].guarantees.contains(&IsolationGuarantee::FilesystemConfinement));
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let input = request(descriptor.platforms[0].id.clone()).input;
        let output = prepared.session.execute(input).unwrap();
        assert_eq!(output.bytes, b"bro-native-test");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_kills_worker_on_output_overflow() {
        let root = workspace();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/usr/bin/printf", &root).arg("0123456789")
                .limits(DEFAULT_CPU, DEFAULT_WALL, DEFAULT_MEMORY, DEFAULT_INPUT, 4),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let error = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap_err();
        assert_eq!(error.code, "BRO_ISOLATION_OUTPUT_LIMIT");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_enforces_wall_deadline_and_cleans_workspace() {
        let root = workspace();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sleep", &root).arg("2")
                .limits(DEFAULT_CPU, Duration::from_millis(100), DEFAULT_MEMORY, DEFAULT_INPUT, DEFAULT_OUTPUT),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let error = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap_err();
        assert_eq!(error.code, "BRO_ISOLATION_WALL_TIMEOUT");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn landlock_denies_writes_outside_the_invocation_workspace() {
        let root = workspace();
        let outside = std::env::temp_dir().join(format!("bro-native-outside-{}", std::process::id()));
        let command = format!("printf forbidden > {}", outside.display());
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root).arg("-c").arg(command),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let error = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap_err();
        assert_eq!(error.code, "BRO_ISOLATION_WORKER_FAILED");
        assert!(!outside.exists(), "Landlock must prevent writes outside the private workspace");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    #[test]
    fn worker_cannot_escape_its_process_group_with_setpgid() {
        let python = Path::new("/usr/bin/python3");
        if !python.exists() { return; }
        let root = workspace();
        let script = "import os; os.setpgid(0, os.getpgid(os.getppid()))";
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new(python, &root).arg("-c").arg(script),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let error = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap_err();
        assert_eq!(error.code, "BRO_ISOLATION_WORKER_FAILED");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_executes_through_host_policy_and_registry() {
        use isolation::{HostIsolationPolicy, HostIsolationProfile, IsolationIntent, IsolationRegistry, ProfileReference};

        let root = workspace();
        let provider = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        let descriptor = provider.descriptor();
        let platform_id = descriptor.platforms[0].id.clone();
        let mut registry = IsolationRegistry::new();
        registry.register(Box::new(provider)).unwrap();

        let guarantees = [
            IsolationGuarantee::ProcessBoundary,
            IsolationGuarantee::FilesystemConfinement,
            IsolationGuarantee::ResourceLimits,
        ].into();
        let policy = HostIsolationPolicy {
            provider_id: NATIVE_PROVIDER_ID.into(),
            default_profile: ProfileReference { profile_id: NATIVE_PROFILE_ID.into(), profile_version: 1 },
            profiles: vec![HostIsolationProfile {
                profile_id: NATIVE_PROFILE_ID.into(), profile_version: NATIVE_PROFILE_VERSION, strength: 10,
                guarantees, budget: ResourceBudget {
                    cpu_time_millis: Some(5_000),
                    wall_time_millis: Some(5_000),
                    memory_bytes: Some(128 * 1024 * 1024),
                    input_bytes: Some(1024),
                    output_bytes: Some(1024),
                    ..ResourceBudget::default()
                },
            }],
        };
        let intent = IsolationIntent {
            execution_id: "native-registry-roundtrip".into(),
            platform_id,
            requested_profile: None,
            input: SerializedInput {
                media_type: "application/octet-stream".into(),
                schema_version: 1,
                bytes: b"registry-roundtrip".to_vec(),
            },
        };
        let mut prepared = registry.prepare_with_policy(&policy, intent).unwrap();
        let output = prepared.session.execute(SerializedInput {
            media_type: "application/octet-stream".into(),
            schema_version: 1,
            bytes: b"registry-roundtrip".to_vec(),
        }).unwrap();
        assert_eq!(output.bytes, b"registry-roundtrip");
        assert!(prepared.guarantees.contains(&IsolationGuarantee::FilesystemConfinement));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_rejects_non_cgroup_parent() {
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/cat", &root).cgroup_parent(&root);
        let error = NativeIsolationProvider::new(config).err().unwrap();
        assert_eq!(error.code, "BRO_ISOLATION_CGROUP_V2_REQUIRED");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_joins_and_cleans_live_delegated_cgroup() {
        let Some(parent) = std::env::var_os("BRO_TEST_NATIVE_CGROUP_V2_PARENT") else { return; };
        let root = workspace();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).cgroup_parent(PathBuf::from(parent)),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut input = request(descriptor.platforms[0].id.clone());
        input.budget.process_count = Some(8);
        input.budget.thread_count = Some(8);
        let mut prepared = provider.prepare(&input).unwrap();
        let output = prepared.session.execute(input.input).unwrap();
        assert_eq!(output.bytes, b"bro-native-test");
        let parent = std::env::var_os("BRO_TEST_NATIVE_CGROUP_V2_PARENT").unwrap();
        let parent = fs::canonicalize(parent).unwrap();
        assert!(!fs::read_dir(parent).unwrap().filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().starts_with("bro-native-")));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_root_worker_identity() {
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/cat", &root)
            .execution_identity(ProviderExecutionIdentity::new(0, 1000));
        let error = NativeIsolationProvider::new(config).err().unwrap();
        assert_eq!(error.code, "BRO_ISOLATION_IDENTITY_INVALID");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn distinct_identity_requires_root_supervisor() {
        if unsafe { libc::geteuid() } == 0 { return; }
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/cat", &root)
            .execution_identity(ProviderExecutionIdentity::new(65534, 65534));
        let error = NativeIsolationProvider::new(config).err().unwrap();
        assert_eq!(error.code, "BRO_ISOLATION_IDENTITY_UNAVAILABLE");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn identity_preflight_rejects_missing_transition_capabilities() {
        if unsafe { libc::geteuid() } != 0 { return; }
        let required = (1u64 << 6) | (1u64 << 7) | (1u64 << 8);
        if effective_capability_mask().is_ok_and(|mask| mask & required == required) { return; }
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/cat", &root)
            .execution_identity(ProviderExecutionIdentity::new(65534, 65534));
        let error = NativeIsolationProvider::new(config).err().unwrap();
        assert_eq!(error.code, "BRO_ISOLATION_IDENTITY_UNAVAILABLE");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn privileged_worker_runs_with_dedicated_identity_and_empty_capability_authority() {
        if unsafe { libc::geteuid() } != 0 { return; }
        let required = (1u64 << 6) | (1u64 << 7) | (1u64 << 8);
        if effective_capability_mask().map_or(true, |mask| mask & required != required) { return; }
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/sh", &root)
            .arg("-c")
            .arg("id -u; id -g; grep '^CapBnd:' /proc/self/status; grep '^CapEff:' /proc/self/status; grep '^CapPrm:' /proc/self/status; grep '^CapInh:' /proc/self/status")
            .allow_read_only_path("/proc")
            .execution_identity(ProviderExecutionIdentity::new(65534, 65534));
        let provider = NativeIsolationProvider::new(config).unwrap();
        let descriptor = provider.descriptor();
        assert!(descriptor.profiles[0].guarantees.contains(&IsolationGuarantee::NonRootIdentity));
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        assert!(prepared.guarantees.contains(&IsolationGuarantee::NonRootIdentity));
        let output = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap();
        let output = String::from_utf8(output.bytes).unwrap();
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines[0], "65534");
        assert_eq!(lines[1], "65534");
        assert!(lines[2].ends_with("0000000000000000"), "CapBnd was not cleared: {output}");
        assert!(lines[3].ends_with("0000000000000000"), "CapEff was not cleared: {output}");
        assert!(lines[4].ends_with("0000000000000000"), "CapPrm was not cleared: {output}");
        assert!(lines[5].ends_with("0000000000000000"), "CapInh was not cleared: {output}");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_reports_network_namespace_policy_and_defaults_to_inherited_network() {
        let root = workspace();
        let ordinary = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        assert!(ordinary.descriptor().features.contains("supervisor_network_namespace_inherited"));
        let isolated = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).isolate_network(true),
        ).unwrap();
        assert!(isolated.descriptor().features.contains("fresh_network_namespace_network_denied"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_reports_mount_namespace_and_tmpfs_features() {
        let root = workspace();
        let plain = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        assert!(plain.descriptor().features.contains("supervisor_mount_namespace_inherited"));
        let mounted = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).isolate_mount_namespace(true),
        ).unwrap();
        assert!(mounted.descriptor().features.contains("private_mount_namespace"));
        let bounded = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).tmpfs_workspace(64 * 1024, 16),
        ).unwrap();
        assert!(bounded.descriptor().features.contains("per_invocation_tmpfs_byte_inode_quotas"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mount_namespace_worker_observes_a_distinct_kernel_namespace() {
        if std::env::var_os("BRO_TEST_MOUNT_NAMESPACE").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        let root = workspace();
        let host_namespace = fs::read_link("/proc/self/ns/mnt").unwrap();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root)
                .arg("-c").arg("readlink /proc/self/ns/mnt")
                .allow_read_only_path("/proc")
                .isolate_mount_namespace(true),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let output = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap();
        let worker_namespace = String::from_utf8(output.bytes).unwrap().trim().to_owned();
        assert_ne!(worker_namespace, host_namespace.to_string_lossy());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn workspace_budget_requires_tmpfs_but_is_accepted_with_tmpfs() {
        let root = workspace();
        let provider = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        let descriptor = provider.descriptor();
        let mut request_without_tmpfs = request(descriptor.platforms[0].id.clone());
        request_without_tmpfs.budget.workspace_bytes = Some(4096);
        assert_eq!(provider.prepare(&request_without_tmpfs).err().unwrap().code, "BRO_ISOLATION_BUDGET_UNSUPPORTED");

        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).tmpfs_workspace(8192, 16),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut request_with_tmpfs = request(descriptor.platforms[0].id.clone());
        request_with_tmpfs.budget.workspace_bytes = Some(4096);
        assert!(provider.prepare(&request_with_tmpfs).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bounded_tmpfs_rejects_zero_limits_and_missing_mount_namespace() {
        let root = workspace();
        let mut config = NativeProviderConfig::new("/bin/cat", &root);
        config.tmpfs_workspace = Some(TmpfsWorkspaceLimit { max_bytes: 0, max_files: 4 });
        config.isolate_mount_namespace = true;
        assert_eq!(NativeIsolationProvider::new(config).err().unwrap().code, "BRO_ISOLATION_TMPFS_LIMIT_INVALID");

        let mut config = NativeProviderConfig::new("/bin/cat", &root);
        config.tmpfs_workspace = Some(TmpfsWorkspaceLimit { max_bytes: 4096, max_files: 4 });
        let error = NativeIsolationProvider::new(config).err().unwrap();
        assert_eq!(error.code, "BRO_ISOLATION_MOUNT_NAMESPACE_REQUIRED");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bounded_tmpfs_enforces_kernel_byte_and_inode_quotas() {
        if std::env::var_os("BRO_TEST_TMPFS").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        let root = workspace();
        // Exercise both quotas in one invocation: the first phase exhausts
        // bytes; the second uses a fresh invocation to exhaust inodes.
        let byte_provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root)
                .arg("-c")
                .arg("i=0; while [ \"$i\" -lt 10000 ]; do printf '12345678' >> payload 2>/dev/null || break; i=$((i+1)); done; printf '%s' \"$i\"")
                .tmpfs_workspace(32 * 1024, 32),
        ).unwrap();
        let descriptor = byte_provider.descriptor();
        let mut byte_request = request(descriptor.platforms[0].id.clone());
        byte_request.budget.workspace_bytes = Some(16 * 1024);
        let mut prepared = byte_provider.prepare(&byte_request).unwrap();
        let output = prepared.session.execute(byte_request.input).unwrap();
        let chunks: u64 = String::from_utf8(output.bytes).unwrap().trim().parse().unwrap();
        let bytes = chunks * 8;
        assert!(bytes <= 32 * 1024, "tmpfs exceeded byte quota: {bytes}");
        assert!(bytes > 0 && bytes <= 16 * 1024, "worker did not respect request workspace budget: {bytes}");

        let inode_provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root)
                .arg("-c")
                .arg("i=0; while :; do : > \"f$i\" 2>/dev/null || break; i=$((i+1)); done; printf '%s' \"$i\"")
                .tmpfs_workspace(1024 * 1024, 8),
        ).unwrap();
        let descriptor = inode_provider.descriptor();
        let mut prepared = inode_provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let output = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap();
        let files: u64 = String::from_utf8(output.bytes).unwrap().trim().parse().unwrap();
        assert!(files <= 8, "tmpfs exceeded inode quota: {files}");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_provider_reports_pid_namespace_policy_and_defaults_to_inherited_pid_namespace() {
        let root = workspace();
        let ordinary = NativeIsolationProvider::new(NativeProviderConfig::new("/bin/cat", &root)).unwrap();
        assert!(ordinary.descriptor().features.contains("supervisor_pid_namespace_inherited"));
        let isolated = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/cat", &root).isolate_pid(true),
        ).unwrap();
        assert!(isolated.descriptor().features.contains("fresh_pid_namespace"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pid_namespace_worker_observes_pid_one_when_kernel_allows_namespace_creation() {
        if std::env::var_os("BRO_TEST_PID_NAMESPACE").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        let root = workspace();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root)
                 .arg("-c").arg("printf '%s' \"$$\"")
                .isolate_pid(true),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let output = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap();
        assert_eq!(String::from_utf8(output.bytes).unwrap(), "1");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn network_namespace_isolation_uses_a_distinct_kernel_namespace() {
        if std::env::var_os("BRO_TEST_NETWORK_NAMESPACE").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return;
        }
        let root = workspace();
        let host_namespace = fs::read_link("/proc/self/ns/net").unwrap();
        let provider = NativeIsolationProvider::new(
            NativeProviderConfig::new("/bin/sh", &root)
                .arg("-c").arg("readlink /proc/self/ns/net")
                .allow_read_only_path("/proc")
                .isolate_network(true),
        ).unwrap();
        let descriptor = provider.descriptor();
        let mut prepared = provider.prepare(&request(descriptor.platforms[0].id.clone())).unwrap();
        let output = prepared.session.execute(request(descriptor.platforms[0].id.clone()).input).unwrap();
        let worker_namespace = String::from_utf8(output.bytes).unwrap().trim().to_owned();
        assert_ne!(worker_namespace, host_namespace.to_string_lossy());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_subsecond_cpu_budget_instead_of_rounding_it_up() {
        let root = workspace();
        let config = NativeProviderConfig::new("/bin/cat", &root);
        #[cfg(target_os = "linux")]
        {
            let provider = NativeIsolationProvider::new(config).unwrap();
            let descriptor = provider.descriptor();
            let mut req = request(descriptor.platforms[0].id.clone());
            req.budget.cpu_time_millis = Some(500);
            assert_eq!(provider.prepare(&req).err().unwrap().code, "BRO_ISOLATION_BUDGET_UNSUPPORTED");
        }
        let _ = fs::remove_dir_all(root);
    }
}
