//! Optional Linux seccomp syscall filtering for supervised compiler providers.
//!
//! The built-in profile is a denylist, not a syscall allowlist. It blocks
//! high-risk kernel interfaces while preserving ordinary process, file and
//! network syscalls needed by compiler implementations. The BPF program is
//! constructed in the host before fork/exec; the pre-exec hook performs only
//! the seccomp/no_new_privs syscalls and does not allocate memory.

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

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SockFilter { code: u16, jt: u8, jf: u8, k: u32 }

#[cfg(target_os = "linux")]
#[repr(C)]
struct SockFprog { len: u16, filter: *const SockFilter }

/// Fully prepared filter. Construction and allocation occur in the host
/// process, never in the post-fork pre-exec hook.
#[derive(Debug)]
pub(crate) struct PreparedSeccompPolicy {
    #[cfg(target_os = "linux")]
    filter: Vec<SockFilter>,
}

impl ProviderSeccompPolicy {
    pub(crate) fn prepare(self) -> Result<Option<PreparedSeccompPolicy>, CompilerHostError> {
        match self {
            Self::Disabled => Ok(None),
            Self::DenyDangerousSyscalls => {
                #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
                { Ok(Some(PreparedSeccompPolicy { filter: build_dangerous_syscall_filter() })) }
                #[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
                { Err(CompilerHostError::new(
                    "BCEP_SECCOMP_UNSUPPORTED",
                    "the built-in seccomp profile currently supports Linux x86_64 and aarch64",
                )) }
            }
        }
    }

    pub(crate) fn validate(self) -> Result<(), CompilerHostError> {
        self.prepare().map(|_| ())
    }
}

impl PreparedSeccompPolicy {
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        const PR_SET_SECCOMP: libc::c_int = 22;
        const SECCOMP_MODE_FILTER: libc::c_ulong = 2;
        let program = SockFprog { len: self.filter.len() as u16, filter: self.filter.as_ptr() };
        // SAFETY: the immutable filter and fprog remain alive through prctl;
        // the kernel copies the BPF program before this function returns.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: program points to a prevalidated BPF instruction sequence.
        if unsafe { libc::prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program as *const SockFprog, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        let _ = self;
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "seccomp is supported only on Linux"))
    }
}

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn build_dangerous_syscall_filter() -> Vec<SockFilter> {
    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_JMP_JGE_K: u16 = 0x35;
    const BPF_JMP_JSET_K: u16 = 0x45;
    const BPF_RET_K: u16 = 0x06;
    const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;

    // Linux UAPI syscall numbers for x86_64 and aarch64. Deny mount and
    // namespace changes, tracing, module loading, keyring, BPF/perf, handles,
    // userfaultfd, and io_uring setup interfaces.
    #[cfg(target_arch = "x86_64")]
    const DENIED: &[u32] = &[
        101, 155, 157, 165, 166, 167, 168, 169, 175, 176, 246, 248, 249, 250, 313, 320, 272, 298, 303, 304, 308, 321, 323, 425, 426, 427, 428, 429, 430,
        431, 432, 442,
    ];
    #[cfg(target_arch = "aarch64")]
    const DENIED: &[u32] = &[
        39, 40, 41, 97, 104, 105, 106, 117, 142, 217, 218, 219, 224, 225, 273,
        241, 264, 265, 268, 280, 282, 294, 425, 426, 427, 428, 429, 430, 431, 432,
        442,
    ];

    let mut filter = Vec::with_capacity(12 + DENIED.len() * 2);
    // Reject a process running under a different syscall ABI. This prevents
    // architecture confusion from bypassing the syscall-number denylist.
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 4 });
    filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 1, jf: 0, k: ARCH });
    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_KILL_PROCESS });
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 0 });
    #[cfg(target_arch = "x86_64")]
    {
        // x32 shares AUDIT_ARCH_X86_64 but sets bit 30 in the syscall number.
        // Kill that ABI rather than allowing it to bypass the native denylist.
        filter.push(SockFilter { code: BPF_JMP_JGE_K, jt: 0, jf: 1, k: 0x4000_0000 });
        filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_KILL_PROCESS });
    }
    for syscall in DENIED {
        filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: *syscall });
        filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ERRNO | libc::EPERM as u32 });
    }

    // clone(2) can create new mount/user/PID/network namespaces through its
    // flags even when unshare(2) and setns(2) are denied. Inspect clone's
    // first argument and deny only namespace-creation flags so ordinary thread
    // creation remains available. clone3's pointed-to argument structure
    // cannot be safely dereferenced by classic seccomp BPF, so return ENOSYS
    // and allow libc/runtime fallback to clone(2).
    #[cfg(target_arch = "x86_64")]
    const CLONE_SYSCALL: u32 = 56;
    #[cfg(target_arch = "aarch64")]
    const CLONE_SYSCALL: u32 = 220;
    const CLONE3_SYSCALL: u32 = 435;
    const CLONE_NAMESPACE_FLAGS: u32 =
        0x0000_0080 | // CLONE_NEWTIME
        0x0002_0000 | // CLONE_NEWNS
        0x0200_0000 | // CLONE_NEWCGROUP
        0x0400_0000 | // CLONE_NEWUTS
        0x0800_0000 | // CLONE_NEWIPC
        0x1000_0000 | // CLONE_NEWUSER
        0x2000_0000 | // CLONE_NEWPID
        0x4000_0000;  // CLONE_NEWNET
    // seccomp_data.args[0] starts at byte offset 16.
    filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 0, jf: 1, k: CLONE3_SYSCALL });
    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ERRNO | libc::ENOSYS as u32 });
    filter.push(SockFilter { code: BPF_JMP_JEQ_K, jt: 0, jf: 4, k: CLONE_SYSCALL });
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 16 });
    filter.push(SockFilter { code: BPF_JMP_JSET_K, jt: 0, jf: 1, k: CLONE_NAMESPACE_FLAGS });
    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ERRNO | libc::EPERM as u32 });
    filter.push(SockFilter { code: BPF_LD_W_ABS, jt: 0, jf: 0, k: 0 });

    filter.push(SockFilter { code: BPF_RET_K, jt: 0, jf: 0, k: SECCOMP_RET_ALLOW });
    filter
}

#[cfg(all(test, target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;
    use std::{os::unix::process::CommandExt, process::Command};

    #[test]
    fn dangerous_syscall_filter_denies_ptrace_in_child() {
        let prepared = ProviderSeccompPolicy::DenyDangerousSyscalls.prepare().unwrap().unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = Command::new(executable);
        command
            .args(["--exact", "seccomp::tests::seccomp_probe_child", "--nocapture"])
            .env("BRO_SECCOMP_PROBE", "1");
        // SAFETY: the BPF filter was built in the parent; pre_exec only installs it.
        unsafe { command.pre_exec(move || prepared.apply_in_child()); }
        let output = command.output().expect("launch seccomp probe");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn seccomp_probe_child() {
        if std::env::var_os("BRO_SECCOMP_PROBE").is_none() { return; }
        // ptrace(PTRACE_TRACEME) is denied by the built-in profile.
        // SAFETY: ptrace is invoked with scalar arguments and no pointer is dereferenced.
        #[cfg(target_arch = "x86_64")]
        const PTRACE_SYSCALL: libc::c_long = 101;
        #[cfg(target_arch = "aarch64")]
        const PTRACE_SYSCALL: libc::c_long = 117;
        let result = unsafe { libc::syscall(PTRACE_SYSCALL, 0, 0, 0, 0) };
        assert_eq!(result, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));

        // Namespace creation through clone(2) must also be denied; merely
        // blocking unshare(2)/setns(2) is insufficient because clone accepts
        // CLONE_NEW* flags.
        #[cfg(target_arch = "x86_64")]
        const CLONE_SYSCALL: libc::c_long = 56;
        #[cfg(target_arch = "aarch64")]
        const CLONE_SYSCALL: libc::c_long = 220;
        let clone_result = unsafe {
            libc::syscall(
                CLONE_SYSCALL,
                (libc::CLONE_NEWUSER | libc::SIGCHLD) as libc::c_ulong,
                std::ptr::null_mut::<libc::c_void>(),
                0usize,
                0usize,
                0usize,
            )
        };
        if clone_result == 0 {
            unsafe { libc::_exit(0); }
        }
        assert_eq!(clone_result, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));

        // clone3 is intentionally reported as unavailable so runtimes can
        // fall back to clone(2), where namespace flags are inspected.
        let clone3_result = unsafe {
            libc::syscall(435, std::ptr::null::<libc::c_void>(), 0usize)
        };
        assert_eq!(clone3_result, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ENOSYS));

        // Ordinary thread creation must remain usable; only clone namespace
        // flags are denied by the argument-aware filter.
        let value = std::thread::spawn(|| 42u32).join().expect("ordinary thread creation remains allowed");
        assert_eq!(value, 42);
    }
}
