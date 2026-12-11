//! Windows handles, security descriptors and named objects.

pub(crate) mod metadata;
pub mod process;
pub(crate) mod sandbox;
pub mod secret;

pub(crate) use metadata::preserve_metadata;

use std::{
    ffi::{OsStr, OsString, c_void},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt as _,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{OnceLock, mpsc},
    thread,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_DIRECTORY, ERROR_STOPPED_ON_SYMLINK,
        GENERIC_WRITE, HANDLE, LocalFree, RtlNtStatusToDosError, WAIT_ABANDONED, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    Security::{
        ACE_HEADER, ACL,
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            ConvertStringSidToSidW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid,
        GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
        WinLocalSystemSid,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
        FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo, FileBasicInfo, FlushFileBuffers,
        GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
        READ_CONTROL, SYNCHRONIZE, VOLUME_NAME_DOS,
    },
    System::{
        IO::IO_STATUS_BLOCK,
        Threading::{
            CreateMutexW, GetCurrentProcess, INFINITE, OpenProcessToken, ReleaseMutex,
            WaitForSingleObject,
        },
    },
};

const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;
const INHERIT_ONLY_ACE: u8 = 0x08;
const NAME_SURROGATE: u32 = 0x2000_0000;
/// 100 ns intervals between 1601-01-01 and 1970-01-01.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// Unix-style permission bits have no effect on Windows. Offish derives
/// privacy from inherited ACLs or from `create_private_dir`.
pub(crate) trait DirBuilderExt {
    fn mode(&mut self, mode: u32) -> &mut Self;
}

impl DirBuilderExt for std::fs::DirBuilder {
    fn mode(&mut self, _mode: u32) -> &mut Self {
        self
    }
}

pub(crate) trait OpenOptionsExt {
    fn mode(&mut self, mode: u32) -> &mut Self;
}

impl OpenOptionsExt for OpenOptions {
    fn mode(&mut self, _mode: u32) -> &mut Self {
        self
    }
}

/// Identity and change stamps read from an open handle.
#[derive(Clone, Debug)]
pub struct Stat {
    volume: u64,
    index: u64,
    links: u64,
    size: u64,
    attributes: u32,
    tag: u32,
    write: i64,
    change: i64,
}

pub(crate) trait MetadataExt {
    fn dev(&self) -> u64;
    fn ino(&self) -> u64;
    fn nlink(&self) -> u64;
    fn mtime(&self) -> i64;
    fn mtime_nsec(&self) -> i64;
    fn ctime(&self) -> i64;
    fn ctime_nsec(&self) -> i64;
}

impl MetadataExt for Stat {
    fn dev(&self) -> u64 {
        self.volume
    }
    fn ino(&self) -> u64 {
        self.index
    }
    fn nlink(&self) -> u64 {
        self.links
    }
    fn mtime(&self) -> i64 {
        seconds(self.write)
    }
    fn mtime_nsec(&self) -> i64 {
        nanoseconds(self.write)
    }
    fn ctime(&self) -> i64 {
        seconds(self.change)
    }
    fn ctime_nsec(&self) -> i64 {
        nanoseconds(self.change)
    }
}

impl Stat {
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u64 {
        self.size
    }

    pub fn is_symlink(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && self.tag & NAME_SURROGATE != 0
    }

    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 && !self.is_symlink()
    }

    pub fn is_file(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 && !self.is_symlink()
    }

    pub(crate) fn attributes(&self) -> u32 {
        self.attributes
    }
}

fn seconds(ticks: i64) -> i64 {
    (ticks - UNIX_EPOCH_TICKS).div_euclid(10_000_000)
}

fn nanoseconds(ticks: i64) -> i64 {
    (ticks - UNIX_EPOCH_TICKS).rem_euclid(10_000_000) * 100
}

pub(crate) fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn handle(file: &File) -> HANDLE {
    file.as_raw_handle() as HANDLE
}

pub(crate) fn stat(file: &File) -> io::Result<Stat> {
    let handle = handle(file);
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut basic: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut tag = 0;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        let mut tagged: FILE_ATTRIBUTE_TAG_INFO = unsafe { std::mem::zeroed() };
        if unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileAttributeTagInfo,
                (&raw mut tagged).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        tag = tagged.ReparseTag;
    }
    Ok(Stat {
        volume: info.dwVolumeSerialNumber.into(),
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        links: info.nNumberOfLinks.into(),
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        attributes: info.dwFileAttributes,
        tag,
        write: basic.LastWriteTime,
        change: basic.ChangeTime,
    })
}

fn attribute_handle(path: &Path, follow: bool, access: u32) -> io::Result<File> {
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
    if !follow {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    OpenOptions::new()
        .access_mode(access)
        .share_mode(SHARE_ALL)
        .custom_flags(flags)
        .open(path)
}

pub(crate) fn stat_path(path: &Path) -> io::Result<Stat> {
    stat(&attribute_handle(path, true, FILE_READ_ATTRIBUTES)?)
}

pub(crate) fn lstat_path(path: &Path) -> io::Result<Stat> {
    stat(&attribute_handle(path, false, FILE_READ_ATTRIBUTES)?)
}

/// The handle's current location. Children reopen relative to this path.
pub(crate) fn descriptor(file: &File) -> PathBuf {
    real_path(file).unwrap_or_default()
}

pub(crate) fn real_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 512];
    loop {
        let length = unsafe {
            GetFinalPathNameByHandleW(
                handle(file),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            buffer.truncate(length);
            return Ok(simplify(PathBuf::from(OsString::from_wide(&buffer))));
        }
        buffer.resize(length + 1, 0);
    }
}

/// Canonical paths without the `\\?\` prefix when the plain form names the same file.
pub(crate) fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize().map(simplify)
}

pub(crate) fn simplify(path: PathBuf) -> PathBuf {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return path;
    };
    let text = path.as_os_str().to_string_lossy();
    let plain = match prefix.kind() {
        Prefix::VerbatimDisk(_) => text[4..].to_string(),
        Prefix::VerbatimUNC(_, _) => format!(r"\\{}", &text[8..]),
        _ => return path,
    };
    if plain.encode_utf16().count() >= 32_000 || text.contains('\u{fffd}') {
        return path;
    }
    let plain = PathBuf::from(plain);
    let portable = plain.components().all(|component| match component {
        Component::Normal(name) => name.to_str().is_some_and(|name| {
            !name.contains('/') && !reserved_name(name) && !name.ends_with(['.', ' '])
        }),
        Component::Prefix(_) | Component::RootDir => true,
        _ => false,
    });
    if portable { plain } else { path }
}

fn reserved_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem[3..]
            .chars()
            .all(|digit| matches!(digit, '0'..='9' | '¹' | '²' | '³')))
}

/// Windows refuses or rewrites these names, so Offish rejects them up front.
pub(crate) fn invalid_name(name: &str) -> bool {
    name.chars().any(|character| {
        matches!(character, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || character < ' '
    }) || name.ends_with(['.', ' '])
        || reserved_name(name)
}

fn link_error() -> io::Error {
    io::Error::from_raw_os_error(ERROR_STOPPED_ON_SYMLINK as i32)
}

/// Open without following symbolic links, junctions or mount points.
pub(crate) fn open_with(
    options: &mut OpenOptions,
    path: &Path,
    directory: bool,
    _nonblock: bool,
) -> io::Result<File> {
    let file = options
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut status = stat(&file)?;
    let file = if status.attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        file
    } else if status.is_symlink() {
        return Err(link_error());
    } else {
        // Cloud placeholders and other data reparse points read through their filter.
        let followed = options
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let current = stat(&followed)?;
        if (current.volume, current.index) != (status.volume, status.index) {
            return Err(io::Error::other("The file changed while it was opened."));
        }
        status = current;
        followed
    };
    if directory && status.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(io::Error::from_raw_os_error(ERROR_DIRECTORY as i32));
    }
    Ok(file)
}

pub(crate) fn open_nofollow(path: &Path, directory: bool) -> io::Result<File> {
    open_with(OpenOptions::new().read(true), path, directory, true)
}

/// Open the handle's current path with other access and confirm it is the same file.
/// `ReOpenFile` refuses some directory and security access combinations.
fn reopen(file: &File, access: u32) -> io::Result<File> {
    let before = stat(file)?;
    let reopened = OpenOptions::new()
        .access_mode(access)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(real_path(file)?)?;
    let after = stat(&reopened)?;
    if (after.volume, after.index) != (before.volume, before.index) {
        return Err(io::Error::other("The file changed while it was opened."));
    }
    Ok(reopened)
}

pub(crate) struct Sid(Vec<u8>);

impl Sid {
    pub(crate) fn as_psid(&self) -> PSID {
        self.0.as_ptr() as PSID
    }

    pub(crate) fn matches(&self, other: PSID) -> bool {
        !other.is_null() && unsafe { EqualSid(self.as_psid(), other) } != 0
    }

    pub(crate) fn string(&self) -> io::Result<String> {
        sid_string(self.as_psid())
    }

    pub(crate) fn copy(sid: PSID) -> Self {
        let length = unsafe { GetLengthSid(sid) } as usize;
        Self(unsafe { std::slice::from_raw_parts(sid as *const u8, length) }.to_vec())
    }
}

pub(crate) fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let value = unsafe { from_wide_ptr(text) };
    unsafe { LocalFree(text.cast()) };
    Ok(value)
}

pub(crate) unsafe fn from_wide_ptr(text: *const u16) -> String {
    let mut length = 0;
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

pub(crate) fn current_user() -> io::Result<&'static Sid> {
    static USER: OnceLock<Result<Sid, i32>> = OnceLock::new();
    USER.get_or_init(|| {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error().raw_os_error().unwrap_or(-1));
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token as _) };
        let mut buffer = vec![0u64; 64];
        let mut needed = 0;
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle() as HANDLE,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().raw_os_error().unwrap_or(-1));
        }
        let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
        Ok(Sid::copy(user.User.Sid))
    })
    .as_ref()
    .map_err(|code| io::Error::from_raw_os_error(*code))
}

fn well_known(kind: i32) -> Sid {
    let mut buffer = vec![0u8; 68];
    let mut size = buffer.len() as u32;
    let created = unsafe {
        CreateWellKnownSid(
            kind,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    assert!(created != 0, "well-known SID");
    buffer.truncate(size as usize);
    Sid(buffer)
}

pub(crate) fn system() -> &'static Sid {
    static SYSTEM: OnceLock<Sid> = OnceLock::new();
    SYSTEM.get_or_init(|| well_known(WinLocalSystemSid))
}

/// `ALL APPLICATION PACKAGES`, which every AppContainer token includes.
pub(crate) fn all_packages() -> &'static Sid {
    static PACKAGES: OnceLock<Sid> = OnceLock::new();
    PACKAGES.get_or_init(|| well_known(windows_sys::Win32::Security::WinBuiltinAnyPackageSid))
}

/// AppContainer internet-client capability, `S-1-15-3-1`.
pub(crate) fn internet_client() -> &'static Sid {
    static SID: OnceLock<Sid> = OnceLock::new();
    SID.get_or_init(|| {
        let text = wide(OsStr::new("S-1-15-3-1"));
        let mut sid = std::ptr::null_mut();
        let created = unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) };
        assert!(created != 0, "internet client capability");
        let copied = Sid::copy(sid);
        unsafe { LocalFree(sid.cast()) };
        copied
    })
}

pub(crate) fn administrators() -> &'static Sid {
    static ADMINISTRATORS: OnceLock<Sid> = OnceLock::new();
    ADMINISTRATORS.get_or_init(|| well_known(WinBuiltinAdministratorsSid))
}

/// A self-relative security descriptor returned by the system allocator.
pub(crate) struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    pub(crate) fn parse(sddl: &str) -> io::Result<Self> {
        let text = wide(OsStr::new(sddl));
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }

    pub(crate) fn as_ptr(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Full control for the current user, SYSTEM and Administrators, inherited by children.
pub(crate) fn private_descriptor() -> io::Result<Descriptor> {
    let user = current_user()?.string()?;
    Descriptor::parse(&format!(
        "D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
    ))
}

pub(crate) fn create_private_dir(path: &Path, recursive: bool) -> io::Result<()> {
    if recursive {
        if path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            create_private_dir(parent, true)?;
        }
    }
    let descriptor = private_descriptor()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.as_ptr(),
        bInheritHandle: 0,
    };
    let text = wide(extended(path).as_os_str());
    if unsafe { CreateDirectoryW(text.as_ptr(), &attributes) } == 0 {
        let error = io::Error::last_os_error();
        if recursive && error.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) && path.is_dir() {
            return Ok(());
        }
        return Err(error);
    }
    Ok(())
}

/// The `\\?\` form for direct Win32 calls, which otherwise stop at MAX_PATH.
pub(crate) fn extended(path: &Path) -> PathBuf {
    match path.components().next() {
        Some(Component::Prefix(prefix)) if !prefix.kind().is_verbatim() => {
            let normalized: PathBuf = path.components().collect();
            let text = normalized.as_os_str().to_string_lossy().replace('/', r"\");
            match prefix.kind() {
                Prefix::Disk(_) => PathBuf::from(format!(r"\\?\{text}")),
                Prefix::UNC(_, _) => PathBuf::from(format!(r"\\?\UNC\{}", &text[2..])),
                _ => path.to_path_buf(),
            }
        }
        _ => path.to_path_buf(),
    }
}

/// Owned by the current user or Administrators, with access granted only to
/// the user, SYSTEM and Administrators.
/// The handle needs `READ_CONTROL`, which every read handle includes.
pub(crate) fn private(file: &File) -> io::Result<bool> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            handle(file),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let descriptor = Descriptor(descriptor);
    let user = current_user()?;
    let trusted =
        |sid: PSID| user.matches(sid) || system().matches(sid) || administrators().matches(sid);
    let result = (|| {
        if !(user.matches(owner) || administrators().matches(owner)) || dacl.is_null() {
            return false;
        }
        let count = unsafe { (*dacl).AceCount };
        for index in 0..u32::from(count) {
            let mut ace: *mut c_void = std::ptr::null_mut();
            if unsafe { GetAce(dacl, index, &mut ace) } == 0 {
                return false;
            }
            let header = unsafe { &*(ace as *const ACE_HEADER) };
            if header.AceFlags & INHERIT_ONLY_ACE != 0 || header.AceType == ACCESS_DENIED_ACE_TYPE {
                continue;
            }
            if header.AceType != ACCESS_ALLOWED_ACE_TYPE {
                return false;
            }
            // ACCESS_ALLOWED_ACE: header, mask, then the SID.
            let sid = unsafe { (ace as *mut u8).add(size_of::<ACE_HEADER>() + 4) } as PSID;
            if !trusted(sid) {
                return false;
            }
        }
        true
    })();
    drop(descriptor);
    Ok(result)
}

pub(crate) fn private_path(path: &Path) -> io::Result<bool> {
    private(&attribute_handle(
        path,
        false,
        READ_CONTROL | FILE_READ_ATTRIBUTES,
    )?)
}

/// Replace the access list of an existing entry with the private one.
#[cfg(test)]
pub(crate) fn set_private(path: &Path) -> io::Result<()> {
    let descriptor = private_descriptor()?;
    let text = wide(extended(path).as_os_str());
    if unsafe {
        windows_sys::Win32::Security::SetFileSecurityW(
            text.as_ptr(),
            DACL_SECURITY_INFORMATION,
            descriptor.as_ptr(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A named mutex keyed by the directory identity.
///
/// Windows releases a mutex only on the thread that acquired it. This guard
/// moves with the app state, so the acquiring thread is a worker that lives
/// until the guard drops and releases the mutex there.
pub(crate) struct Lock {
    release: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn mutex_name(file: &File) -> io::Result<Vec<u16>> {
    let status = stat(file)?;
    Ok(wide(OsStr::new(&format!(
        r"Local\org.offish.desktop.lock.{:x}.{:x}",
        status.volume, status.index
    ))))
}

fn hold_mutex(
    name: Vec<u16>,
    wait: u32,
    ready: mpsc::Sender<io::Result<()>>,
    release: mpsc::Receiver<()>,
) {
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if mutex.is_null() {
        let _ = ready.send(Err(io::Error::last_os_error()));
        return;
    }
    match unsafe { WaitForSingleObject(mutex, wait) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => {
            if ready.send(Ok(())).is_err() {
                unsafe {
                    ReleaseMutex(mutex);
                    CloseHandle(mutex);
                }
                return;
            }
            let _ = release.recv();
            unsafe {
                ReleaseMutex(mutex);
                CloseHandle(mutex);
            }
        }
        result => {
            let error = if result == WAIT_TIMEOUT {
                io::Error::from(io::ErrorKind::WouldBlock)
            } else {
                io::Error::last_os_error()
            };
            unsafe { CloseHandle(mutex) };
            let _ = ready.send(Err(error));
        }
    }
}

fn acquire(file: &File, wait: u32) -> io::Result<Lock> {
    let name = mutex_name(file)?;
    let (ready_tx, ready_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("offish-lock".to_owned())
        .spawn(move || hold_mutex(name, wait, ready_tx, release_rx))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Lock {
            release: Some(release_tx),
            worker: Some(worker),
        }),
        Ok(Err(error)) => {
            let _ = worker.join();
            Err(error)
        }
        Err(_) => {
            let _ = worker.join();
            Err(io::Error::other("The lock thread stopped."))
        }
    }
}

pub(crate) fn lock(file: &File) -> io::Result<Lock> {
    acquire(file, INFINITE)
}

pub(crate) fn try_lock(file: &File) -> io::Result<Lock> {
    acquire(file, 0)
}

pub(crate) fn try_process_lock(file: &File) -> io::Result<Lock> {
    try_lock(file)
}

pub(crate) fn rename_noreplace(
    source: &File,
    old: &Path,
    destination: &File,
    new: &Path,
) -> io::Result<()> {
    let entry = OpenOptions::new()
        .access_mode(DELETE | SYNCHRONIZE | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(descriptor(source).join(old))?;
    let name: Vec<u16> = new.as_os_str().encode_wide().collect();
    if name.is_empty() || name.contains(&u16::from(b'\\')) || name.contains(&u16::from(b'/')) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Enter a single file or folder name.",
        ));
    }
    let size = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut buffer = vec![0u64; size.div_ceil(8)];
    let info = buffer.as_mut_ptr() as *mut FILE_RENAME_INFO;
    let status = unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = handle(destination);
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            name.len(),
        );
        let mut status_block: IO_STATUS_BLOCK = std::mem::zeroed();
        // The I/O manager resolves the name under the destination handle and
        // fails with a collision instead of replacing an existing entry.
        windows_sys::Wdk::Storage::FileSystem::NtSetInformationFile(
            handle(&entry),
            &mut status_block,
            info as *const c_void,
            size as u32,
            windows_sys::Wdk::Storage::FileSystem::FileRenameInformation,
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(())
}

/// Windows refuses to rename over a read-only file.
pub(crate) fn check_replaceable(metadata: &Stat) -> io::Result<()> {
    if metadata.attributes & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "The file is read-only. Clear its read-only attribute to save. The draft remains unsaved.",
        ));
    }
    Ok(())
}

pub(crate) fn crosses_devices(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::CrossesDevices
}

/// Flushing a directory needs a handle that may add entries to it.
const DIRECTORY_FLUSH: u32 = FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | SYNCHRONIZE;

pub(crate) fn sync_dir(directory: &File) -> io::Result<()> {
    flush(&reopen(directory, DIRECTORY_FLUSH)?)
}

pub(crate) fn sync_dir_path(path: &Path) -> io::Result<()> {
    flush(
        &OpenOptions::new()
            .access_mode(DIRECTORY_FLUSH)
            .share_mode(SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?,
    )
}

pub(crate) fn sync_read_only(file: &File) -> io::Result<()> {
    flush(&reopen(file, GENERIC_WRITE)?)
}

fn flush(file: &File) -> io::Result<()> {
    if unsafe { FlushFileBuffers(handle(file)) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
