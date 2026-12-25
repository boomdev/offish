//! AppContainer access policy for a private native workspace view.
//!
//! The container receives only the rights required for the current turn.
//! Ask grants read and execute. Edit also lowers the integrity label so the
//! worker can write the private copy. Originals, the host profile and other
//! turns stay outside that grant.

#[cfg(test)]
use super::MetadataExt;
use super::sandbox::{self};
use super::{Sid, Stat, lstat_path};
#[cfg(test)]
use std::fs;
use std::{
    io,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::GENERIC_READ,
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
};

const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
const FILE_READ: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | GENERIC_READ;

/// Access granted to one AppContainer for the private view.
pub struct ViewGuard {
    path: PathBuf,
    writable: bool,
}

impl ViewGuard {
    pub fn apply(path: &Path, sid: &Sid, writable: bool) -> io::Result<Self> {
        refuse_escape(path)?;
        let rights = if writable { FILE_ALL_ACCESS } else { FILE_READ };
        sandbox::grant(path, sid, rights)?;
        if writable {
            sandbox::set_label(path, true)?;
        }
        Ok(Self {
            path: path.to_owned(),
            writable,
        })
    }
}

impl Drop for ViewGuard {
    fn drop(&mut self) {
        let _ = sandbox::set_access(&self.path, &[], true);
        if self.writable {
            let _ = sandbox::set_label(&self.path, false);
        }
    }
}

/// Reject junctions, other reparse points and extra streams in a settled tree.
pub fn refuse_escape(path: &Path) -> io::Result<()> {
    let metadata = lstat_path(path)?;
    if metadata.is_symlink() || is_reparse(&metadata) {
        return Err(io::Error::other(
            "The private workspace contains a link or reparse point.",
        ));
    }
    if metadata.is_file() && extra_streams(path)? {
        return Err(io::Error::other(
            "The private workspace contains an alternate data stream.",
        ));
    }
    Ok(())
}

pub fn is_reparse(metadata: &Stat) -> bool {
    metadata.attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}

pub fn extra_streams(path: &Path) -> io::Result<bool> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{ERROR_HANDLE_EOF, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            FindClose, FindFirstStreamW, FindNextStreamW, WIN32_FIND_STREAM_DATA,
        },
    };
    let wide: Vec<u16> = super::extended(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut data = WIN32_FIND_STREAM_DATA {
        StreamSize: 0,
        cStreamName: [0; 296],
    };
    let handle = unsafe { FindFirstStreamW(wide.as_ptr(), 0, (&raw mut data).cast(), 0) };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
            Ok(false)
        } else {
            Err(error)
        };
    }
    let mut extra = false;
    loop {
        let name = String::from_utf16_lossy(
            &data
                .cStreamName
                .iter()
                .copied()
                .take_while(|unit| *unit != 0)
                .collect::<Vec<_>>(),
        );
        if name != "::$DATA" {
            extra = true;
            break;
        }
        if unsafe { FindNextStreamW(handle, (&raw mut data).cast()) } == 0 {
            break;
        }
    }
    unsafe { FindClose(handle) };
    Ok(extra)
}

/// True when `path` is the same volume as `other`.
#[cfg(test)]
pub fn same_volume(left: &Path, right: &Path) -> io::Result<bool> {
    Ok(lstat_path(left)?.dev() == lstat_path(right)?.dev())
}

#[cfg(test)]
pub fn write_canary(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}
