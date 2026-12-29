//! Per-user secrets encrypted with DPAPI in a private directory.
//!
//! Windows Credential Manager limits a secret to 2,560 bytes, which is too
//! small for OAuth token sets, so each entry is a protected file instead.

use super::{private, wide};
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    System::Threading::GetCurrentProcessId,
    UI::Shell::ShellExecuteW,
    UI::WindowsAndMessaging::SW_SHOWNORMAL,
};

const LIMIT: u64 = 1024 * 1024;

fn entry_path(directory: &Path, entry: &str) -> io::Result<PathBuf> {
    // One filename component. Hyphens are required for `cursor-account`.
    if entry.is_empty()
        || !entry
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(io::Error::other("Invalid secret entry."));
    }
    Ok(directory.join(format!("{entry}.dpapi")))
}

fn entropy(entry: &str) -> Vec<u8> {
    format!("org.offish.desktop/{entry}").into_bytes()
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    }
}

fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(output.pbData.cast()) };
    bytes
}

fn protect(entry: &str, value: &[u8]) -> io::Result<Vec<u8>> {
    let salt = entropy(entry);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    if unsafe {
        CryptProtectData(
            &blob(value),
            std::ptr::null(),
            &blob(&salt),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(take(output))
}

fn unprotect(entry: &str, value: &[u8]) -> io::Result<Vec<u8>> {
    let salt = entropy(entry);
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    if unsafe {
        CryptUnprotectData(
            &blob(value),
            std::ptr::null_mut(),
            &blob(&salt),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(take(output))
}

/// The directory must already be private to the current user.
pub fn lookup(directory: &Path, entry: &str) -> io::Result<Option<Vec<u8>>> {
    let path = entry_path(directory, entry)?;
    let file = match super::open_nofollow(&path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !private(&file)? {
        return Err(io::Error::other("The secret file is not private."));
    }
    let mut bytes = Vec::new();
    (&file).take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("The secret file is too large."));
    }
    unprotect(entry, &bytes).map(Some)
}

pub fn store(directory: &Path, entry: &str, value: &[u8]) -> io::Result<()> {
    let path = entry_path(directory, entry)?;
    let protected = protect(entry, value)?;
    let staging = directory.join(format!(".{entry}.{}.pending", unsafe {
        GetCurrentProcessId()
    }));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&staging)?;
        file.write_all(&protected)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, &path)?;
        super::sync_dir_path(directory)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staging);
    }
    result
}

pub fn clear(directory: &Path, entry: &str) -> io::Result<()> {
    match fs::remove_file(entry_path(directory, entry)?) {
        Ok(()) => super::sync_dir_path(directory),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Open an `https` URL in the default browser.
pub fn open_browser(url: &str) -> io::Result<()> {
    if !url.starts_with("https://") {
        return Err(io::Error::other("Only https links open in the browser."));
    }
    open_system_url(url)
}

pub fn open_system_url(url: &str) -> io::Result<()> {
    let verb = wide(OsStr::new("open"));
    let target = wide(OsStr::new(url));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result as isize <= 32 {
        return Err(io::Error::other("Could not open the system browser."));
    }
    Ok(())
}

/// The curl bundled with Windows, never one found earlier on `PATH`.
pub fn system_curl() -> PathBuf {
    system_directory().join("curl.exe")
}

pub fn system_directory() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = [0u16; 260];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return PathBuf::from(r"C:\Windows\System32");
    }
    PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_account_round_trip() {
        let directory =
            std::env::temp_dir().join(format!("offish-cursor-secret-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        crate::platform::create_private_dir(&directory, true).unwrap();
        store(&directory, "cursor-account", b"token").unwrap();
        assert_eq!(
            lookup(&directory, "cursor-account").unwrap().as_deref(),
            Some(b"token".as_slice())
        );
        clear(&directory, "cursor-account").unwrap();
        assert_eq!(lookup(&directory, "cursor-account").unwrap(), None);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn entry_rejects_a_path() {
        assert!(entry_path(Path::new("secrets"), "cursor/account").is_err());
        assert!(entry_path(Path::new("secrets"), r"cursor\account").is_err());
        assert!(entry_path(Path::new("secrets"), "..").is_err());
    }
}
