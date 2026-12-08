//! Filesystem primitives with one contract on each supported desktop platform.
//!
//! Workspace code opens entries relative to directory handles, compares file
//! identities and keeps private storage readable only by the current user.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::*;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

/// Create a link for tests. Windows falls back to a junction for folders and
/// missing targets, and returns `false` when file symbolic links need
/// Developer Mode.
#[cfg(test)]
pub(crate) fn test_symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        const PRIVILEGE_NOT_HELD: i32 = 1314;
        let created = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match created {
            Ok(()) => true,
            Err(error)
                if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD)
                    && (target.is_dir() || !target.exists()) =>
            {
                let status = std::process::Command::new("cmd")
                    .arg("/c")
                    .arg("mklink")
                    .arg("/J")
                    .arg(link.to_string_lossy().replace('/', r"\"))
                    .arg(target.to_string_lossy().replace('/', r"\"))
                    .stdout(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(status.success());
                true
            }
            Err(error) if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => false,
            Err(error) => panic!("{error}"),
        }
    }
}

/// Restrict a test file to the current user.
#[cfg(test)]
pub(crate) fn test_private(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[cfg(windows)]
    windows::set_private(path).unwrap();
}

/// Mark a test script executable where the platform uses permission bits.
#[cfg(test)]
pub(crate) fn test_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    let _ = path;
}
