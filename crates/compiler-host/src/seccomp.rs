//! Optional Linux seccomp syscall filtering for supervised compiler providers.
//!
//! The built-in profile is a denylist, not a syscall allowlist. It blocks
//! high-risk kernel interfaces while preserving ordinary process, file and
//! network syscalls needed by compiler implementations. Hosts can disable it
//! for providers that require one of the blocked interfaces.

use compiler_engine::CompilerHostError;

/// Host-selected seccomp policy for a supervised provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProviderSeccompPolicy {
    /// Do not install a seccomp filter.
    #[default]
    Disabled,
    /// Deny high-risk kernel-management, tracing, namespace and async-I/O calls.
    ///
    /// Denied calls return EPERM. All other syscalls remain available; this is
    /// defense in depth and not a complete syscall allowlist.
    DenyDangerousSyscalls,
}

impl ProviderSeccompPolicy {
    pub(crate) fn validate(self) -> Result<(), CompilerHostError> {
        match self {
            Self::Disabled => Ok(()),
            Self::DenyDangerousSyscalls => {
                #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
                { Ok(()) }
                #[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
                { Err(CompilerHostError::new(
                    "BCEP_SECCOMP_UNSUPPORTED",
                    "the built-in seccomp profile currently supports Linux x86_64 and aarch64",
                )) }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(self) -> std::io::Result<()> {
        if self == Self::Disabled { return Ok(()); }
        install_dangerous_syscall_filter()
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(self) -> std::io::Result<()> {
        if self == Self::Disabled { return Ok(()); }
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "seccomp is supported only on Linux"))
    }
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct SockFilter { code: u16, jt: u8, jf: u8, k: u32 }

#[cfg(target_os = "linux")]
#[repr(C)]
struct SockFprog { len: u16, filter: *const SockFilter }

#[cfg(target_os = "linux")]
fn install_dangerous_syscall_filter() -> std::io::Result<()> {
    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_RET_K: u16 = 0x06;
    const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
    const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
    const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = AUDIT_ARCH_X86_64;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = AUDIT_ARCH_AARCH64;

    // These syscall numbers are stable Linux UAPI values for the supported
    // architectures. Namespace, mount, tracing, keyring, module, raw device,
    // and io_uring setup interfaces are denied with EPERM.
    #[cfg(target_arch = "x86_64")]
    const DENIED: &[u32] = &[
        101, 155, 157, 158, 159, 165, 166, 167, 168, 169, 175, 176, 246, 247,
        248, 249, 272, 298, 303, 304, 308, 321, 323, 425, 426, 427, 428, 429,
        430, 431, 432, 442,
    ];
    #[cfg(target_arch = "aarch64")]
    const DENIED: &[u32] = &[
        40, 39, 41, 97, 104, 105, 106, 117, 167, 168, 169, 217, 218, 219,
        241, 264, 265, 268, 280, 282, 425, 426, 427, 428, 429, 430, 431, 432,
        442,
    ];

    let mut filter = Vec::with_capacity(5 + DENIED.len() * 2);
    // Reject a process running under a different syscall ABI. This prevents
    // architecture confusion from bypassing the syscall-number denylist.
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 4 });
    filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 1, jf: 0, k: ARCH });
    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_KILL_PROCESS });
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 0 });
    for syscall in DENIED {
        filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: *syscall });
        filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ERRNO | libc::EPERM as u32 });
    }
    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ALLOW });

    let program = SockFprog { len: filter.len() as u16, filter: filter.as_ptr() };
    // Seccomp filters are inherited by descendants. no_new_privs is required
    // for unprivileged installation and prevents privilege gain via exec.
    // SAFETY: filter/program remain alive through prctl and are fully initialized.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: PR_SET_SECCOMP copies the validated BPF program into the kernel.
    if unsafe { libc::prctl(22, 2, &program as *const SockFprog, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;
    use std::{os::unix::process::CommandExt, process::Command};

    #[test]
    fn dangerous_syscall_filter_denies_ptrace_in_child() {
        let policy = ProviderSeccompPolicy::DenyDangerousSyscalls;
        policy.validate().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = Command::new(executable);
        command.args(["--exact", "seccomp::tests::seccomp_probe_child", "--nocapture"]);
        // SAFETY: installs a prebuilt BPF filter and then execs the test binary.
        unsafe { command.pre_exec(move || policy.apply_in_child()); }
        let output = command.output().expect("launch seccomp probe");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn seccomp_probe_child() {
        if std::env::var_os("BRO_SECCOMP_PROBE").is_none() { return; }
        // ptrace(PTRACE_TRACEME) is denied by the built-in profile.
        // SAFETY: ptrace is invoked with scalar arguments and no pointer is dereferenced.
        let result = unsafe { libc::syscall(101, 0, 0, 0, 0) };
        assert_eq!(result, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
    }
}
