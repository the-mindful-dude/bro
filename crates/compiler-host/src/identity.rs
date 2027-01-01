//! Explicit Linux execution identities for supervised compiler providers.
//!
//! Identity changes happen in the child pre-exec hook, before provider code is
//! executed. The policy never permits UID 0 or GID 0.

use compiler_engine::CompilerHostError;

/// Unprivileged UID/GID selected by the host for a provider process tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderExecutionIdentity {
    pub uid: u32,
    pub gid: u32,
    /// Remove inherited supplementary groups before changing the primary IDs.
    /// This requires the supervisor to have CAP_SETGID (normally root).
    pub clear_supplementary_groups: bool,
}

impl ProviderExecutionIdentity {
    pub fn new(uid: u32, gid: u32) -> Self {
        Self { uid, gid, clear_supplementary_groups: true }
    }

    /// Retain the caller's supplementary groups. This is usable by an
    /// unprivileged host only when the requested UID/GID already match it.
    pub fn retain_supplementary_groups(mut self) -> Self {
        self.clear_supplementary_groups = false;
        self
    }

    pub(crate) fn validate(&self) -> Result<(), CompilerHostError> {
        if self.uid == 0 || self.gid == 0 {
            return Err(CompilerHostError::new(
                "BCEP_IDENTITY_INVALID",
                "provider execution must not use root UID or GID",
            ));
        }
        #[cfg(target_os = "linux")]
        {
            let effective_uid = unsafe { libc::geteuid() };
            let effective_gid = unsafe { libc::getegid() };
            let privileged = effective_uid == 0;
            let same_identity = effective_uid == self.uid && effective_gid == self.gid;
            if !privileged && (!same_identity || self.clear_supplementary_groups) {
                return Err(CompilerHostError::new(
                    "BCEP_IDENTITY_PRIVILEGE_REQUIRED",
                    "changing provider identity or clearing supplementary groups requires a privileged supervisor; an unprivileged supervisor may only retain its existing identity",
                ));
            }
        }
        #[cfg(not(target_os = "linux"))]
        return Err(CompilerHostError::new(
            "BCEP_IDENTITY_UNSUPPORTED",
            "provider identity isolation is currently supported only on Linux",
        ));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        if self.clear_supplementary_groups {
            // SAFETY: null with a zero count requests an empty supplementary
            // group list, and requires CAP_SETGID.
            if unsafe { libc::setgroups(0, std::ptr::null()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        // SAFETY: IDs were validated in the parent and are scalar syscall args.
        if unsafe { libc::setgid(self.gid) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: IDs were validated in the parent and are scalar syscall args.
        if unsafe { libc::setuid(self.uid) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        let _ = self;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "provider identity isolation is currently supported only on Linux",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn rejects_root_execution_identity() {
        assert_eq!(
            ProviderExecutionIdentity::new(0, 1000).validate().unwrap_err().code,
            "BCEP_IDENTITY_INVALID"
        );
        assert_eq!(
            ProviderExecutionIdentity::new(1000, 0).validate().unwrap_err().code,
            "BCEP_IDENTITY_INVALID"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unprivileged_supervisor_can_retain_and_apply_its_existing_identity() {
        use std::os::unix::process::CommandExt;
        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        if uid == 0 || gid == 0 {
            return;
        }
        let identity = ProviderExecutionIdentity::new(uid, gid).retain_supplementary_groups();
        identity.validate().unwrap();
        let mut command = Command::new("/usr/bin/id");
        command.arg("-u").stdout(Stdio::piped()).stderr(Stdio::piped());
        // SAFETY: the hook applies the already-current unprivileged IDs.
        unsafe { command.pre_exec(move || identity.apply_in_child()); }
        let output = command.output().expect("launch identity-retaining child");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), uid.to_string());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn child_runs_with_requested_unprivileged_identity() {
        use std::os::unix::process::CommandExt;
        if unsafe { libc::geteuid() } != 0 {
            return;
        }
        let identity = ProviderExecutionIdentity::new(65534, 65534);
        identity.validate().unwrap();
        let mut command = Command::new("/usr/bin/id");
        command.arg("-u").stdout(Stdio::piped()).stderr(Stdio::piped());
        // SAFETY: the hook performs only async-signal-safe setgroups/setgid/setuid calls.
        unsafe { command.pre_exec(move || identity.apply_in_child()); }
        let output = command.output().expect("launch identity-isolated child");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "65534");
    }
}
