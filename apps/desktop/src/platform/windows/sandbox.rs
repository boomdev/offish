//! AppContainer processes in kill-on-close jobs.
//!
//! An AppContainer without capabilities has no network access beyond
//! loopback inside the same container and reads only objects that grant its
//! SID, `ALL APPLICATION PACKAGES` or one of its capabilities. Each Offish
//! container is created for one task and deleted with its storage afterwards.

use super::{Descriptor, Sid, current_user, process::Job, wide};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, GENERIC_READ,
        GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, LocalFree, STILL_ACTIVE,
        SetHandleInformation, WAIT_OBJECT_0,
    },
    Security::{
        ACE_HEADER, ACL,
        Authorization::{
            EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE,
            SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID,
            TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
        },
        DACL_SECURITY_INFORMATION, DeriveCapabilitySidsFromName, GetAce, GetSecurityDescriptorDacl,
        GetSecurityDescriptorSacl,
        Isolation::{
            CreateAppContainerProfile, DeleteAppContainerProfile, GetAppContainerFolderPath,
        },
        LABEL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES,
        SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
        OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    },
    System::{
        Com::CoTaskMemFree,
        JobObjects::{
            JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
            JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS,
            JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
            JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
            JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
            JobObjectCpuRateControlInformation, JobObjectExtendedLimitInformation,
        },
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, CreatePipe, PIPE_NOWAIT, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
            PeekNamedPipe, SetNamedPipeHandleState,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
            TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

const SE_GROUP_ENABLED: u32 = 0x4;
const PIPE_BUFFER: u32 = 64 * 1024;
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// A stable capability SID derived from a name. Offish grants read and
/// execute access on the runtime files it owns to this capability only.
pub fn capability(name: &str) -> io::Result<&'static Sid> {
    static RUNTIME: OnceLock<Result<Sid, i32>> = OnceLock::new();
    static TOOLS: OnceLock<Result<Sid, i32>> = OnceLock::new();
    static CURSOR: OnceLock<Result<Sid, i32>> = OnceLock::new();
    static INTERNET: OnceLock<Result<Sid, i32>> = OnceLock::new();
    let slot = match name {
        RUNTIME_CAPABILITY => &RUNTIME,
        TOOLS_CAPABILITY => &TOOLS,
        CURSOR_CAPABILITY => &CURSOR,
        INTERNET_CAPABILITY => &INTERNET,
        _ => return Err(io::Error::other("Unknown sandbox capability.")),
    };
    slot.get_or_init(|| derive_capability(name).map_err(|error| error.raw_os_error().unwrap_or(-1)))
        .as_ref()
        .map_err(|code| io::Error::from_raw_os_error(*code))
}

/// Codex and the relay launcher in the Offish runtime directory.
pub const RUNTIME_CAPABILITY: &str = "offishRuntime";
/// Converter programs installed in the user's profile.
pub const TOOLS_CAPABILITY: &str = "offishConverterTools";
/// The Cursor CLI install Offish is allowed to execute inside its container.
pub const CURSOR_CAPABILITY: &str = "offishCursorCli";
/// Outbound client access for a contained Cursor CLI. Codex stays offline.
pub const INTERNET_CAPABILITY: &str = "internetClient";

fn derive_capability(name: &str) -> io::Result<Sid> {
    let text = wide(OsStr::new(name));
    let mut groups: *mut PSID = std::ptr::null_mut();
    let mut group_count = 0;
    let mut sids: *mut PSID = std::ptr::null_mut();
    let mut sid_count = 0;
    if unsafe {
        DeriveCapabilitySidsFromName(
            text.as_ptr(),
            &mut groups,
            &mut group_count,
            &mut sids,
            &mut sid_count,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let free = |list: *mut PSID, count: u32| unsafe {
        for index in 0..count as usize {
            LocalFree(*list.add(index));
        }
        LocalFree(list.cast());
    };
    let result = if sid_count == 0 {
        Err(io::Error::other("The capability has no SID."))
    } else {
        Ok(Sid::copy(unsafe { *sids }))
    };
    free(groups, group_count);
    free(sids, sid_count);
    result
}

/// One AppContainer profile and its storage folder, deleted on drop.
pub struct Container {
    name: Vec<u16>,
    sid: Sid,
    folder: PathBuf,
}

unsafe impl Send for Container {}
unsafe impl Sync for Container {}

impl Container {
    pub fn create(purpose: &str) -> io::Result<Self> {
        let mut random = [0u8; 8];
        getrandom(&mut random)?;
        let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = wide(OsStr::new(&format!(
            "offish.{purpose}.{}.{}.{suffix}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        )));
        let display = wide(OsStr::new("Offish sandbox"));
        let mut sid: PSID = std::ptr::null_mut();
        let result = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                display.as_ptr(),
                display.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };
        if result < 0 {
            return Err(io::Error::from_raw_os_error(result & 0xffff));
        }
        let owned = Sid::copy(sid);
        unsafe { windows_sys::Win32::Security::FreeSid(sid) };
        let mut container = Self {
            name,
            sid: owned,
            folder: PathBuf::new(),
        };
        let text = wide(OsStr::new(&container.sid.string()?));
        let mut path = std::ptr::null_mut();
        let result = unsafe { GetAppContainerFolderPath(text.as_ptr(), &mut path) };
        if result < 0 {
            return Err(io::Error::from_raw_os_error(result & 0xffff));
        }
        let mut length = 0;
        while unsafe { *path.add(length) } != 0 {
            length += 1;
        }
        container.folder = PathBuf::from(OsString::from_wide(unsafe {
            std::slice::from_raw_parts(path, length)
        }));
        unsafe { CoTaskMemFree(path.cast()) };
        Ok(container)
    }

    pub fn sid(&self) -> &Sid {
        &self.sid
    }

    /// Storage only this container and the user can write.
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
    }
}

fn getrandom(bytes: &mut [u8]) -> io::Result<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(io::Error::other("The system random generator failed."));
    }
    Ok(())
}

/// Resource limits for one sandboxed task.
#[derive(Clone, Copy, Default)]
pub struct Limits {
    pub memory: Option<usize>,
    pub processes: Option<u32>,
    /// Hard CPU cap in hundredths of a percent of all processors.
    pub cpu_rate: Option<u32>,
}

/// What a sandboxed program receives on its standard streams.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Null,
    Piped,
}

pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: &'a [OsString],
    pub env: &'a [(OsString, OsString)],
    pub directory: &'a Path,
    pub capabilities: &'a [&'a Sid],
    pub stdin: Stream,
    pub stdout: Stream,
    pub stderr: Stream,
    pub limits: Limits,
}

/// A running sandboxed process and the job that ends it.
pub struct Contained {
    process: OwnedHandle,
    job: Job,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl Contained {
    pub fn kill(&mut self) {
        self.job.terminate();
    }

    pub(crate) fn drain_workspace(&self) -> io::Result<()> {
        self.drain_workspace_until(Instant::now() + Duration::from_secs(5))
    }

    pub(crate) fn drain_workspace_until(&self, deadline: Instant) -> io::Result<()> {
        self.job.terminate_and_wait(deadline)?;
        let handle = self.process.as_raw_handle() as HANDLE;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let millis = remaining.as_millis().min(u128::from(u32::MAX)) as u32;
        if unsafe { WaitForSingleObject(handle, millis.max(1)) } != WAIT_OBJECT_0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The native workspace process tree did not exit.",
            ));
        }
        Ok(())
    }

    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        let handle = self.process.as_raw_handle() as HANDLE;
        if unsafe { WaitForSingleObject(handle, 0) } != WAIT_OBJECT_0 {
            return Ok(None);
        }
        let mut code = 0u32;
        if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if code == STILL_ACTIVE as u32 {
            return Ok(None);
        }
        Ok(Some(code as i32))
    }

    /// Waits for the process. A stuck process is terminated instead of
    /// blocking the caller indefinitely. Production code ends the job from
    /// `Drop`; this is how the container tests read an exit code.
    #[cfg(test)]
    pub fn wait(&mut self) -> io::Result<i32> {
        let handle = self.process.as_raw_handle() as HANDLE;
        if unsafe { WaitForSingleObject(handle, 5_000) } != WAIT_OBJECT_0 {
            self.job.terminate();
            unsafe { WaitForSingleObject(handle, 1_000) };
        }
        self.try_wait()?
            .ok_or_else(|| io::Error::other("The sandboxed process did not exit."))
    }
}

impl Drop for Contained {
    /// Storage can be deleted only after every process has exited.
    fn drop(&mut self) {
        self.job.terminate();
        let handle = self.process.as_raw_handle() as HANDLE;
        unsafe {
            TerminateProcess(handle, 1);
            WaitForSingleObject(handle, 5000);
        }
    }
}

fn job_for(limits: Limits, isolated: bool) -> io::Result<Job> {
    let job = Job::new()?;
    let mut extended: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    extended.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    if let Some(memory) = limits.memory {
        extended.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
        extended.JobMemoryLimit = memory;
    }
    if let Some(processes) = limits.processes {
        extended.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        extended.BasicLimitInformation.ActiveProcessLimit = processes;
    }
    job.set(JobObjectExtendedLimitInformation, &extended)?;
    // A user job may be nested inside a parent such as a CI runner.
    // AssignProcessToJobObject forbids UI limits on nested jobs.
    if isolated {
        let interface = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        job.set(JobObjectBasicUIRestrictions, &interface)?;
    }
    if let Some(rate) = limits.cpu_rate {
        let mut cpu: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION = unsafe { std::mem::zeroed() };
        cpu.ControlFlags =
            JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
        cpu.Anonymous.CpuRate = rate;
        job.set(JobObjectCpuRateControlInformation, &cpu)?;
    }
    Ok(job)
}

/// One end for the child and one for Offish. Only the child end is inheritable.
fn pipe(child_reads: bool) -> io::Result<(OwnedHandle, File)> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let mut read: HANDLE = std::ptr::null_mut();
    let mut write: HANDLE = std::ptr::null_mut();
    if unsafe { CreatePipe(&mut read, &mut write, &attributes, PIPE_BUFFER) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let (child, ours) = if child_reads {
        (read, write)
    } else {
        (write, read)
    };
    let child = unsafe { OwnedHandle::from_raw_handle(child as _) };
    let ours = unsafe { File::from_raw_handle(ours as _) };
    if unsafe { SetHandleInformation(ours.as_raw_handle() as HANDLE, HANDLE_FLAG_INHERIT, 0) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((child, ours))
}

fn null_device(write: bool) -> io::Result<OwnedHandle> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let name = wide(OsStr::new("NUL"));
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            if write { GENERIC_WRITE } else { GENERIC_READ },
            3,
            &attributes,
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
}

fn command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = super::process::quote_argument(program.as_os_str());
    for argument in args {
        line.push(' ');
        line.push_str(&super::process::quote_argument(argument));
    }
    wide(OsStr::new(&line))
}

fn environment(env: &[(OsString, OsString)]) -> Vec<u16> {
    let mut sorted: Vec<_> = env.iter().collect();
    sorted.sort_by_key(|(name, _)| name.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (name, value) in sorted {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

struct Attributes(Vec<u8>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size) };
        let mut buffer = vec![0u8; size];
        if unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), count, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(buffer))
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    fn update<T>(&mut self, attribute: usize, value: *const T, size: usize) -> io::Result<()> {
        if unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute,
                value.cast(),
                size,
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// Start a program in the container, suspended until it is in its job.
pub fn spawn(container: &Container, launch: &Launch) -> io::Result<Contained> {
    spawn_job(Some(container), launch)
}

/// Start a trusted provider under the current user. This does not isolate files
/// or networking. The suspended launch makes Job assignment precede all code.
pub(super) fn spawn_user_job(launch: &Launch) -> io::Result<Contained> {
    if !launch.capabilities.is_empty() {
        return Err(io::Error::other(
            "A user job cannot grant container capabilities.",
        ));
    }
    spawn_job(None, launch)
}

fn spawn_job(container: Option<&Container>, launch: &Launch) -> io::Result<Contained> {
    let job = job_for(launch.limits, container.is_some())?;
    let mut ours = [None, None, None];
    let mut theirs = Vec::with_capacity(3);
    for (index, stream) in [launch.stdin, launch.stdout, launch.stderr]
        .into_iter()
        .enumerate()
    {
        let child_reads = index == 0;
        theirs.push(match stream {
            Stream::Piped => {
                let (child, parent) = pipe(child_reads)?;
                ours[index] = Some(parent);
                child
            }
            Stream::Null => null_device(!child_reads)?,
        });
    }
    let mut capabilities: Vec<SID_AND_ATTRIBUTES> = launch
        .capabilities
        .iter()
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.as_psid(),
            Attributes: SE_GROUP_ENABLED,
        })
        .collect();
    let security = container.map(|container| SECURITY_CAPABILITIES {
        AppContainerSid: container.sid.as_psid(),
        Capabilities: if capabilities.is_empty() {
            std::ptr::null_mut()
        } else {
            capabilities.as_mut_ptr()
        },
        CapabilityCount: capabilities.len() as u32,
        Reserved: 0,
    });
    let handles: Vec<HANDLE> = theirs
        .iter()
        .map(|handle| handle.as_raw_handle() as HANDLE)
        .collect();
    let mut attributes = Attributes::new(1 + u32::from(security.is_some()))?;
    if let Some(security) = security.as_ref() {
        attributes.update(
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            security,
            size_of::<SECURITY_CAPABILITIES>(),
        )?;
    }
    attributes.update(
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
        handles.as_ptr(),
        handles.len() * size_of::<HANDLE>(),
    )?;
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.list();
    let program = wide(launch.program.as_os_str());
    let mut line = command_line(launch.program, launch.args);
    let block = environment(launch.env);
    let directory = wide(launch.directory.as_os_str());
    let mut information: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe {
        CreateProcessW(
            program.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW,
            block.as_ptr().cast(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut information,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let process = unsafe { OwnedHandle::from_raw_handle(information.hProcess as _) };
    let thread = unsafe { OwnedHandle::from_raw_handle(information.hThread as _) };
    drop(theirs);
    if let Err(error) = job.assign_handle(process.as_raw_handle() as HANDLE) {
        unsafe { TerminateProcess(process.as_raw_handle() as HANDLE, 1) };
        return Err(error);
    }
    if unsafe { ResumeThread(thread.as_raw_handle() as HANDLE) } == u32::MAX {
        job.terminate();
        return Err(io::Error::last_os_error());
    }
    let [stdin, stdout, stderr] = ours;
    Ok(Contained {
        process,
        job,
        stdin,
        stdout,
        stderr,
    })
}

/// Access for one SID, as an SDDL access control entry.
pub fn allow(sid: &Sid, rights: &str, inherit: bool) -> io::Result<String> {
    Ok(format!(
        "(A;{};{rights};;;{})",
        if inherit { "OICI" } else { "" },
        sid.string()?
    ))
}

/// Replace an entry's access list with the private one plus `extra` entries.
/// Inheritable entries propagate to existing children.
pub fn set_access(path: &Path, extra: &[String], inherit: bool) -> io::Result<()> {
    let user = current_user()?.string()?;
    let flags = if inherit { "OICI" } else { "" };
    let descriptor = Descriptor::parse(&format!(
        "D:P(A;{flags};FA;;;{user})(A;{flags};FA;;;SY)(A;{flags};FA;;;BA){}",
        extra.concat()
    ))?;
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl = std::ptr::null_mut();
    if unsafe {
        GetSecurityDescriptorDacl(descriptor.as_ptr(), &mut present, &mut dacl, &mut defaulted)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    apply(
        path,
        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
        dacl,
        std::ptr::null(),
    )
}

/// Set the integrity label of a tree, inherited by new and existing entries.
/// AppContainer processes run at low integrity and cannot write above it.
pub fn set_label(path: &Path, low: bool) -> io::Result<()> {
    let descriptor = Descriptor::parse(if low {
        "S:(ML;OICI;NW;;;LW)"
    } else {
        "S:(ML;OICI;NW;;;ME)"
    })?;
    let mut present = 0;
    let mut defaulted = 0;
    let mut sacl = std::ptr::null_mut();
    if unsafe {
        GetSecurityDescriptorSacl(descriptor.as_ptr(), &mut present, &mut sacl, &mut defaulted)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    apply(path, LABEL_SECURITY_INFORMATION, std::ptr::null(), sacl)
}

fn apply(path: &Path, information: u32, dacl: *const ACL, sacl: *const ACL) -> io::Result<()> {
    let text = wide(super::extended(path).as_os_str());
    let status = unsafe {
        SetNamedSecurityInfoW(
            text.as_ptr(),
            SE_FILE_OBJECT,
            information,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            dacl,
            sacl,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

pub const READ_EXECUTE: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;

/// Whether an allow entry gives all application packages or `capability`
/// read and execute access to `path`.
pub fn readable_by_packages(path: &Path, capability: &Sid) -> io::Result<bool> {
    let text = wide(super::extended(path).as_os_str());
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = std::ptr::null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            text.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = Descriptor(descriptor);
    if dacl.is_null() {
        return Ok(true);
    }
    let packages = super::all_packages();
    for index in 0..u32::from(unsafe { (*dacl).AceCount }) {
        let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let header = unsafe { &*(ace as *const ACE_HEADER) };
        // Allowed entries that apply to this object: type 0 without INHERIT_ONLY.
        if header.AceType != 0 || header.AceFlags & 0x08 != 0 {
            continue;
        }
        let mask = unsafe { *((ace as *const u8).add(size_of::<ACE_HEADER>()) as *const u32) };
        let sid = unsafe { (ace as *mut u8).add(size_of::<ACE_HEADER>() + 4) } as PSID;
        if mask & READ_EXECUTE == READ_EXECUTE && (packages.matches(sid) || capability.matches(sid))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Add an inherited allow entry for `sid` and propagate it to existing children.
pub fn grant(path: &Path, sid: &Sid, rights: u32) -> io::Result<()> {
    grant_access(path, sid, rights, SUB_CONTAINERS_AND_OBJECTS_INHERIT)
}

fn grant_access(path: &Path, sid: &Sid, rights: u32, inherit: u32) -> io::Result<()> {
    let text = wide(super::extended(path).as_os_str());
    let mut old: *mut ACL = std::ptr::null_mut();
    let mut descriptor = std::ptr::null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            text.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut old,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = Descriptor(descriptor);
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inherit,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: sid.as_psid().cast(),
        },
    };
    let mut new: *mut ACL = std::ptr::null_mut();
    let status = unsafe { SetEntriesInAclW(1, &entry, old, &mut new) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let result = apply(path, DACL_SECURITY_INFORMATION, new, std::ptr::null());
    unsafe { LocalFree(new.cast()) };
    result
}

/// The server side of a per-task named pipe. Only the current user and the
/// container can connect, and only from this machine.
pub struct PipeServer {
    name: Vec<u16>,
    descriptor: Descriptor,
    pending: Option<File>,
    first: bool,
}

unsafe impl Send for PipeServer {}

impl PipeServer {
    pub fn create(name: &str, container: Option<&Sid>) -> io::Result<Self> {
        if !name.starts_with(r"\\.\pipe\") {
            return Err(io::Error::other("Invalid pipe name."));
        }
        let user = current_user()?.string()?;
        let descriptor = match container {
            Some(sid) => Descriptor::parse(&format!(
                "D:P(A;;GA;;;{user})(A;;GRGW;;;{})S:(ML;;NW;;;LW)",
                sid.string()?
            ))?,
            None => Descriptor::parse(&format!("D:P(A;;GA;;;{user})"))?,
        };
        let mut server = Self {
            name: wide(OsStr::new(name)),
            descriptor,
            pending: None,
            first: true,
        };
        server.pending = Some(server.instance()?);
        Ok(server)
    }

    fn instance(&mut self) -> io::Result<File> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.as_ptr(),
            bInheritHandle: 0,
        };
        let mut open_mode = PIPE_ACCESS_DUPLEX;
        if self.first {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let handle = unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                &attributes,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        self.first = false;
        Ok(unsafe { File::from_raw_handle(handle as _) })
    }

    /// A connected client, or `WouldBlock`. With `more`, the next instance is
    /// created before the connected one is returned so the name stays owned.
    pub fn accept(&mut self, more: bool) -> io::Result<PipeStream> {
        let pending = self
            .pending
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
        let handle = pending.as_raw_handle() as HANDLE;
        if unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_PIPE_LISTENING) => return Err(io::ErrorKind::WouldBlock.into()),
                Some(ERROR_PIPE_CONNECTED | ERROR_NO_DATA) => {}
                _ => return Err(error),
            }
        }
        let mode = PIPE_READMODE_BYTE | PIPE_WAIT;
        if unsafe { SetNamedPipeHandleState(handle, &mode, std::ptr::null(), std::ptr::null()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        let connected = self.pending.take().expect("pending instance");
        if more {
            self.pending = Some(self.instance()?);
        }
        Ok(PipeStream::new(connected))
    }
}

/// A connected byte pipe. Reads wait at most `timeout`, then fail with
/// `TimedOut`, so a synchronous pipe can still be polled.
pub struct PipeStream {
    file: File,
    timeout: Duration,
}

impl PipeStream {
    pub fn new(file: File) -> Self {
        Self {
            file,
            timeout: Duration::from_millis(200),
        }
    }

    #[cfg(test)]
    pub fn connect(name: &str) -> io::Result<Self> {
        use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION)
            .open(name)?;
        Ok(Self::new(file))
    }

    #[cfg(test)]
    pub fn set_read_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn into_file(self) -> File {
        self.file
    }

    fn available(&self) -> io::Result<Option<u32>> {
        let mut available = 0u32;
        if unsafe {
            PeekNamedPipe(
                self.file.as_raw_handle() as HANDLE,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                return Ok(None);
            }
            return Err(error);
        }
        Ok(Some(available))
    }
}

impl Read for PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let until = Instant::now() + self.timeout;
        loop {
            match self.available()? {
                None => return Ok(0),
                Some(0) => {}
                Some(available) => {
                    let count = buffer.len().min(available as usize);
                    return match self.file.read(&mut buffer[..count]) {
                        Err(error) if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => {
                            Ok(0)
                        }
                        result => result,
                    };
                }
            }
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Write for PipeStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.file.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
