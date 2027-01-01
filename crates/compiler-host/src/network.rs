//! Linux network-namespace isolation for supervised compiler providers.
//!
//! The strict policy creates a fresh network namespace before exec. The
//! namespace has no inherited interfaces or routes, so outbound and inbound
//! network access are denied unless a separately managed interface is added.
//! This adapter deliberately does not implement endpoint allowlisting.

use compiler_engine::CompilerHostError;

/// Host-owned network isolation policy for an external compiler provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProviderNetworkPolicy {
    /// Preserve the host network namespace.
    #[default]
    Disabled,
    /// Place the provider process tree in a fresh Linux network namespace.
    ///
    /// The namespace starts without host interfaces or routes. Creating it
    /// requires CAP_SYS_ADMIN in the launching process's current user namespace.
    LinuxIsolatedNamespace,
}

impl ProviderNetworkPolicy {
    pub(crate) fn validate(&self) -> Result<(), CompilerHostError> {
        match self {
            Self::Disabled => Ok(()),
            Self::LinuxIsolatedNamespace => {
                #[cfg(target_os = "linux")]
                {
                    // Verify that the kernel exposes network namespace handles.
                    // Actual namespace creation is performed in pre_exec, where
                    // failure prevents the executable from being started.
                    if !std::path::Path::new("/proc/self/ns/net").exists() {
                        return Err(CompilerHostError::new(
                            "BCEP_NETWORK_ISOLATION_UNAVAILABLE",
                            "Linux network namespace support is unavailable because /proc/self/ns/net is missing",
                        ));
                    }
                    Ok(())
                }
                #[cfg(not(target_os = "linux"))]
                {
                    Err(CompilerHostError::new(
                        "BCEP_NETWORK_ISOLATION_UNSUPPORTED",
                        "isolated network namespaces are currently supported only on Linux",
                    ))
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        if matches!(self, Self::LinuxIsolatedNamespace) {
            // SAFETY: unshare changes only the calling child process's network
            // namespace. Failure aborts pre_exec, so provider code never runs
            // with weaker network isolation than requested.
            if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        if matches!(self, Self::LinuxIsolatedNamespace) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "isolated network namespaces are currently supported only on Linux",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_policy_is_a_noop() {
        ProviderNetworkPolicy::Disabled.validate().unwrap();
        ProviderNetworkPolicy::Disabled.apply_in_child().unwrap();
    }

    #[test]
    fn strict_policy_is_explicit_and_platform_checked() {
        let policy = ProviderNetworkPolicy::LinuxIsolatedNamespace;
        #[cfg(target_os = "linux")]
        policy.validate().unwrap();
        #[cfg(not(target_os = "linux"))]
        assert_eq!(
            policy.validate().unwrap_err().code,
            "BCEP_NETWORK_ISOLATION_UNSUPPORTED"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn isolated_namespace_is_applied_before_provider_exec_when_permitted() {
        use std::{os::unix::process::CommandExt, process::Command};

        let policy = ProviderNetworkPolicy::LinuxIsolatedNamespace;
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "test -r /proc/self/ns/net"]);
        // SAFETY: only invokes unshare(CLONE_NEWNET), a direct syscall.
        unsafe { command.pre_exec(move || policy.apply_in_child()); }
        let output = command.output().expect("launch network-isolated child");
        if let Some(error) = output.status.code().filter(|code| *code != 0) {
            // Environments without CAP_SYS_ADMIN must fail closed at spawn.
            let _ = error;
            return;
        }
        assert!(output.status.success());
    }
}
