//! Linux capability bounding-set reduction for supervised providers.
//!
//! Dropping the bounding set is irreversible for the child and inherited by
//! descendants. This policy is intentionally separate from UID/GID dropping:
//! capability removal is applied before the optional execution-identity change.

use compiler_engine::CompilerHostError;

/// Host-owned Linux capability policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProviderCapabilityPolicy {
    /// Preserve the supervisor's capability bounding set.
    #[default]
    Disabled,
    /// Drop every capability from the child process bounding set and clear
    /// ambient capabilities. Requires CAP_SETPCAP in the launching process.
    DropBoundingSet,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedCapabilityPolicy {
    last_capability: u32,
}

impl ProviderCapabilityPolicy {
    pub(crate) fn prepare(self) -> Result<Option<PreparedCapabilityPolicy>, CompilerHostError> {
        match self {
            Self::Disabled => Ok(None),
            Self::DropBoundingSet => {
                #[cfg(target_os = "linux")]
                {
                    // Dropping the bounding set requires CAP_SETPCAP. Checking
                    // effective UID is a conservative preflight; the child
                    // syscall remains authoritative and fails closed.
                    if unsafe { libc::geteuid() } != 0 {
                        return Err(CompilerHostError::new(
                            "BCEP_CAPABILITY_PRIVILEGE_REQUIRED",
                            "dropping the provider capability bounding set requires a privileged supervisor with CAP_SETPCAP",
                        ));
                    }
                    let status = std::fs::read_to_string("/proc/self/status")
                        .map_err(|error| CompilerHostError::new(
                            "BCEP_CAPABILITY_PROBE_FAILED",
                            format!("cannot inspect effective Linux capabilities: {error}"),
                        ))?;
                    let effective = status.lines()
                        .find(|line| line.starts_with("CapEff:"))
                        .and_then(|line| line.split_whitespace().nth(1))
                        .and_then(|value| u64::from_str_radix(value, 16).ok())
                        .ok_or_else(|| CompilerHostError::new(
                            "BCEP_CAPABILITY_PROBE_FAILED",
                            "cannot parse CapEff from /proc/self/status",
                        ))?;
                    if effective & (1 << 8) == 0 {
                        return Err(CompilerHostError::new(
                            "BCEP_CAPABILITY_PRIVILEGE_REQUIRED",
                            "the supervisor lacks CAP_SETPCAP in its effective capability set",
                        ));
                    }
                    let last = std::fs::read_to_string("/proc/sys/kernel/cap_last_cap")
                        .map_err(|error| CompilerHostError::new(
                            "BCEP_CAPABILITY_PROBE_FAILED",
                            format!("cannot read Linux cap_last_cap: {error}"),
                        ))?
                        .trim()
                        .parse::<u32>()
                        .map_err(|error| CompilerHostError::new(
                            "BCEP_CAPABILITY_PROBE_FAILED",
                            format!("invalid Linux cap_last_cap value: {error}"),
                        ))?;
                    if last > 63 {
                        return Err(CompilerHostError::new(
                            "BCEP_CAPABILITY_PROBE_FAILED",
                            format!("kernel capability index {last} exceeds supported bound 63"),
                        ));
                    }
                    Ok(Some(PreparedCapabilityPolicy { last_capability: last }))
                }
                #[cfg(not(target_os = "linux"))]
                {
                    Err(CompilerHostError::new(
                        "BCEP_CAPABILITY_UNSUPPORTED",
                        "capability bounding-set isolation is currently supported only on Linux",
                    ))
                }
            }
        }
    }
}

impl PreparedCapabilityPolicy {
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(self) -> std::io::Result<()> {
        const PR_CAPBSET_DROP: libc::c_int = 24;
        const PR_CAP_AMBIENT: libc::c_int = 47;
        const PR_CAP_AMBIENT_CLEAR_ALL: libc::c_ulong = 4;

        // Clear ambient capabilities before reducing the bounding set.
        // SAFETY: prctl receives scalar arguments and does not dereference pointers.
        if unsafe { libc::prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) } != 0 {
            let error = std::io::Error::last_os_error();
            // Kernels predating ambient capabilities report EINVAL; no ambient
            // set exists there, so the bounding-set reduction remains valid.
            if error.raw_os_error() != Some(libc::EINVAL) {
                return Err(error);
            }
        }

        for capability in 0..=self.last_capability {
            // SAFETY: PR_CAPBSET_DROP takes a capability number as a scalar.
            if unsafe { libc::prctl(PR_CAPBSET_DROP, capability as libc::c_ulong, 0, 0, 0) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(self) -> std::io::Result<()> {
        let _ = self;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "capability bounding-set isolation is currently supported only on Linux",
        ))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{os::unix::process::CommandExt, process::Command};

    #[test]
    fn unprivileged_host_rejects_bounding_set_reduction_before_spawn() {
        if unsafe { libc::geteuid() } == 0 { return; }
        assert_eq!(
            ProviderCapabilityPolicy::DropBoundingSet.prepare().unwrap_err().code,
            "BCEP_CAPABILITY_PRIVILEGE_REQUIRED"
        );
    }

    #[test]
    fn privileged_child_has_empty_capability_bounding_set() {
        if unsafe { libc::geteuid() } != 0 { return; }
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let effective = status.lines().find(|line| line.starts_with("CapEff:")).and_then(|line| line.split_whitespace().nth(1)).and_then(|value| u64::from_str_radix(value, 16).ok()).unwrap();
        if effective & (1 << 8) == 0 { return; }
        let prepared = ProviderCapabilityPolicy::DropBoundingSet.prepare().unwrap().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = Command::new(executable);
        command
            .args(["--exact", "capabilities::tests::capability_probe_child", "--nocapture"])
            .env("BRO_CAPABILITY_PROBE", "1");
        // SAFETY: applies only PR_CAP_AMBIENT_CLEAR_ALL and PR_CAPBSET_DROP.
        unsafe { command.pre_exec(move || prepared.apply_in_child()); }
        let output = command.output().expect("launch capability probe");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn capability_probe_child() {
        if std::env::var_os("BRO_CAPABILITY_PROBE").is_none() { return; }
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|line| line.starts_with("CapBnd:")).unwrap();
        let value = u64::from_str_radix(line.split_whitespace().nth(1).unwrap(), 16).unwrap();
        assert_eq!(value, 0, "child capability bounding set must be empty");
    }
}
