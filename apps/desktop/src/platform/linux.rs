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
