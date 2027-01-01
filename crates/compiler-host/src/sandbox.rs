//! Linux Landlock filesystem confinement for supervised compiler providers.
//!
//! The policy grants read/execute access only to an explicit runtime allowlist
//! and full filesystem access only beneath a dedicated provider workspace. It
//! does not isolate networking, credentials, mounts, or kernel attack surface.

use compiler_engine::CompilerHostError;
use std::{fs, path::{Path, PathBuf}};
#[cfg(target_os = "linux")]
use std::{ffi::CString, os::unix::ffi::OsStrExt};
#[cfg(target_os = "linux")]
const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
#[cfg(target_os = "linux")]
const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
#[cfg(target_os = "linux")]
const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
#[cfg(target_os = "linux")]
const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
#[cfg(target_os = "linux")]
use std::{fs::{File, OpenOptions}, os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt}};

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
    Landlock { workspace: PathBuf, read_only_paths: Vec<PathBuf> },
    /// Landlock confinement backed by a host-provisioned, dedicated tmpfs mount.
    /// The mount must have noexec,nosuid,nodev and bounded size/inode ceilings.
    LandlockTmpfs {
        workspace: PathBuf,
        read_only_paths: Vec<PathBuf>,
        max_bytes: u64,
        max_files: u64,
    },
}

impl ProviderIsolationPolicy {
    pub fn landlock(workspace: impl Into<PathBuf>) -> Self {
        let read_only_paths = [
            "/usr", "/bin", "/sbin", "/lib", "/lib64",
            "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d",
            "/etc/nsswitch.conf", "/etc/passwd", "/etc/group", "/etc/hosts",
            "/etc/resolv.conf", "/etc/ssl/certs",
            "/dev/null", "/dev/urandom", "/dev/random",
        ]
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect();
        Self::Landlock { workspace: workspace.into(), read_only_paths }
    }

    /// Requires a dedicated host-mounted tmpfs workspace with hard byte and
    /// inode ceilings. The host must provision the mount before provider startup.
    pub fn landlock_tmpfs(
        workspace: impl Into<PathBuf>,
        max_bytes: u64,
        max_files: u64,
    ) -> Self {
        let workspace = workspace.into();
        let read_only_paths = match Self::landlock(workspace.clone()) {
            Self::Landlock { read_only_paths, .. } => read_only_paths,
            _ => Vec::new(),
        };
        Self::LandlockTmpfs { workspace, read_only_paths, max_bytes, max_files }
    }

    /// Adds a host-selected read-only path to the provider's runtime allowlist.
    /// Directory paths also permit executing files beneath that directory.
    pub fn allow_read_only_path(mut self, path: impl Into<PathBuf>) -> Self {
        match &mut self {
            Self::Landlock { read_only_paths, .. }
            | Self::LandlockTmpfs { read_only_paths, .. } => read_only_paths.push(path.into()),
            Self::Disabled => {}
        }
        self
    }
}

/// Parent-side resources retained until the child has installed its Landlock
/// ruleset. File descriptors are opened before fork and used only in pre_exec.
pub(crate) struct PreparedIsolation {
    workspace: PathBuf,
    #[cfg(target_os = "linux")]
    workspace_dir: File,
    #[cfg(target_os = "linux")]
    read_only: Vec<ReadOnlyHandle>,
    #[cfg(target_os = "linux")]
    handled_access_fs: u64,
}

#[cfg(target_os = "linux")]
struct ReadOnlyHandle {
    file: File,
    allowed_access: u64,
}

#[derive(Clone, Copy)]
struct ChildReadOnlyHandle {
    fd: i32,
    allowed_access: u64,
}

#[derive(Clone)]
pub(crate) struct ChildIsolation {
    #[cfg(target_os = "linux")]
    workspace_fd: i32,
    #[cfg(target_os = "linux")]
    read_only: Vec<ChildReadOnlyHandle>,
    #[cfg(target_os = "linux")]
    handled_access_fs: u64,
}

impl PreparedIsolation {
    pub(crate) fn child_policy(&self) -> ChildIsolation {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            ChildIsolation {
                workspace_fd: self.workspace_dir.as_raw_fd(),
                read_only: self.read_only.iter().map(|entry| ChildReadOnlyHandle {
                    fd: entry.file.as_raw_fd(),
                    allowed_access: entry.allowed_access,
                }).collect(),
                handled_access_fs: self.handled_access_fs,
            }
        }
        #[cfg(not(target_os = "linux"))]
        { ChildIsolation {} }
    }

    pub(crate) fn prepare(
        policy: &ProviderIsolationPolicy,
        executable: &Path,
        expected_uid: Option<u32>,
    ) -> Result<Option<Self>, CompilerHostError> {
        match policy {
            ProviderIsolationPolicy::Disabled => Ok(None),
            ProviderIsolationPolicy::Landlock { workspace, read_only_paths } => {
                Self::prepare_landlock(workspace, read_only_paths, executable, expected_uid, None).map(Some)
            }
            ProviderIsolationPolicy::LandlockTmpfs { workspace, read_only_paths, max_bytes, max_files } => {
                Self::prepare_landlock(
                    workspace,
                    read_only_paths,
                    executable,
                    expected_uid,
                    Some((*max_bytes, *max_files)),
                ).map(Some)
            }
        }
    }

    pub(crate) fn workspace(&self) -> &Path {
        &self.workspace
    }

    #[cfg(target_os = "linux")]
    fn prepare_landlock(
        workspace: &Path,
        read_only_paths: &[PathBuf],
        executable: &Path,
        expected_uid: Option<u32>,
        tmpfs_limits: Option<(u64, u64)>,
    ) -> Result<Self, CompilerHostError> {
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

        if let Some((max_bytes, max_files)) = tmpfs_limits {
            if max_bytes == 0 || max_files == 0 {
                return Err(CompilerHostError::new(
                    "BCEP_SANDBOX_WORKSPACE_LIMIT_INVALID",
                    "tmpfs workspace byte and file-count limits must be greater than zero",
                ));
            }
        } else {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700).create(workspace).map_err(|error| {
                CompilerHostError::new(
                    "BCEP_SANDBOX_WORKSPACE_FAILED",
                    format!("cannot create provider workspace '{}': {error}", workspace.display()),
                )
            })?;
        }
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
        if !metadata.is_dir() || metadata.uid() != expected_uid.unwrap_or_else(|| unsafe { libc::geteuid() }) {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_INVALID",
                "provider workspace must be owned by the configured provider execution UID",
            ));
        }
        let workspace_mode = metadata.permissions().mode();
        if workspace_mode & 0o077 != 0 || workspace_mode & 0o700 != 0o700 {
            return Err(CompilerHostError::new(
                "BCEP_SANDBOX_WORKSPACE_INVALID",
                "provider workspace must grant owner read/write/execute and no group/other permissions (0700 or stricter)",
            ));
        }
        if let Some((max_bytes, max_files)) = tmpfs_limits {
            validate_tmpfs_workspace(&workspace, max_bytes, max_files)?;
        }

        let workspace_dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(&workspace)
            .map_err(|error| {
                CompilerHostError::new("BCEP_SANDBOX_PREPARE_FAILED", error.to_string())
            })?;

        let mut paths = read_only_paths.to_vec();
        let executable_parent = if executable.is_absolute() {
            executable.parent().map(Path::to_path_buf)
        } else if executable.components().count() > 1 {
            std::env::current_dir().ok().and_then(|cwd| cwd.join(executable).parent().map(Path::to_path_buf))
        } else {
            None
        };
        if let Some(parent) = executable_parent {
            paths.push(parent);
        }

        let mut read_only = Vec::new();
        let mut canonical_paths = std::collections::BTreeSet::new();
        for path in paths {
            let canonical = fs::canonicalize(&path).map_err(|error| {
                CompilerHostError::new(
                    "BCEP_SANDBOX_READ_PATH_INVALID",
                    format!("cannot resolve read-only provider path '{}': {error}", path.display()),
                )
            })?;
            if canonical == Path::new("/") {
                return Err(CompilerHostError::new(
                    "BCEP_SANDBOX_READ_PATH_INVALID",
                    "filesystem root cannot be added to the provider read allowlist",
                ));
            }
            if !canonical_paths.insert(canonical.clone()) {
                continue;
            }
            let metadata = fs::metadata(&canonical).map_err(|error| {
                CompilerHostError::new("BCEP_SANDBOX_READ_PATH_INVALID", error.to_string())
            })?;
            let allowed_access = if metadata.is_dir() {
                LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
            } else if canonical == Path::new("/dev/null") {
                LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE
            } else {
                LANDLOCK_ACCESS_FS_READ_FILE
            };
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                .open(&canonical)
                .map_err(|error| CompilerHostError::new("BCEP_SANDBOX_PREPARE_FAILED", error.to_string()))?;
            read_only.push(ReadOnlyHandle { file, allowed_access });
        }

        // Landlock ABI 1 defines rights through MAKE_SYM. ABI 2 adds REFER,
        // ABI 3 adds TRUNCATE, and ABI 5 adds IOCTL_DEV.
        let mut handled_access_fs = (1u64 << 13) - 1;
        if abi >= 2 { handled_access_fs |= 1u64 << 13; }
        if abi >= 3 { handled_access_fs |= 1u64 << 14; }
        if abi >= 5 { handled_access_fs |= 1u64 << 15; }

        Ok(Self { workspace, workspace_dir, read_only, handled_access_fs })
    }

    #[cfg(not(target_os = "linux"))]
    fn prepare_landlock(
        _workspace: &Path,
        _read_only_paths: &[PathBuf],
        _executable: &Path,
        _expected_uid: Option<u32>,
        _tmpfs_limits: Option<(u64, u64)>,
    ) -> Result<Self, CompilerHostError> {
        Err(CompilerHostError::new(
            "BCEP_SANDBOX_UNSUPPORTED",
            "the selected Landlock filesystem policy is currently supported only on Linux",
        ))
    }

}

impl ChildIsolation {
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_in_child(&self) -> std::io::Result<()> {
        use std::mem::size_of;

        const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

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
            for entry in &self.read_only {
                let rule = PathBeneathAttr {
                    allowed_access: entry.allowed_access,
                    parent_fd: entry.fd,
                };
                // SAFETY: each fd is an open O_PATH descriptor and rule is initialized.
                if unsafe {
                    libc::syscall(
                        445,
                        ruleset_fd,
                        LANDLOCK_RULE_PATH_BENEATH,
                        &rule as *const PathBeneathAttr,
                        0u32,
                    )
                } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }

            let workspace_rule = PathBeneathAttr {
                allowed_access: self.handled_access_fs,
                parent_fd: self.workspace_fd,
            };
            // SAFETY: workspace_fd is an open O_PATH directory descriptor.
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


#[cfg(target_os = "linux")]
fn validate_tmpfs_workspace(
    workspace: &Path,
    max_bytes: u64,
    max_files: u64,
) -> Result<(), CompilerHostError> {
    const TMPFS_MAGIC: u64 = 0x0102_1994;
    let mountinfo = fs::read("/proc/self/mountinfo").map_err(|error| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", format!("cannot read mount table: {error}"))
    })?;
    let workspace_bytes = workspace.as_os_str().as_bytes();
    let mut dedicated_mount = false;

    for line in mountinfo.split(|byte| *byte == b'\n') {
        let Some(separator) = line.windows(3).position(|window| window == b" - ") else { continue; };
        let left = line[..separator].split(|byte| byte.is_ascii_whitespace()).collect::<Vec<_>>();
        let right = line[separator + 3..].split(|byte| byte.is_ascii_whitespace()).collect::<Vec<_>>();
        if left.len() < 6 || right.is_empty() { continue; }
        let root = decode_mountinfo_field(left[3]);
        let mountpoint = decode_mountinfo_field(left[4]);
        let options = left[5].split(|byte| *byte == b',').collect::<Vec<_>>();
        let has_option = |wanted: &[u8]| options.contains(&wanted);
        if mountpoint.as_slice() == workspace_bytes
            && root.as_slice() == b"/"
            && right[0] == b"tmpfs"
            && has_option(b"rw")
            && has_option(b"nosuid")
            && has_option(b"nodev")
            && has_option(b"noexec")
        {
            dedicated_mount = true;
            break;
        }
    }
    if !dedicated_mount {
        return Err(CompilerHostError::new(
            "BCEP_SANDBOX_TMPFS_REQUIRED",
            "bounded workspace must be the root of a dedicated tmpfs mount with rw,nosuid,nodev,noexec options",
        ));
    }

    let path = CString::new(workspace_bytes).map_err(|_| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", "workspace path contains a NUL byte")
    })?;
    let mut stats = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: path is NUL-terminated and stats points to writable statfs storage.
    if unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(CompilerHostError::new(
            "BCEP_SANDBOX_TMPFS_PROBE_FAILED",
            format!("cannot inspect workspace filesystem: {}", std::io::Error::last_os_error()),
        ));
    }
    // SAFETY: statfs initialized the output structure on success.
    let stats = unsafe { stats.assume_init() };
    if stats.f_type as u64 != TMPFS_MAGIC {
        return Err(CompilerHostError::new("BCEP_SANDBOX_TMPFS_REQUIRED", "bounded workspace is not backed by tmpfs"));
    }
    let block_count = u64::try_from(stats.f_blocks).map_err(|_| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", "tmpfs reported a negative block count")
    })?;
    let block_size = u64::try_from(stats.f_bsize).map_err(|_| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", "tmpfs reported an invalid block size")
    })?;
    let total_bytes = block_count.checked_mul(block_size).ok_or_else(|| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", "tmpfs capacity overflow")
    })?;
    let total_files = u64::try_from(stats.f_files).map_err(|_| {
        CompilerHostError::new("BCEP_SANDBOX_TMPFS_PROBE_FAILED", "tmpfs reported an invalid inode ceiling")
    })?;
    if total_bytes == 0 || total_bytes > max_bytes || total_files == 0 || total_files > max_files {
        return Err(CompilerHostError::new(
            "BCEP_SANDBOX_TMPFS_LIMIT_EXCEEDED",
            format!("tmpfs limits exceed requested ceilings (filesystem: {total_bytes} bytes, {total_files} inodes; requested maximum: {max_bytes} bytes, {max_files} files)"),
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn decode_mountinfo_field(field: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(field.len());
    let mut index = 0;
    while index < field.len() {
        if field[index] == b'\\'
            && index + 3 < field.len()
            && field[index + 1..index + 4].iter().all(|byte| (b'0'..=b'7').contains(byte))
        {
            decoded.push((field[index + 1] - b'0') * 64 + (field[index + 2] - b'0') * 8 + (field[index + 3] - b'0'));
            index += 4;
        } else {
            decoded.push(field[index]);
            index += 1;
        }
    }
    decoded
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{process::Stdio, time::Duration};
    use tokio::process::Command;

    #[test]
    fn tmpfs_workspace_policy_rejects_zero_ceilings() {
        let policy = ProviderIsolationPolicy::LandlockTmpfs {
            workspace: std::env::temp_dir().join("bro-tmpfs-invalid"),
            read_only_paths: Vec::new(),
            max_bytes: 0,
            max_files: 100,
        };
        let error = match PreparedIsolation::prepare(&policy, Path::new("/bin/sh"), None) {
            Err(error) => error,
            Ok(_) => panic!("zero tmpfs limits must be rejected"),
        };
        assert_eq!(error.code, "BCEP_SANDBOX_WORKSPACE_LIMIT_INVALID");
    }

    #[test]
    fn tmpfs_workspace_policy_rejects_regular_directories() {
        let root = std::env::temp_dir().join(format!(
            "bro-tmpfs-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let error = validate_tmpfs_workspace(&root, 1024 * 1024, 1024).unwrap_err();
        assert_eq!(error.code, "BCEP_SANDBOX_TMPFS_REQUIRED");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mountinfo_escape_decoder_handles_spaces_and_backslashes() {
        assert_eq!(decode_mountinfo_field(b"/tmp/provider\\040work"), b"/tmp/provider work");
        assert_eq!(decode_mountinfo_field(b"/tmp/provider\\134work"), b"/tmp/provider\\work");
    }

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
        let secret = root.join("secret.txt");
        fs::create_dir_all(&root).unwrap();
        fs::write(&secret, "host-secret").unwrap();
        let prepared = PreparedIsolation::prepare(
            &ProviderIsolationPolicy::landlock(&workspace),
            Path::new("/bin/sh"),
            None,
        )
        .expect("Landlock must be available on the Linux CI kernel")
        .expect("enabled isolation must be prepared");

        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", r#"printf allowed > "$WORKSPACE/inside.txt"; /usr/bin/cat /etc/passwd >/dev/null 2>&1 || exit 25; if /usr/bin/cat "$SECRET" >/dev/null 2>&1; then exit 24; fi; if printf denied > "$DENIED"; then exit 23; fi; test -s "$WORKSPACE/inside.txt""#])
            .env_clear()
            .env("WORKSPACE", &workspace)
            .env("DENIED", &denied)
            .env("SECRET", &secret)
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
