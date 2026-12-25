//! Run shell commands in a different mount, pid and network namespace from
//! the harness. No session state, relay, credentials or host cwd is inherited.
use super::*;
use std::os::unix::{
    io::OwnedFd,
    net::{UnixListener, UnixStream},
};
use std::thread;

pub(super) struct Commands {
    done: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<io::Result<()>>>,
}

impl Commands {
    pub(super) fn start(
        dir: &Path,
        edit: bool,
        stop: Arc<AtomicBool>,
        deadline: Instant,
    ) -> io::Result<Self> {
        let listener = UnixListener::bind(dir.join("commands.sock"))?;
        listener.set_nonblocking(true)?;
        let tree = dir.join("view");
        // Fail before dispatching a question if this machine cannot run
        // the same isolated shell the provider will use.
        let probe = if edit {
            "test -w /workspace && rg --version"
        } else {
            "test ! -w /workspace && rg --version"
        };
        if !sandboxed_shell(&tree, edit, "/workspace", probe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            return Err(io::Error::other(
                "Could not start the isolated workspace shell. Check bubblewrap, Bash, ripgrep and the Omarchy x86_64 runtime libraries.",
            ));
        }
        let done = Arc::new(AtomicBool::new(false));
        let shutdown = done.clone();
        let worker = thread::Builder::new().spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                check(&stop)?;
                if Instant::now() >= deadline {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                match listener.accept() {
                    Ok((socket, _)) => run(socket, &tree, edit, &stop, &shutdown, deadline)?,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })?;
        Ok(Self {
            done,
            worker: Some(worker),
        })
    }
    pub(super) fn finish(&mut self) -> io::Result<()> {
        self.done.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| protocol_error())??;
        }
        Ok(())
    }
}
impl Drop for Commands {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn run(
    mut socket: UnixStream,
    tree: &Path,
    edit: bool,
    stop: &AtomicBool,
    done: &AtomicBool,
    deadline: Instant,
) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut request = String::new();
    (&socket)
        .take(MAX_FRAME as u64 + 1)
        .read_to_string(&mut request)?;
    let (cwd, script) = request.split_once('\0').ok_or_else(protocol_error)?;
    if request.len() > MAX_FRAME
        || !Path::new(cwd).starts_with("/workspace")
        || Path::new(cwd)
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(protocol_error());
    }
    let mut command = sandboxed_shell(tree, edit, cwd, script);
    command
        .stdout(Stdio::from(OwnedFd::from(socket.try_clone()?)))
        .stderr(Stdio::from(OwnedFd::from(socket.try_clone()?)));
    let mut child = command.spawn()?;
    loop {
        if done.load(Ordering::Acquire)
            || stop.load(Ordering::Acquire)
            || Instant::now() >= deadline
        {
            let _ = child.kill();
            child.wait()?;
            return Err(cancelled());
        }
        if let Some(exit) = child.try_wait()? {
            socket.write_all(&[exit.code().unwrap_or(125) as u8])?;
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn sandboxed_shell(tree: &Path, edit: bool, cwd: &str, script: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("/usr/bin/bwrap");
    command.env_clear().args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--unshare-user",
        "--disable-userns",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "PATH",
        "/usr/bin",
        "--setenv",
        "LC_ALL",
        "C",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib",
        "/lib64",
    ]);
    // Omarchy x86_64. Refuse missing tools or libraries instead of
    // exposing the host's whole /usr, home, /etc or /proc.
    for file in [
        "bash", "cat", "grep", "rg", "sed", "tail", "head", "ls", "wc", "sort", "find", "tr", "cut",
    ] {
        let path = format!("/usr/bin/{file}");
        command.args(["--ro-bind", &path, &path]);
    }
    for file in [
        "ld-linux-x86-64.so.2",
        "libattr.so.1",
        "libc.so.6",
        "libcap.so.2",
        "libgcc_s.so.1",
        "libm.so.6",
        "libncursesw.so.6",
        "libpcre2-8.so.0",
        "libreadline.so.8",
    ] {
        let path = format!("/usr/lib/{file}");
        command.args(["--ro-bind", &path, &path]);
    }
    command
        .arg(if edit { "--bind" } else { "--ro-bind" })
        .arg(tree)
        .arg("/workspace")
        .args([
            "--chdir",
            cwd,
            "--remount-ro",
            "/",
            "--",
            "/usr/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            script,
        ])
        .stdin(Stdio::null());
    // SAFETY: only async-signal-safe setrlimit and errno access between fork and exec.
    unsafe {
        command.pre_exec(|| {
            for (resource, limit) in [
                (libc::RLIMIT_FSIZE, 16 * 1024 * 1024),
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_CPU, 120),
                (libc::RLIMIT_AS, 1024 * 1024 * 1024),
            ] {
                let bound = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(resource, &bound) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command
}
