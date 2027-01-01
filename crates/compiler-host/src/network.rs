//! Host-owned network isolation policies for supervised compiler providers.
//!
//! Linux supports two deliberately distinct controls:
//! - a fresh network namespace, which denies access to host networking;
//! - Landlock TCP port rules, which allow selected local/remote TCP ports while
//!   denying all other TCP bind/connect operations.
//!
//! Landlock port rules do not filter destination IP addresses and do not
//! constrain UDP, raw sockets, or other non-TCP networking.

use compiler_engine::CompilerHostError;

/// Host-owned network isolation policy for an external compiler provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ProviderNetworkPolicy {
    /// Preserve the host network namespace and ordinary network permissions.
    #[default]
    Disabled,
    /// Place the provider process tree in a fresh Linux network namespace.
    ///
    /// The namespace starts without host interfaces or routes. Creating it
    /// requires CAP_SYS_ADMIN in the launching process's current user namespace.
    LinuxIsolatedNamespace,
    /// Restrict TCP bind and connect operations to explicitly allowed ports.
    ///
    /// Landlock ABI v4 or newer is required. An empty list denies every
    /// operation of that kind. These are port rules, not IP/host allowlists;
    /// UDP and other non-TCP protocols are outside this policy's scope.
    LandlockTcpPorts {
        allowed_connect_ports: Vec<u16>,
        allowed_bind_ports: Vec<u16>,
    },
}

impl ProviderNetworkPolicy {
    pub(crate) fn validate(&self) -> Result<(), CompilerHostError> {
        match self {
            Self::Disabled => Ok(()),
            Self::LinuxIsolatedNamespace => {
                #[cfg(target_os = "linux")]
                {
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
            Self::LandlockTcpPorts { allowed_connect_ports, allowed_bind_ports } => {
                if allowed_connect_ports.iter().chain(allowed_bind_ports).any(|port| *port == 0) {
                    return Err(CompilerHostError::new(
                        "BCEP_NETWORK_PORT_INVALID",
                        "TCP port zero is not valid in a Landlock provider network allowlist",
                    ));
                }
                #[cfg(target_os = "linux")]
                {
                    let abi = landlock_abi_version().map_err(|error| {
                        CompilerHostError::new(
                            "BCEP_NETWORK_ISOLATION_UNAVAILABLE",
                            format!("cannot query Linux Landlock network support: {error}"),
                        )
                    })?;
                    if abi < 4 {
                        return Err(CompilerHostError::new(
                            "BCEP_NETWORK_ISOLATION_UNAVAILABLE",
                            format!("Landlock ABI v4 is required for TCP port isolation; kernel reports ABI {abi}"),
                        ));
                    }
                    Ok(())
                }
                #[cfg(not(target_os = "linux"))]
                {
                    Err(CompilerHostError::new(
                        "BCEP_NETWORK_ISOLATION_UNSUPPORTED",
                        "Landlock TCP port isolation is currently supported only on Linux",
                    ))
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        match self {
            Self::Disabled => Ok(()),
            Self::LinuxIsolatedNamespace => {
                // SAFETY: unshare changes only the calling child process's
                // network namespace. Failure aborts pre_exec, so provider code
                // never runs with weaker isolation than requested.
                if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            }
            Self::LandlockTcpPorts { allowed_connect_ports, allowed_bind_ports } => {
                apply_landlock_tcp_ports(allowed_connect_ports, allowed_bind_ports)
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        match self {
            Self::Disabled => Ok(()),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "the selected provider network isolation policy is supported only on Linux",
            )),
        }
    }
}

#[cfg(target_os = "linux")]
fn landlock_abi_version() -> std::io::Result<i32> {
    // LANDLOCK_CREATE_RULESET_VERSION is queried with a null ruleset pointer
    // and a zero size. Linux reserves syscall numbers 444-446 for Landlock.
    // SAFETY: the query form does not dereference the null pointer.
    let result = unsafe { libc::syscall(444, std::ptr::null::<u8>(), 0usize, 1u32) };
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(result as i32)
    }
}

#[cfg(target_os = "linux")]
fn apply_landlock_tcp_ports(
    allowed_connect_ports: &[u16],
    allowed_bind_ports: &[u16],
) -> std::io::Result<()> {
    use std::mem::size_of;

    const LANDLOCK_ACCESS_NET_BIND_TCP: u64 = 1 << 0;
    const LANDLOCK_ACCESS_NET_CONNECT_TCP: u64 = 1 << 1;
    const LANDLOCK_RULE_NET_PORT: u32 = 2;

    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
        handled_access_net: u64,
    }

    #[repr(C)]
    struct NetPortAttr {
        allowed_access: u64,
        port: u64,
    }

    // Handle both rights even when one allowlist is empty. This makes the
    // empty list an explicit deny-all policy instead of inheriting ambient
    // bind/connect permissions.
    let ruleset_attr = RulesetAttr {
        handled_access_fs: 0,
        handled_access_net: LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP,
    };

    // SAFETY: the structure matches the Landlock ABI v4 ruleset prefix and
    // remains alive for the duration of the syscall.
    let ruleset_fd = unsafe {
        libc::syscall(444, &ruleset_attr as *const RulesetAttr, size_of::<RulesetAttr>(), 0u32) as i32
    };
    if ruleset_fd < 0 {
        return Err(std::io::Error::last_os_error());
    }

    let result = (|| {
        for port in allowed_connect_ports {
            let rule = NetPortAttr {
                allowed_access: LANDLOCK_ACCESS_NET_CONNECT_TCP,
                port: u64::from(*port),
            };
            // SAFETY: ruleset_fd is valid and rule is fully initialized.
            if unsafe { libc::syscall(445, ruleset_fd, LANDLOCK_RULE_NET_PORT, &rule as *const NetPortAttr, 0u32) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        for port in allowed_bind_ports {
            let rule = NetPortAttr {
                allowed_access: LANDLOCK_ACCESS_NET_BIND_TCP,
                port: u64::from(*port),
            };
            // SAFETY: ruleset_fd is valid and rule is fully initialized.
            if unsafe { libc::syscall(445, ruleset_fd, LANDLOCK_RULE_NET_PORT, &rule as *const NetPortAttr, 0u32) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }

        // SAFETY: no_new_privs is required before restrict_self for an
        // unprivileged process and does not dereference pointer arguments.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: ruleset_fd is the live descriptor created above.
        if unsafe { libc::syscall(446, ruleset_fd, 0u32) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    })();

    // SAFETY: ruleset_fd was returned by create_ruleset and is owned here.
    unsafe { libc::close(ruleset_fd); }
    result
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
        assert_eq!(policy.validate().unwrap_err().code, "BCEP_NETWORK_ISOLATION_UNSUPPORTED");
    }

    #[test]
    fn landlock_tcp_policy_rejects_port_zero() {
        let policy = ProviderNetworkPolicy::LandlockTcpPorts {
            allowed_connect_ports: vec![443, 0],
            allowed_bind_ports: vec![],
        };
        assert_eq!(policy.validate().unwrap_err().code, "BCEP_NETWORK_PORT_INVALID");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn landlock_tcp_policy_requires_abi_four_or_newer() {
        let policy = ProviderNetworkPolicy::LandlockTcpPorts {
            allowed_connect_ports: vec![443],
            allowed_bind_ports: vec![],
        };
        let abi = landlock_abi_version().unwrap();
        if abi >= 4 {
            policy.validate().unwrap();
        } else {
            assert_eq!(policy.validate().unwrap_err().code, "BCEP_NETWORK_ISOLATION_UNAVAILABLE");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn isolated_namespace_is_applied_before_provider_exec_when_permitted() {
        use std::{os::unix::process::CommandExt, process::Command};

        let policy = ProviderNetworkPolicy::LinuxIsolatedNamespace;
        let parent_namespace = std::fs::read_link("/proc/self/ns/net").unwrap().to_string_lossy().into_owned();
        let mut command = Command::new("/bin/readlink");
        command.arg("/proc/self/ns/net");
        // SAFETY: only invokes unshare(CLONE_NEWNET), a direct syscall.
        unsafe { command.pre_exec(move || policy.apply_in_child()); }
        let output = match command.output() {
            Ok(output) => output,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EPERM | libc::EINVAL | libc::ENOSYS)) => {
                // Restricted CI containers may not delegate CAP_SYS_ADMIN.
                // The failed pre_exec prevents the child executable from running.
                return;
            }
            Err(error) => panic!("launch network-isolated child: {error}"),
        };
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let child_namespace = String::from_utf8(output.stdout).unwrap();
        assert_ne!(child_namespace.trim(), parent_namespace);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn landlock_tcp_probe_child() {
        let values = [
            "BRO_LANDLOCK_ALLOWED_TCP_PORT",
            "BRO_LANDLOCK_DENIED_TCP_PORT",
            "BRO_LANDLOCK_ALLOWED_BIND_PORT",
            "BRO_LANDLOCK_DENIED_BIND_PORT",
        ];
        let ports = values.map(std::env::var);
        if ports.iter().any(Result::is_err) {
            return;
        }
        let ports = ports.map(|value| value.unwrap().parse::<u16>().unwrap());
        let [allowed_connect, denied_connect, allowed_bind, denied_bind] = ports;

        assert!(std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], allowed_connect)),
            std::time::Duration::from_secs(2),
        ).is_ok(), "configured TCP connect port should be allowed");
        assert!(std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], denied_connect)),
            std::time::Duration::from_secs(2),
        ).is_err(), "unlisted TCP connect port should be denied");
        assert!(std::net::TcpListener::bind(("127.0.0.1", allowed_bind)).is_ok(),
            "configured TCP bind port should be allowed");
        assert!(std::net::TcpListener::bind(("127.0.0.1", denied_bind)).is_err(),
            "unlisted TCP bind port should be denied");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn landlock_tcp_allowlist_permits_only_configured_connect_ports() {
        use std::{net::TcpListener, os::unix::process::CommandExt, process::Command};

        let policy = ProviderNetworkPolicy::LandlockTcpPorts {
            allowed_connect_ports: vec![],
            allowed_bind_ports: vec![],
        };
        if policy.validate().is_err() {
            // The policy validation test above verifies the fail-closed
            // capability error on kernels without Landlock ABI v4.
            return;
        }

        let allowed_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let denied_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let allowed_port = allowed_listener.local_addr().unwrap().port();
        let denied_port = denied_listener.local_addr().unwrap().port();
        let allowed_bind_reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let denied_bind_reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let allowed_bind_port = allowed_bind_reservation.local_addr().unwrap().port();
        let denied_bind_port = denied_bind_reservation.local_addr().unwrap().port();
        let policy = ProviderNetworkPolicy::LandlockTcpPorts {
            allowed_connect_ports: vec![allowed_port],
            allowed_bind_ports: vec![allowed_bind_port],
        };

        let executable = std::env::current_exe().unwrap();
        let mut command = Command::new(executable);
        command
            .args(["--exact", "network::tests::landlock_tcp_probe_child", "--nocapture"])
            .env("BRO_LANDLOCK_ALLOWED_TCP_PORT", allowed_port.to_string())
            .env("BRO_LANDLOCK_DENIED_TCP_PORT", denied_port.to_string())
            .env("BRO_LANDLOCK_ALLOWED_BIND_PORT", allowed_bind_port.to_string())
            .env("BRO_LANDLOCK_DENIED_BIND_PORT", denied_bind_port.to_string());
        // Release the reserved bind ports immediately before the child starts.
        drop(allowed_bind_reservation);
        drop(denied_bind_reservation);
        // SAFETY: the pre-exec hook applies only the requested Landlock TCP
        // policy. The test binary is not started if ruleset installation fails.
        unsafe { command.pre_exec(move || policy.apply_in_child()); }
        let output = command.output().expect("start Landlock TCP probe child");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
}
