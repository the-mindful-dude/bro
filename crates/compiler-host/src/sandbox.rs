//! Linux Landlock filesystem confinement for supervised compiler providers.
//!
//! The policy grants read/execute access to the host filesystem and full
//! filesystem access only beneath a dedicated provider workspace. It does not
//! isolate networking, credentials, mounts, or kernel attack surface.

use compiler_engine::CompilerHostError;
use std::{fs, path::{Path, PathBuf}};
#[cfg(target_os = "linux")]
use std::{fs::{File, OpenOptions}, os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}};

/// Filesystem isolation selected by the host for an external provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ProviderIsolationPolicy {
    /// Preserve the operating system's ordinary filesystem permissions.
    #[default]
    Disabled,
    /// Apply Linux Landlock and make only this dedicated directory writable.
    ///
    /// The directory is created if absent and canonicalized before launch.
    /// The provider's working directory, HOME, and temporary directory point
    /// into this workspace.
    Landlock { workspace: PathBuf },
}

impl ProviderIsolationPolicy {
    pub fn landlock(workspace: impl Into<PathBuf>) -> Self {
        Self::Landlock { workspace: workspace.into() }
    }
}

/// Parent-side resources retained until the child has installed its Landlock
/// ruleset. File descriptors are opened before fork and used only in pre_exec.
pub(crate) struct PreparedIsolation {
    workspace: PathBuf,
    #[cfg(target_os = "linux")]
    root: File,
    #[cfg(target_os = "linux")]
    workspace_dir: File,
    #[cfg(target_os = "linux")]
    handled_access_fs: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct ChildIsolation {
    #[cfg(target_os = "linux")]
    root_fd: i32,
    #[cfg(target_os = "linux")]
    workspace_fd: i32,
    #[cfg(target_os = "linux")]
    handled_access_fs: u64,
}

impl PreparedIsolation {
    pub(crate) fn child_policy(&self) -> ChildIsolation {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            ChildIsolation {
                root_fd: self.root.as_raw_fd(),
                workspace_fd: self.workspace_dir.as_raw_fd(),
                handled_access_fs: self.handled_access_fs,
            }
        }
        #[cfg(not(target_os = "linux"))]
        { ChildIsolation {} }
    }

    pub(crate) fn prepare(
        policy: &ProviderIsolationPolicy,
    ) -> Result<Option<Self>, CompilerHostError> {
        match policy {
            ProviderIsolationPolicy::Disabled => Ok(None),
            ProviderIsolationPolicy::Landlock { workspace } => {
                Self::prepare_landlock(workspace).map(Some)
            }
        }
    }

    pub(crate) fn workspace(&self) -> &Path {
        &self.workspace
    }

    #[cfg(target_os = "linux")]
    fn prepare_landlock(workspace: &Path) -> Result<Self, CompilerHostError> {
        let abi = landlock_abi_version().map_err(|error| {
            CompilerHostError::new(
                "BCEP_SANDBOX_UNAVAILABLE",
                format!("cannot query Linux Landlock support: {error}"),
            )
        })?;
        if abi < 1 {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_UNAVAILABLE",
                "Linux Landlock ABI v1 or newer is required by the selected isolation policy",
            ));
        }

        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(workspace).map_err(|error| {
            CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_FAILED",
                format!("cannot create provider workspace '{}': {error}", workspace.display()),
            )
        })?;
        let workspace = fs::canonicalize(workspace).map_err(|error| {
            CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_FAILED",
                format!("cannot canonicalize provider workspace: {error}"),
            )
        })?;
        if workspace == Path::new("/") {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_INVALID",
                "provider workspace cannot be the filesystem root",
            ));
        }
        let metadata = fs::metadata(&workspace).map_err(|error| {
            CompilerHostError::new("BCEP_SANDBOX_WORKSPACE_FAILED", error.to_string())
        })?;
        if !metadata.is_dir() || metadata.uid() != unsafe { libc::geteuid() } {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_INVALID",
                "provider workspace must be a directory owned by the host user",
            ));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_INVALID",
                "provider workspace must not grant group or other permissions",
            ));
        }

        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open("/")
            .map_err(|error| {
                CompilerHostError::new("BCEP_SANDBOX_PREPARE_FAILED", error.to_string())
            })?;
        let workspace_dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(&workspace)
            .map_err(|error| {
                CompilerHostError::new("BCEP_SANDBOX_PREPARE_FAILED", error.to_string())
            })?;

        // Landlock ABI 1 defines rights through MAKE_SYM. ABI 2 adds REFER,
        // ABI 3 adds TRUNCATE, and ABI 5 adds IOCTL_DEV.
        let mut handled_access_fs = (1u64 << 13) - 1;
        if abi >= 2 { handled_access_fs |= 1u64 << 13; }
        if abi >= 3 { handled_access_fs |= 1u64 << 14; }
        if abi >= 5 { handled_access_fs |= 1u64 << 15; }

        Ok(Self { workspace, root, workspace_dir, handled_access_fs })
    }

    #[cfg(not(target_os = "linux"))]
    fn prepare_landlock(_workspace: &Path) -> Result<Self, CompilerHostError> {
        Err(CompilerHostError::new(
            "BCEP_SANDBOX_UNSUPPORTED",
            "the selected Landlock filesystem policy is currently supported only on Linux",
        ))
    }

}

impl ChildIsolation {
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        use std::{mem::size_of, os::fd::AsRawFd};

        const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1;
        const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;
        const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
        const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
        const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;

        #[repr(C)]
        struct RulesetAttr { handled_access_fs: u64 }
        #[repr(C)]
        struct PathBeneathAttr { allowed_access: u64, parent_fd: i32 }

        let ruleset_attr = RulesetAttr { handled_access_fs: self.handled_access_fs };
        // SAFETY: the syscall receives a valid pointer and exact structure size.
        let ruleset_fd = unsafe {
            libc::syscall(
                444,
                &ruleset_attr as *const RulesetAttr,
                size_of::<RulesetAttr>(),
                0u32,
            ) as i32
        };
        if ruleset_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }

        let result = (|| {
            let root_rule = PathBeneathAttr {
                allowed_access: LANDLOCK_ACCESS_FS_EXECUTE
                    | LANDLOCK_ACCESS_FS_READ_FILE
                    | LANDLOCK_ACCESS_FS_READ_DIR,
                parent_fd: self.root_fd,
            };
            let workspace_rule = PathBeneathAttr {
                allowed_access: self.handled_access_fs,
                parent_fd: self.workspace_fd,
            };

            // SAFETY: both rules point to initialized ABI-compatible structures
            // and parent_fd values refer to open O_PATH directory descriptors.
            if unsafe {
                libc::syscall(
                    445,
                    ruleset_fd,
                    LANDLOCK_RULE_PATH_BENEATH,
                    &root_rule as *const PathBeneathAttr,
                    0u32,
                )
            } < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: same contract as the root rule above.
            if unsafe {
                libc::syscall(
                    445,
                    ruleset_fd,
                    LANDLOCK_RULE_PATH_BENEATH,
                    &workspace_rule as *const PathBeneathAttr,
                    0u32,
                )
            } < 0 {
                return Err(std::io::Error::last_os_error());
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

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Landlock is available only on Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
fn landlock_abi_version() -> std::io::Result<i32> {
    // LANDLOCK_CREATE_RULESET_VERSION is queried with a null ruleset pointer
    // and a zero size. Linux reserves syscall numbers 444-446 for Landlock.
    // SAFETY: the query form does not dereference the null pointer.
    let result = unsafe {
        libc::syscall(
            444,
            std::ptr::null::<u8>(),
            0usize,
            1u32,
        )
    };
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(result as i32)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{process::Stdio, time::Duration};
    use tokio::process::Command;

    #[tokio::test]
    async fn landlock_allows_workspace_writes_and_denies_host_filesystem_writes() {
        let root = std::env::temp_dir().join(format!(
            "bro-landlock-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let workspace = root.join("workspace");
        let denied = root.join("outside.txt");
        let prepared = PreparedIsolation::prepare(&ProviderIsolationPolicy::landlock(&workspace))
            .expect("Landlock must be available on the Linux CI kernel")
            .expect("enabled isolation must be prepared");

        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "printf allowed > "$WORKSPACE/inside.txt"; if printf denied > "$DENIED"; then exit 23; fi; test -s "$WORKSPACE/inside.txt""])
            .env_clear()
            .env("WORKSPACE", &workspace)
            .env("DENIED", &denied)
            .current_dir(&workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        crate::supervisor::configure_child_process_for_test(&mut command, &prepared)
            .expect("configure child confinement");

        let status = tokio::time::timeout(Duration::from_secs(5), command.status())
            .await
            .expect("sandboxed child must terminate")
            .expect("sandboxed child must start");
        assert!(status.success(), "workspace write should succeed and outside write should fail");
        assert_eq!(fs::read_to_string(workspace.join("inside.txt")).unwrap(), "allowed");
        assert!(!denied.exists(), "write outside the workspace must be denied");
        fs::remove_dir_all(root).unwrap();
    }
}
