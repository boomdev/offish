//! Child process helpers for Windows, where pipes cannot be polled.

use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        },
        Threading::CREATE_NO_WINDOW,
    },
};

/// The null device for programs that expect a configuration file path.
pub const NULL_DEVICE: &str = "NUL";

/// Variables Windows programs need to load system libraries and temporary files.
const SYSTEM_VARIABLES: [&str; 8] = [
    "SystemRoot",
    "SystemDrive",
    "windir",
    "TEMP",
    "TMP",
    "PATHEXT",
    "ComSpec",
    "ProgramData",
];

/// Keep console programs from opening a window from the GUI process.
pub fn hide_console(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW)
}

/// Restore the system variables after `env_clear`.
pub fn system_env(command: &mut Command) -> &mut Command {
    for name in SYSTEM_VARIABLES {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

/// Variables Git uses to find the user's global configuration.
pub fn home_env(command: &mut Command) -> &mut Command {
    for name in [
        "HOME",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "XDG_CONFIG_HOME",
        "APPDATA",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

/// A job that terminates every assigned process when it closes.
pub struct Job(HANDLE);

unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> io::Result<Self> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        job.set(JobObjectExtendedLimitInformation, &limits)?;
        Ok(job)
    }

    pub(crate) fn set<T>(&self, class: i32, value: &T) -> io::Result<()> {
        if unsafe {
            SetInformationJobObject(
                self.0,
                class,
                (value as *const T).cast(),
                size_of::<T>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn assign(&self, child: &Child) -> io::Result<()> {
        self.assign_handle(child.as_raw_handle() as HANDLE)
    }

    pub(crate) fn assign_handle(&self, process: HANDLE) -> io::Result<()> {
        if unsafe { AssignProcessToJobObject(self.0, process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.0, 1);
        }
    }

    pub(crate) fn terminate_and_wait(&self, deadline: Instant) -> io::Result<()> {
        if unsafe { TerminateJobObject(self.0, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        loop {
            let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            if unsafe {
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    (&raw mut accounting).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if accounting.ActiveProcesses == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The native workspace process tree did not exit.",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Spawn a child in a kill-on-close job. Descendants inherit the job.
pub fn spawn_in_job(command: &mut Command) -> io::Result<(Child, Job)> {
    let job = Job::new()?;
    let mut child = hide_console(command).spawn()?;
    if let Err(error) = job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok((child, job))
}

pub struct Collected {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdin_failed: bool,
}

enum Event {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Closed(bool),
    Failed(io::Error),
    Written(bool),
}

fn reader(mut pipe: impl Read + Send + 'static, stdout: bool, sender: mpsc::Sender<Event>) {
    thread::spawn(move || {
        let mut buffer = vec![0; 8192];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => {
                    let _ = sender.send(Event::Closed(stdout));
                    return;
                }
                Ok(size) => {
                    let chunk = buffer[..size].to_vec();
                    let event = if stdout {
                        Event::Stdout(chunk)
                    } else {
                        Event::Stderr(chunk)
                    };
                    if sender.send(event).is_err() {
                        return;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                // A broken pipe is the end of the stream on Windows.
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                    let _ = sender.send(Event::Closed(stdout));
                    return;
                }
                Err(error) => {
                    let _ = sender.send(Event::Failed(error));
                    return;
                }
            }
        }
    });
}

/// Feed stdin and collect stdout and a bounded stderr until exit or the deadline.
///
/// Stdout beyond `stdout_limit` fails with `FileTooLarge`; the deadline fails
/// with `TimedOut`. The caller terminates the child's job on error.
pub fn collect(
    child: &mut Child,
    stdin: Option<&[u8]>,
    stdout_limit: usize,
    stderr_limit: usize,
    deadline: Instant,
) -> io::Result<Collected> {
    let (sender, events) = mpsc::channel();
    let mut stdout_open = false;
    let mut stderr_open = false;
    if let Some(pipe) = child.stdout.take() {
        stdout_open = true;
        reader(pipe, true, sender.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        stderr_open = true;
        reader(pipe, false, sender.clone());
    }
    let mut writing = false;
    if let Some(mut pipe) = child.stdin.take() {
        match stdin.filter(|bytes| !bytes.is_empty()) {
            Some(bytes) => {
                writing = true;
                let bytes = bytes.to_vec();
                let sender = sender.clone();
                thread::spawn(move || {
                    let failed = pipe.write_all(&bytes).is_err();
                    drop(pipe);
                    let _ = sender.send(Event::Written(failed));
                });
            }
            None => drop(pipe),
        }
    }
    drop(sender);
    let mut collected = Collected {
        status: ExitStatus::default(),
        stdout: Vec::new(),
        stderr: Vec::new(),
        stdin_failed: false,
    };
    loop {
        if !stdout_open
            && !stderr_open
            && !writing
            && let Some(status) = child.try_wait()?
        {
            collected.status = status;
            return Ok(collected);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The program timed out.",
            ));
        }
        let wait = remaining.min(Duration::from_millis(20));
        match events.recv_timeout(wait) {
            Ok(Event::Stdout(chunk)) => {
                if collected.stdout.len() + chunk.len() > stdout_limit {
                    return Err(io::Error::new(
                        io::ErrorKind::FileTooLarge,
                        "The program returned too much data.",
                    ));
                }
                collected.stdout.extend_from_slice(&chunk);
            }
            Ok(Event::Stderr(chunk)) => {
                let room = stderr_limit.saturating_sub(collected.stderr.len());
                collected
                    .stderr
                    .extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            Ok(Event::Closed(true)) => stdout_open = false,
            Ok(Event::Closed(false)) => stderr_open = false,
            Ok(Event::Written(failed)) => {
                writing = false;
                collected.stdin_failed = failed;
            }
            Ok(Event::Failed(error)) => return Err(error),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                if !stdout_open && !stderr_open && !writing {
                    thread::sleep(Duration::from_millis(5).min(remaining));
                }
            }
        }
    }
}

/// A pipe read on a helper thread. `read` returns `WouldBlock` instead of
/// waiting, like a non-blocking descriptor on Linux.
pub struct PolledReader {
    chunks: mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    offset: usize,
}

impl PolledReader {
    pub fn new(mut pipe: impl Read + Send + 'static) -> Self {
        let (sender, chunks) = mpsc::sync_channel(8);
        thread::spawn(move || {
            let mut buffer = vec![0; 8192];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(size) => {
                        if sender.send(Ok(buffer[..size].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        return;
                    }
                }
            }
        });
        Self {
            chunks,
            pending: Vec::new(),
            offset: 0,
        }
    }
}

impl Read for PolledReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.offset == self.pending.len() {
            match self.chunks.try_recv() {
                Ok(Ok(chunk)) => {
                    self.pending = chunk;
                    self.offset = 0;
                }
                Ok(Err(error)) => return Err(error),
                Err(TryRecvError::Empty) => return Err(io::ErrorKind::WouldBlock.into()),
                Err(TryRecvError::Disconnected) => return Ok(0),
            }
        }
        let count = buffer.len().min(self.pending.len() - self.offset);
        buffer[..count].copy_from_slice(&self.pending[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}

/// A pipe written on a helper thread so a stalled reader cannot block the
/// caller. Dropping it closes the pipe after queued bytes are written.
pub struct PolledWriter {
    sender: Option<mpsc::Sender<Vec<u8>>>,
    failed: Arc<AtomicBool>,
}

impl PolledWriter {
    pub fn new(mut pipe: impl Write + Send + 'static) -> Self {
        let (sender, chunks) = mpsc::channel::<Vec<u8>>();
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        thread::spawn(move || {
            for chunk in chunks {
                if pipe.write_all(&chunk).and_then(|()| pipe.flush()).is_err() {
                    flag.store(true, Ordering::Release);
                    return;
                }
            }
        });
        Self {
            sender: Some(sender),
            failed,
        }
    }
}

impl Write for PolledWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.failed.load(Ordering::Acquire) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.sender
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?
            .send(buffer.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Quote one argument for the Microsoft C runtime command-line parser.
pub fn quote_argument(argument: &OsStr) -> String {
    let text = argument.to_string_lossy();
    if !text.is_empty() && !text.contains([' ', '\t', '\n', '\x0b', '"']) {
        return text.into_owned();
    }
    let mut quoted = String::from('"');
    let mut backslashes = 0;
    for character in text.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                quoted.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.extend(std::iter::repeat_n('\\', backslashes));
                quoted.push(character);
                backslashes = 0;
            }
        }
    }
    quoted.extend(std::iter::repeat_n('\\', backslashes * 2));
    quoted.push('"');
    quoted
}
