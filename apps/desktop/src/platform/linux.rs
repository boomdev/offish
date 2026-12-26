#[cfg(test)]
use std::process::{Command, Stdio};
use std::{
    ffi::CString,
    fs::{self, DirBuilder, File, Metadata, OpenOptions},
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

pub(crate) use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

pub(crate) type Stat = Metadata;

pub(crate) fn stat(file: &File) -> io::Result<Stat> {
    file.metadata()
}

pub(crate) fn stat_path(path: &Path) -> io::Result<Stat> {
    fs::metadata(path)
}

pub(crate) fn lstat_path(path: &Path) -> io::Result<Stat> {
    fs::symlink_metadata(path)
}

/// A path that reopens children through the handle, even after a rename.
pub(crate) fn descriptor(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub(crate) fn real_path(file: &File) -> io::Result<PathBuf> {
    fs::read_link(descriptor(file))
}

pub(crate) fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize()
}

/// Names the kernel accepts beyond the shared `/` and NUL checks.
pub(crate) fn invalid_name(_name: &str) -> bool {
    false
}

pub(crate) fn open_with(
    options: &mut OpenOptions,
    path: &Path,
    directory: bool,
    nonblock: bool,
) -> io::Result<File> {
    let mut flags = libc::O_NOFOLLOW;
    if nonblock {
        flags |= libc::O_NONBLOCK;
    }
    if directory {
        flags |= libc::O_DIRECTORY;
    }
    options.custom_flags(flags).open(path)
}

pub(crate) fn open_nofollow(path: &Path, directory: bool) -> io::Result<File> {
    open_with(OpenOptions::new().read(true), path, directory, true)
}

pub(crate) fn create_private_dir(path: &Path, recursive: bool) -> io::Result<()> {
    DirBuilder::new()
        .recursive(recursive)
        .mode(0o700)
        .create(path)
}

/// Owned by the current user, with no group or other permissions.
pub(crate) fn private(file: &File) -> io::Result<bool> {
    let metadata = file.metadata()?;
    Ok(metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0)
}

pub(crate) fn private_path(path: &Path) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0)
}

/// The lock belongs to the open file description and ends when it closes.
pub(crate) struct Lock(());

pub(crate) fn lock(file: &File) -> io::Result<Lock> {
    file.lock()?;
    Ok(Lock(()))
}

pub(crate) fn try_lock(file: &File) -> io::Result<Lock> {
    file.try_lock().map_err(io::Error::from)?;
    Ok(Lock(()))
}

/// Exclusive record lock on `file`. A forked child inherits the descriptor but
/// not this lock, so closing it here releases the lock even if that child has
/// not exec'd yet. `flock` would stay held by the child until then.
pub(crate) fn try_process_lock(file: &File) -> io::Result<Lock> {
    let mut record = libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &mut record) } == -1 {
        let error = io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, error));
        }
        return Err(error);
    }
    Ok(Lock(()))
}

pub(crate) fn rename_noreplace(
    source: &File,
    old: &Path,
    destination: &File,
    new: &Path,
) -> io::Result<()> {
    let old = CString::new(old.as_os_str().as_encoded_bytes())?;
    let new = CString::new(new.as_os_str().as_encoded_bytes())?;
    // The kernel checks for an existing destination as part of the rename.
    if unsafe {
        libc::renameat2(
            source.as_raw_fd(),
            old.as_ptr(),
            destination.as_raw_fd(),
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A rename can replace the target whatever its permission bits are.
pub(crate) fn check_replaceable(_metadata: &Stat) -> io::Result<()> {
    Ok(())
}

pub(crate) fn crosses_devices(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EXDEV)
}

pub(crate) fn sync_dir(directory: &File) -> io::Result<()> {
    directory.sync_all()
}

pub(crate) fn sync_dir_path(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Flush a file that was opened for reading.
pub(crate) fn sync_read_only(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// Run the namespace operations the Codex, Cursor, and converter sandboxes use.
/// A missing executable and a denied namespace stay distinct, and stderr is kept.
#[cfg(test)]
pub(crate) fn bubblewrap_preflight() -> io::Result<()> {
    let bwrap = Path::new("/usr/bin/bwrap");
    if !bwrap.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "bubblewrap is not installed at /usr/bin/bwrap.",
        ));
    }
    let scratch = std::env::temp_dir().join(format!(
        "offish-bwrap-preflight-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir(&scratch)?;
    let result = (|| {
        namespace_probe(bwrap, &scratch, false)?;
        namespace_probe(bwrap, &scratch, true)
    })();
    let _ = fs::remove_dir_all(&scratch);
    result
}

#[cfg(test)]
fn namespace_probe(bwrap: &Path, scratch: &Path, share_net: bool) -> io::Result<()> {
    let true_bin = ["/usr/bin/true", "/bin/true"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .ok_or_else(|| io::Error::other("The bubblewrap preflight could not find true."))?;
    let mut command = Command::new(bwrap);
    command.arg("--unshare-all");
    if share_net {
        command.arg("--share-net");
    }
    command.args([
        "--die-with-parent",
        "--new-session",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--bind",
    ]);
    command.arg(scratch).arg("/tmp/offish");
    for path in ["/usr", "/bin", "/lib", "/lib64"] {
        if Path::new(path).is_dir() {
            command.args(["--ro-bind", path, path]);
        }
    }
    command.args(["--remount-ro", "/", "--", true_bin]);
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    let lower = stderr.to_ascii_lowercase();
    let reason = if lower.contains("permission")
        || lower.contains("namespace")
        || lower.contains("not permitted")
    {
        "denied a namespace operation"
    } else {
        "could not run"
    };
    let network = if share_net {
        "with a shared network namespace"
    } else {
        "without a network namespace"
    };
    Err(io::Error::other(format!(
        "bubblewrap {reason} {network}: {stderr}"
    )))
}

/// Common namespace and lifecycle policy. Connectors add only their required
/// runtime mounts and explicitly opt into networking when the protocol needs it.
pub(crate) fn provider_command(network: bool) -> std::process::Command {
    let mut command = private_namespace(network);
    command.args(["--proc", "/proc"]);
    command
}

/// Work on a private staging tree without /proc or nested user namespaces.
pub(crate) fn workspace_command(network: bool) -> std::process::Command {
    let mut command = private_namespace(network);
    command.args(["--unshare-user", "--disable-userns"]);
    command
}

fn private_namespace(network: bool) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/bwrap");
    command.env_clear().current_dir("/").args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    if network {
        command.arg("--share-net");
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bubblewrap_preflight_reports_namespace_failures() {
        bubblewrap_preflight().unwrap();
    }
}
