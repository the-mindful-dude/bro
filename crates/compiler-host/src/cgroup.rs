//! cgroup v2 resource budgets for supervised compiler providers.
//!
//! The host creates one delegated cgroup per provider process. The child joins
//! it in pre_exec before exec, so descendants inherit aggregate resource limits.

use compiler_engine::CompilerHostError;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_CGROUP_ID: AtomicU64 = AtomicU64::new(1);

/// Aggregate Linux cgroup v2 limits for one provider process tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CgroupV2Limits {
    /// A delegated cgroup v2 directory. Required controllers must already be
    /// enabled in its cgroup.subtree_control.
    pub parent: PathBuf,
    pub memory_max_bytes: Option<u64>,
    pub cpu_quota_micros: Option<u64>,
    /// Required when a CPU quota is configured.
    pub cpu_period_micros: Option<u64>,
    pub process_count_max: Option<u64>,
}

impl CgroupV2Limits {
    pub fn new(parent: impl Into<PathBuf>) -> Self {
        Self {
            parent: parent.into(),
            memory_max_bytes: None,
            cpu_quota_micros: None,
            cpu_period_micros: None,
            process_count_max: None,
        }
    }

    pub fn validate(&self) -> Result<(), CompilerHostError> {
        if self.memory_max_bytes == Some(0)
            || self.cpu_quota_micros == Some(0)
            || self.cpu_period_micros == Some(0)
            || self.process_count_max == Some(0)
        {
            return Err(CompilerHostError::new(
                "BCEP_CGROUP_LIMIT_INVALID",
                "cgroup memory, CPU quota/period, and process-count limits must be non-zero",
            ));
        }
        if self.cpu_quota_micros.is_some() != self.cpu_period_micros.is_some() {
            return Err(CompilerHostError::new(
                "BCEP_CGROUP_LIMIT_INVALID",
                "CPU quota and period must be configured together",
            ));
        }
        if self.memory_max_bytes.is_none()
            && self.cpu_quota_micros.is_none()
            && self.process_count_max.is_none()
        {
            return Err(CompilerHostError::new(
                "BCEP_CGROUP_LIMIT_INVALID",
                "at least one aggregate cgroup resource limit must be configured",
            ));
        }
        if self.parent.as_os_str().is_empty() {
            return Err(CompilerHostError::new(
                "BCEP_CGROUP_PARENT_INVALID",
                "a delegated cgroup v2 parent directory is required",
            ));
        }
        Ok(())
    }

    fn required_controllers(&self) -> Vec<&'static str> {
        let mut controllers = Vec::new();
        if self.memory_max_bytes.is_some() { controllers.push("memory"); }
        if self.cpu_quota_micros.is_some() { controllers.push("cpu"); }
        if self.process_count_max.is_some() { controllers.push("pids"); }
        controllers
    }
}

pub(crate) struct PreparedCgroup {
    path: PathBuf,
    procs: File,
    kill: File,
}

#[derive(Clone, Copy)]
pub(crate) struct ChildCgroup {
    procs_fd: i32,
}

impl PreparedCgroup {
    pub(crate) fn prepare(limits: &CgroupV2Limits) -> Result<Self, CompilerHostError> {
        limits.validate()?;
        #[cfg(target_os = "linux")]
        { Self::prepare_linux(limits) }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = limits;
            Err(CompilerHostError::new(
                "BCEP_CGROUP_UNSUPPORTED",
                "cgroup v2 resource enforcement is supported only on Linux",
            ))
        }
    }

    #[cfg(target_os = "linux")]
    fn prepare_linux(limits: &CgroupV2Limits) -> Result<Self, CompilerHostError> {
        let parent = fs::canonicalize(&limits.parent).map_err(|error| {
            CompilerHostError::new(
                "BCEP_CGROUP_PARENT_INVALID",
                format!("cannot resolve delegated cgroup parent '{}': {error}", limits.parent.display()),
            )
        })?;
        if !parent.join("cgroup.controllers").is_file()
            || !parent.join("cgroup.subtree_control").is_file()
        {
            return Err(CompilerHostError::new(
                "BCEP_CGROUP_V2_REQUIRED",
                "configured parent is not a cgroup v2 directory",
            ));
        }

        let available = fs::read_to_string(parent.join("cgroup.controllers"))
            .map_err(|error| CompilerHostError::new("BCEP_CGROUP_PROBE_FAILED", error.to_string()))?;
        let enabled = fs::read_to_string(parent.join("cgroup.subtree_control"))
            .map_err(|error| CompilerHostError::new("BCEP_CGROUP_PROBE_FAILED", error.to_string()))?;
        for controller in limits.required_controllers() {
            if !available.split_whitespace().any(|entry| entry == controller) {
                return Err(CompilerHostError::new(
                    "BCEP_CGROUP_CONTROLLER_UNAVAILABLE",
                    format!("cgroup v2 controller '{controller}' is unavailable in the delegated parent"),
                ));
            }
            if !enabled.split_whitespace().any(|entry| entry == controller) {
                return Err(CompilerHostError::new(
                    "BCEP_CGROUP_CONTROLLER_NOT_DELEGATED",
                    format!("cgroup v2 controller '{controller}' is not enabled in parent cgroup.subtree_control"),
                ));
            }
        }

        let id = NEXT_CGROUP_ID.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("bro-provider-{}-{id}", std::process::id()));
        fs::create_dir(&path).map_err(|error| {
            CompilerHostError::new(
                "BCEP_CGROUP_CREATE_FAILED",
                format!("cannot create provider cgroup '{}': {error}", path.display()),
            )
        })?;

        let configured = (|| {
            if let Some(value) = limits.memory_max_bytes {
                write_control(&path.join("memory.max"), &value.to_string())?;
                write_control(&path.join("memory.swap.max"), "0")?;
                write_control(&path.join("memory.oom.group"), "1")?;
            }
            if let Some(quota) = limits.cpu_quota_micros {
                let period = limits.cpu_period_micros.expect("validated CPU period");
                write_control(&path.join("cpu.max"), &format!("{quota} {period}"))?;
            }
            if let Some(value) = limits.process_count_max {
                write_control(&path.join("pids.max"), &value.to_string())?;
            }
            let procs = OpenOptions::new().write(true).open(path.join("cgroup.procs"))
                .map_err(|error| CompilerHostError::new("BCEP_CGROUP_OPEN_FAILED", error.to_string()))?;
            let kill = OpenOptions::new().write(true).open(path.join("cgroup.kill"))
                .map_err(|error| CompilerHostError::new(
                    "BCEP_CGROUP_KILL_UNAVAILABLE",
                    format!("cgroup v2 cgroup.kill is required for bounded cleanup: {error}"),
                ))?;
            Ok((procs, kill))
        })();

        match configured {
            Ok((procs, kill)) => Ok(Self { path, procs, kill }),
            Err(error) => {
                let _ = fs::remove_dir(&path);
                Err(error)
            }
        }
    }

    pub(crate) fn child_policy(&self) -> ChildCgroup {
        use std::os::fd::AsRawFd;
        ChildCgroup { procs_fd: self.procs.as_raw_fd() }
    }

    pub(crate) fn kill_all(&mut self) -> Result<(), CompilerHostError> {
        self.kill.write_all(b"1\n").map_err(|error| {
            CompilerHostError::new("BCEP_CGROUP_KILL_FAILED", error.to_string())
        })
    }


    /// Wait for the kernel to report an empty cgroup before removing its directory.
    pub(crate) async fn cleanup(&mut self, timeout: std::time::Duration) -> Result<(), CompilerHostError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let events = fs::read_to_string(self.path.join("cgroup.events")).map_err(|error| {
                CompilerHostError::new("BCEP_CGROUP_EVENTS_READ_FAILED", error.to_string())
            })?;
            if events.lines().any(|line| line.trim() == "populated 0") {
                fs::remove_dir(&self.path).map_err(|error| {
                    CompilerHostError::new("BCEP_CGROUP_REMOVE_FAILED", error.to_string())
                })?;
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(CompilerHostError::new(
                    "BCEP_CGROUP_CLEANUP_TIMEOUT",
                    "provider cgroup remained populated after the cleanup deadline",
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

}

impl Drop for PreparedCgroup {
    fn drop(&mut self) {
        let _ = self.kill_all();
        let _ = fs::remove_dir(&self.path);
    }
}

impl ChildCgroup {
    /// Join before exec using only stack storage and async-signal-safe syscalls.
    #[cfg(target_os = "linux")]
    pub(crate) fn join_in_child(&self) -> std::io::Result<()> {
        let mut pid = unsafe { libc::getpid() } as u32;
        let mut digits = [0u8; 16];
        let mut index = digits.len();
        loop {
            index -= 1;
            digits[index] = b'0' + (pid % 10) as u8;
            pid /= 10;
            if pid == 0 { break; }
        }
        let mut line = [0u8; 17];
        let length = digits.len() - index;
        line[..length].copy_from_slice(&digits[index..]);
        line[length] = b'\n';
        // SAFETY: parent-opened descriptor and stack buffer remain valid.
        let written = unsafe {
            libc::write(self.procs_fd, line.as_ptr().cast(), (length + 1) as libc::size_t)
        };
        if written != (length + 1) as isize {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn join_in_child(&self) -> std::io::Result<()> {
        let _ = self;
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "cgroup v2 is Linux-only"))
    }
}

fn write_control(path: &Path, value: &str) -> Result<(), CompilerHostError> {
    let mut file = OpenOptions::new().write(true).open(path).map_err(|error| {
        CompilerHostError::new(
            "BCEP_CGROUP_CONTROL_OPEN_FAILED",
            format!("cannot open cgroup control '{}': {error}", path.display()),
        )
    })?;
    file.write_all(value.as_bytes()).map_err(|error| {
        CompilerHostError::new(
            "BCEP_CGROUP_CONTROL_WRITE_FAILED",
            format!("cannot configure cgroup control '{}': {error}", path.display()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_aggregate_limits_and_cpu_pairs() {
        let mut limits = CgroupV2Limits::new("/sys/fs/cgroup/bro");
        assert_eq!(limits.validate().unwrap_err().code, "BCEP_CGROUP_LIMIT_INVALID");
        limits.memory_max_bytes = Some(256 * 1024 * 1024);
        assert!(limits.validate().is_ok());
        limits.cpu_quota_micros = Some(50_000);
        assert_eq!(limits.validate().unwrap_err().code, "BCEP_CGROUP_LIMIT_INVALID");
        limits.cpu_period_micros = Some(100_000);
        assert!(limits.validate().is_ok());
        limits.process_count_max = Some(32);
        assert!(limits.validate().is_ok());
        limits.process_count_max = Some(0);
        assert_eq!(limits.validate().unwrap_err().code, "BCEP_CGROUP_LIMIT_INVALID");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn child_joins_preopened_membership_file_before_exec() {
        use std::{os::fd::AsRawFd, process::Command};

        let root = std::env::temp_dir().join(format!("bro-cgroup-procs-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let membership = root.join("cgroup.procs");
        fs::write(&membership, "").unwrap();
        let file = OpenOptions::new().write(true).open(&membership).unwrap();
        let policy = ChildCgroup { procs_fd: file.as_raw_fd() };
        let mut command = Command::new("/bin/true");
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(move || policy.join_in_child());
        }
        let child = command.spawn().unwrap();
        let pid = child.id();
        let status = child.wait_with_output().unwrap();
        assert!(status.status.success());
        let joined = fs::read_to_string(&membership).unwrap();
        assert_eq!(joined.trim(), pid.to_string());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_delegated_cgroup_enforces_controls_and_kills_members_when_configured() {
        use std::{os::unix::process::CommandExt, process::Command};

        let Some(parent) = std::env::var_os("BRO_TEST_CGROUP_V2_PARENT") else {
            // Ordinary CI runners do not necessarily delegate cgroup v2.
            return;
        };
        let mut limits = CgroupV2Limits::new(parent);
        limits.memory_max_bytes = Some(512 * 1024 * 1024);
        limits.cpu_quota_micros = Some(50_000);
        limits.cpu_period_micros = Some(100_000);
        limits.process_count_max = Some(32);
        let mut cgroup = PreparedCgroup::prepare(&limits).unwrap();
        assert_eq!(fs::read_to_string(cgroup.path.join("memory.max")).unwrap().trim(), "536870912");
        assert_eq!(fs::read_to_string(cgroup.path.join("memory.swap.max")).unwrap().trim(), "0");
        assert_eq!(fs::read_to_string(cgroup.path.join("cpu.max")).unwrap().trim(), "50000 100000");
        assert_eq!(fs::read_to_string(cgroup.path.join("pids.max")).unwrap().trim(), "32");

        let policy = cgroup.child_policy();
        let mut child = Command::new("/bin/sleep");
        child.arg("30");
        unsafe { child.pre_exec(move || policy.join_in_child()); }
        let mut child = child.spawn().unwrap();
        let members = fs::read_to_string(cgroup.path.join("cgroup.procs")).unwrap();
        assert!(members.lines().any(|line| line == child.id().to_string()));
        cgroup.kill_all().unwrap();
        let status = child.wait().unwrap();
        assert!(!status.success());
        let events = fs::read_to_string(cgroup.path.join("cgroup.events")).unwrap();
        assert!(events.lines().any(|line| line.trim() == "populated 0"));
    }

    #[test]
    fn rejects_non_cgroup_parent_before_creating_a_child() {
        let root = std::env::temp_dir().join(format!("bro-not-cgroup-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut limits = CgroupV2Limits::new(&root);
        limits.memory_max_bytes = Some(1024);
        let error = match PreparedCgroup::prepare(&limits) {
            Ok(_) => panic!("ordinary directory must not be accepted as cgroup v2"),
            Err(error) => error,
        };
        assert_eq!(error.code, "BCEP_CGROUP_V2_REQUIRED");
        let _ = fs::remove_dir_all(root);
    }
}
