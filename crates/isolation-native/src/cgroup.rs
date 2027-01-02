//! Per-invocation aggregate resource containment using delegated Linux cgroup v2.
//!
//! The host prepares controls before launch; the worker joins through a pre-opened
//! cgroup.procs descriptor in pre_exec, before any untrusted code is executed.

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuBandwidthLimit {
    /// Aggregate CPU time available per period, in microseconds.
    pub quota_micros: u64,
    /// Enforcement period, in microseconds (Linux accepts 1,000..=1,000,000).
    pub period_micros: u64,
}

impl CpuBandwidthLimit {
    pub fn validate(self) -> Result<(), super::IsolationError> {
        if self.quota_micros < 1_000 || !(1_000..=1_000_000).contains(&self.period_micros) {
            return Err(super::err(
                "BRO_ISOLATION_CPU_BANDWIDTH_INVALID",
                "CPU quota must be at least 1,000 microseconds and period must be between 1,000 and 1,000,000 microseconds",
            ));
        }
        Ok(())
    }
}

pub(crate) struct PreparedNativeCgroup {
    path: PathBuf,
    procs: File,
    kill: File,
}

#[derive(Clone, Copy)]
pub(crate) struct ChildCgroup {
    procs_fd: i32,
}

impl PreparedNativeCgroup {
    pub(crate) fn validate_parent(parent: &Path, require_pids: bool, require_cpu: bool) -> Result<PathBuf, super::IsolationError> {
        let parent = fs::canonicalize(parent).map_err(|error| {
            super::err("BRO_ISOLATION_CGROUP_PARENT_INVALID", format!("cannot resolve delegated cgroup parent: {error}"))
        })?;
        if !parent.join("cgroup.controllers").is_file()
            || !parent.join("cgroup.subtree_control").is_file()
        {
            return Err(super::err("BRO_ISOLATION_CGROUP_V2_REQUIRED", "configured parent is not a cgroup v2 directory"));
        }
        let available = fs::read_to_string(parent.join("cgroup.controllers"))
            .map_err(|error| super::err("BRO_ISOLATION_CGROUP_PROBE_FAILED", error.to_string()))?;
        let enabled = fs::read_to_string(parent.join("cgroup.subtree_control"))
            .map_err(|error| super::err("BRO_ISOLATION_CGROUP_PROBE_FAILED", error.to_string()))?;
        if !available.split_whitespace().any(|entry| entry == "memory")
            || !enabled.split_whitespace().any(|entry| entry == "memory")
        {
            return Err(super::err("BRO_ISOLATION_CGROUP_MEMORY_UNAVAILABLE", "memory controller must be available and enabled in the delegated cgroup parent"));
        }
        if require_pids && (!available.split_whitespace().any(|entry| entry == "pids")
            || !enabled.split_whitespace().any(|entry| entry == "pids"))
        {
            return Err(super::err("BRO_ISOLATION_CGROUP_PIDS_UNAVAILABLE", "pids controller must be available and enabled in the delegated cgroup parent"));
        }
        if require_cpu && (!available.split_whitespace().any(|entry| entry == "cpu")
            || !enabled.split_whitespace().any(|entry| entry == "cpu"))
        {
            return Err(super::err("BRO_ISOLATION_CGROUP_CPU_UNAVAILABLE", "cpu controller must be available and enabled in the delegated cgroup parent"));
        }
        Ok(parent)
    }

    pub(crate) fn prepare(
        parent: &Path,
        memory_max_bytes: u64,
        process_count_max: Option<u64>,
        cpu_bandwidth: Option<CpuBandwidthLimit>,
    ) -> Result<Self, super::IsolationError> {
        if memory_max_bytes == 0 || process_count_max == Some(0) {
            return Err(super::err("BRO_ISOLATION_CGROUP_LIMIT_INVALID", "cgroup memory and process limits must be non-zero"));
        }
        if let Some(limit) = cpu_bandwidth { limit.validate()?; }
        let parent = Self::validate_parent(parent, process_count_max.is_some(), cpu_bandwidth.is_some())?;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("bro-native-{}-{id}", std::process::id()));
        fs::create_dir(&path).map_err(|error| {
            super::err("BRO_ISOLATION_CGROUP_CREATE_FAILED", format!("cannot create invocation cgroup '{}': {error}", path.display()))
        })?;

        let configured = (|| {
            write_control(&path.join("memory.max"), &memory_max_bytes.to_string())?;
            write_control(&path.join("memory.swap.max"), "0")?;
            write_control(&path.join("memory.oom.group"), "1")?;
            if let Some(limit) = process_count_max {
                write_control(&path.join("pids.max"), &limit.to_string())?;
            }
            if let Some(limit) = cpu_bandwidth {
                write_control(&path.join("cpu.max"), &format!("{} {}", limit.quota_micros, limit.period_micros))?;
            }
            let procs = OpenOptions::new().write(true).open(path.join("cgroup.procs"))
                .map_err(|error| super::err("BRO_ISOLATION_CGROUP_OPEN_FAILED", error.to_string()))?;
            let kill = OpenOptions::new().write(true).open(path.join("cgroup.kill"))
                .map_err(|error| super::err("BRO_ISOLATION_CGROUP_KILL_UNAVAILABLE", error.to_string()))?;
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

    pub(crate) fn cleanup(&mut self, timeout: Duration) -> Result<(), super::IsolationError> {
        self.kill.write_all(b"1\n")
            .map_err(|error| super::err("BRO_ISOLATION_CGROUP_KILL_FAILED", error.to_string()))?;
        let deadline = Instant::now() + timeout;
        loop {
            let events = fs::read_to_string(self.path.join("cgroup.events"))
                .map_err(|error| super::err("BRO_ISOLATION_CGROUP_EVENTS_FAILED", error.to_string()))?;
            if events.lines().any(|line| line.trim() == "populated 0") {
                fs::remove_dir(&self.path)
                    .map_err(|error| super::err("BRO_ISOLATION_CGROUP_REMOVE_FAILED", error.to_string()))?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(super::err("BRO_ISOLATION_CGROUP_CLEANUP_TIMEOUT", "invocation cgroup remained populated after the cleanup deadline"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for PreparedNativeCgroup {
    fn drop(&mut self) {
        let _ = self.kill.write_all(b"1\n");
        let _ = fs::remove_dir(&self.path);
    }
}

impl ChildCgroup {
    /// Joins the invocation cgroup before exec using only stack storage and syscalls.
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
        let written = unsafe {
            libc::write(self.procs_fd, line.as_ptr().cast(), (length + 1) as libc::size_t)
        };
        if written != (length + 1) as isize {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

fn write_control(path: &Path, value: &str) -> Result<(), super::IsolationError> {
    let mut file = OpenOptions::new().write(true).open(path).map_err(|error| {
        super::err("BRO_ISOLATION_CGROUP_CONTROL_OPEN_FAILED", format!("{}: {error}", path.display()))
    })?;
    file.write_all(value.as_bytes()).map_err(|error| {
        super::err("BRO_ISOLATION_CGROUP_CONTROL_WRITE_FAILED", format!("{}: {error}", path.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ordinary_directory_as_cgroup_parent() {
        let path = std::env::temp_dir().join(format!("bro-native-not-cgroup-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        assert_eq!(
            PreparedNativeCgroup::validate_parent(&path, false, false).err().unwrap().code,
            "BRO_ISOLATION_CGROUP_V2_REQUIRED"
        );
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn rejects_invalid_cpu_bandwidth_period_and_quota() {
        assert!(CpuBandwidthLimit { quota_micros: 999, period_micros: 100_000 }.validate().is_err());
        assert!(CpuBandwidthLimit { quota_micros: 10_000, period_micros: 999 }.validate().is_err());
        assert!(CpuBandwidthLimit { quota_micros: 10_000, period_micros: 1_000_001 }.validate().is_err());
        assert!(CpuBandwidthLimit { quota_micros: 50_000, period_micros: 100_000 }.validate().is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn child_joins_preopened_cgroup_membership_descriptor() {
        use std::{os::fd::AsRawFd, process::Command};
        use std::os::unix::process::CommandExt;

        let root = std::env::temp_dir().join(format!("bro-native-cgroup-procs-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let membership = root.join("cgroup.procs");
        fs::write(&membership, "").unwrap();
        let file = OpenOptions::new().write(true).open(&membership).unwrap();
        let policy = ChildCgroup { procs_fd: file.as_raw_fd() };
        let mut command = Command::new("/bin/true");
        unsafe { command.pre_exec(move || policy.join_in_child()); }
        let child = command.spawn().unwrap();
        let pid = child.id();
        assert!(child.wait_with_output().unwrap().status.success());
        assert_eq!(fs::read_to_string(&membership).unwrap().trim(), pid.to_string());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_delegated_cgroup_enforces_memory_process_and_cpu_limits() {
        use std::{os::unix::process::CommandExt, process::Command};

        let Some(parent) = std::env::var_os("BRO_TEST_NATIVE_CGROUP_V2_PARENT") else { return; };
        let cpu = CpuBandwidthLimit { quota_micros: 50_000, period_micros: 100_000 };
        let mut cgroup = PreparedNativeCgroup::prepare(Path::new(&parent), 64 * 1024 * 1024, Some(8), Some(cpu)).unwrap();
        assert_eq!(fs::read_to_string(cgroup.path.join("memory.max")).unwrap().trim(), "67108864");
        assert_eq!(fs::read_to_string(cgroup.path.join("memory.swap.max")).unwrap().trim(), "0");
        assert_eq!(fs::read_to_string(cgroup.path.join("pids.max")).unwrap().trim(), "8");
        assert_eq!(fs::read_to_string(cgroup.path.join("cpu.max")).unwrap().trim(), "50000 100000");

        let policy = cgroup.child_policy();
        let mut worker = Command::new("/bin/sh");
        worker.args(["-c", "while :; do :; done"]);
        unsafe { worker.pre_exec(move || policy.join_in_child()); }
        let mut worker = worker.spawn().unwrap();
        std::thread::sleep(Duration::from_millis(350));
        let _ = worker.kill();
        let _ = worker.wait();

        let cpu_stat = fs::read_to_string(cgroup.path.join("cpu.stat")).unwrap();
        let throttled = cpu_stat.lines()
            .find_map(|line| line.strip_prefix("nr_throttled "))
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        cgroup.cleanup(Duration::from_secs(2)).unwrap();
        assert!(throttled > 0, "CPU-bound worker was not throttled; cpu.stat: {cpu_stat}");
    }
}
