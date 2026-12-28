//! Shared converter job with bounded results. Linux runs one transient
//! systemd unit with one Bubblewrap sandbox. Windows runs each tool in one
//! AppContainer per import, see `converter::windows`.

#[cfg(windows)]
pub(crate) mod windows;

use crate::platform::{DirBuilderExt, OpenOptionsExt};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};
#[cfg(target_os = "linux")]
use std::{
    io::Read,
    os::fd::AsRawFd,
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::Ordering,
    time::Instant,
};
#[cfg(target_os = "linux")]
use tar::Archive;

pub(crate) const SOURCE_LIMIT: u64 = 128 * 1024 * 1024;
pub(crate) const MARKDOWN_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const RESULT_LIMIT: usize = 256 * 1024 * 1024;
pub(crate) const RESULT_ENTRIES: usize = 10_000;
const DIAGNOSTIC_LIMIT: usize = 64 * 1024;
const SCRATCH_BYTES: u64 = 64 * 1024 * 1024;
const RESULT_TMPFS: u64 = 256 * 1024 * 1024;
pub(crate) const CONVERSION_BUDGET: Duration = Duration::from_secs(60);
#[cfg(target_os = "linux")]
const MANAGEMENT_BUDGET: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const CLEANUP_BUDGET: Duration = Duration::from_secs(5);

#[cfg_attr(windows, allow(dead_code))]
pub(crate) static JOBS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct ImportControl {
    state: Arc<Mutex<ImportState>>,
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    label: &'static str,
}

#[derive(Default, PartialEq, Eq)]
enum ImportState {
    #[default]
    Running,
    Cancelled,
    Publishing,
}

impl ImportControl {
    pub fn new() -> Self {
        Self::labelled("DOCX import")
    }

    pub fn labelled(label: &'static str) -> Self {
        Self {
            state: Arc::new(Mutex::new(ImportState::Running)),
            stop: None,
            label,
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_stop(label: &'static str, stop: Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ImportState::Running)),
            stop: Some(stop),
            label,
        }
    }

    pub fn label(&self) -> &'static str {
        self.label
    }

    pub fn cancel(&self) -> io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if *state == ImportState::Publishing {
            return Err(io::Error::other("The import has started publishing."));
        }
        *state = ImportState::Cancelled;
        Ok(())
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        if *self.state.lock().unwrap_or_else(|error| error.into_inner()) == ImportState::Cancelled
            || self
                .stop
                .as_ref()
                .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
        {
            return Err(cancelled(self.label));
        }
        Ok(())
    }

    pub(crate) fn begin_publication(&self) -> io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if *state == ImportState::Cancelled {
            return Err(cancelled(self.label));
        }
        *state = ImportState::Publishing;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct IsolatedJob {
    pub label: &'static str,
    pub unit_prefix: &'static str,
    pub input_name: &'static str,
    pub guest_input: &'static str,
    pub budget: Duration,
    pub script: String,
    pub binaries: Vec<(PathBuf, String)>,
    pub symlinks: Vec<(&'static str, &'static str)>,
    pub optional_dirs: Vec<(String, String)>,
    pub extra_env: Vec<(&'static str, &'static str)>,
}

pub(crate) fn missing_prerequisite(label: &str, tool: &str, package: &str) -> String {
    format!(
        "{label} needs {tool} from the {package} package. Install it and try again. The editor stays available."
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn pandoc_lua_runtime() -> Option<(PathBuf, String)> {
    let path = "/usr/share/lua/5.4/re.lua";
    let file = PathBuf::from(path);
    file.is_file().then(|| (file, path.into()))
}

pub(crate) fn tool_on_path(name: &str, package: &str, label: &str) -> io::Result<PathBuf> {
    #[cfg(windows)]
    let found = windows::find_tool(name);
    #[cfg(target_os = "linux")]
    let found = resolve_tool(name, env::var_os("PATH").as_deref());
    found.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            missing_prerequisite(label, name, package),
        )
    })
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn resolve_tool(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = path?;
    env::split_paths(path).find_map(|directory| {
        let candidate = directory.join(name);
        fs::metadata(&candidate)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|_| candidate)
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn systemd_user_ready(label: &str) -> io::Result<()> {
    let output = manager_command(label, &["is-system-running"], MANAGEMENT_BUDGET);
    if let Ok((_, stdout, _)) = &output {
        let state = String::from_utf8_lossy(stdout);
        if matches!(state.trim(), "running" | "degraded" | "starting") {
            return Ok(());
        }
    }
    let detail = match output {
        Ok((_, stdout, stderr)) => diagnostic_text(&stderr, &stdout),
        Err(error) => error.to_string(),
    };
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "{label} needs a systemd user manager to enforce its time and memory limits. {detail} Start the user manager and try again. The editor stays available."
        ),
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn run_isolated(
    bytes: &[u8],
    control: &ImportControl,
    bwrap: &Path,
    job: &IsolatedJob,
) -> io::Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    run_isolated_with_limit(bytes, control, bwrap, job, RESULT_LIMIT)
}

#[cfg(target_os = "linux")]
pub(crate) fn run_isolated_with_limit(
    bytes: &[u8],
    control: &ImportControl,
    bwrap: &Path,
    job: &IsolatedJob,
    output_limit: usize,
) -> io::Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    run_isolated_with_assets(bytes, None, control, bwrap, job, output_limit)
}

#[cfg(target_os = "linux")]
pub(crate) fn run_isolated_with_assets(
    bytes: &[u8],
    assets: Option<&BTreeMap<String, Vec<u8>>>,
    control: &ImportControl,
    bwrap: &Path,
    job: &IsolatedJob,
    output_limit: usize,
) -> io::Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    control.check()?;
    systemd_user_ready(job.label)?;
    let staging = PrivateInput::create(job.unit_prefix, job.input_name, bytes, &job.script)?;
    let asset_dir = if let Some(assets) = assets {
        let directory = staging.directory.join("assets");
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        write_tree(&directory, assets)?;
        Some(directory)
    } else {
        None
    };
    let args = sandbox_args(job, &staging.file, &staging.script, asset_dir.as_deref())?;
    let unit = format!(
        "{}-{}-{}.service",
        job.unit_prefix,
        std::process::id(),
        JOBS.fetch_add(1, Ordering::Relaxed)
    );
    let mut command = Command::new(tool_on_path("systemd-run", "systemd", job.label)?);
    command
        .args([
            "--user",
            "--collect",
            "--wait",
            "--pipe",
            "--quiet",
            "--service-type=exec",
            &format!("--unit={unit}"),
            "-p",
            "MemoryMax=512M",
            "-p",
            "CPUQuota=100%",
            "-p",
            "TasksMax=64",
            "-p",
            &format!("RuntimeMaxSec={}", job.budget.as_secs().max(1)),
            "-p",
            "TimeoutStopSec=1s",
            "-p",
            "KillMode=control-group",
            "--",
        ])
        .arg(bwrap)
        .args(args);
    control.check()?;
    let deadline = Instant::now() + job.budget;
    let mut child = spawn_piped(&mut command).map_err(|error| {
        io::Error::other(format!(
            "{} could not start the isolated converter: {error}",
            job.label
        ))
    })?;
    let result = collect_output(&mut child, deadline, output_limit, job.label, Some(control));
    let cleanup = if result.is_err() {
        stop_unit(job.label, &unit, &mut child)
    } else {
        confirm_stopped(job.label, &unit, MANAGEMENT_BUDGET)
    };
    if let Err(error) = cleanup {
        let path = staging.directory.clone();
        std::mem::forget(staging);
        return Err(io::Error::other(format!(
            "{error} Private input remains at {}.",
            path.display()
        )));
    }
    result
}

#[cfg(target_os = "linux")]
struct PrivateInput {
    directory: PathBuf,
    file: PathBuf,
    script: PathBuf,
}

#[cfg(target_os = "linux")]
impl PrivateInput {
    fn create(prefix: &str, name: &str, bytes: &[u8], script: &str) -> io::Result<Self> {
        let directory = env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            JOBS.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let stage = Self {
            file: directory.join(name),
            script: directory.join("extract.sh"),
            directory,
        };
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&stage.file)?;
        output.write_all(bytes)?;
        output.sync_all()?;
        // systemd expands ${...} in ExecStart. The script stays in a file so
        // substitutions, comments, and percent signs reach bash unchanged.
        let mut program = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(&stage.script)?;
        program.write_all(script.as_bytes())?;
        program.sync_all()?;
        Ok(stage)
    }
}

#[cfg(target_os = "linux")]
impl Drop for PrivateInput {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[cfg(target_os = "linux")]
fn sandbox_args(
    job: &IsolatedJob,
    input: &Path,
    script: &Path,
    assets: Option<&Path>,
) -> io::Result<Vec<String>> {
    let mut args = vec![
        "--unshare-all".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--clearenv".into(),
        "--setenv".into(),
        "HOME".into(),
        "/tmp/home".into(),
        "--setenv".into(),
        "LANG".into(),
        "C.UTF-8".into(),
        "--setenv".into(),
        "LC_ALL".into(),
        "C.UTF-8".into(),
        "--setenv".into(),
        "TMPDIR".into(),
        "/tmp/scratch".into(),
        "--setenv".into(),
        "PATH".into(),
        "/usr/bin".into(),
    ];
    for (name, value) in &job.extra_env {
        args.push("--setenv".into());
        args.push((*name).into());
        args.push((*value).into());
    }
    for (host, guest) in &job.binaries {
        args.push("--ro-bind".into());
        args.push(canonical(job.label, host)?.display().to_string());
        args.push(guest.clone());
    }
    for (target, link) in &job.symlinks {
        args.push("--symlink".into());
        args.push((*target).into());
        args.push((*link).into());
    }
    // Bind the host loader and library directories. Arch keeps the loader
    // at /usr/lib through /lib64; Debian and Ubuntu keep it on /lib64 and
    // the multiarch directory under /lib. A missing /lib64 still gets the
    // Arch symlink so the sandbox has one loader path.
    let mut bound_loader = false;
    for path in ["/usr/lib", "/usr/lib64", "/lib", "/lib64"] {
        if Path::new(path).is_dir() {
            args.extend([
                String::from("--ro-bind"),
                String::from(path),
                String::from(path),
            ]);
            if path.ends_with("lib64") {
                bound_loader = true;
            }
        }
    }
    if !bound_loader {
        args.extend([
            String::from("--symlink"),
            String::from("usr/lib"),
            String::from("/lib64"),
        ]);
    }
    args.extend([
        "--ro-bind".into(),
        canonical(job.label, input)?.display().to_string(),
        job.guest_input.into(),
        "--ro-bind".into(),
        canonical(job.label, script)?.display().to_string(),
        "/input/extract.sh".into(),
        "--dev".into(),
        "/dev".into(),
        "--proc".into(),
        "/proc".into(),
        "--size".into(),
        SCRATCH_BYTES.to_string(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--size".into(),
        RESULT_TMPFS.to_string(),
        "--tmpfs".into(),
        "/output".into(),
        "--dir".into(),
        "/tmp/home".into(),
        "--dir".into(),
        "/tmp/scratch".into(),
        "--chdir".into(),
        "/output".into(),
    ]);
    for (host, guest) in &job.optional_dirs {
        if fs::metadata(host)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
        {
            args.push("--ro-bind".into());
            args.push(host.clone());
            args.push(guest.clone());
        }
    }
    if let Some(assets) = assets {
        args.extend([
            "--ro-bind".into(),
            canonical(job.label, assets)?.display().to_string(),
            "/input/assets".into(),
        ]);
    }
    args.push("--".into());
    args.push("/usr/bin/bash".into());
    args.push("/input/extract.sh".into());
    Ok(args)
}

#[cfg(target_os = "linux")]
fn canonical(label: &str, path: &Path) -> io::Result<PathBuf> {
    crate::platform::canonicalize(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{label} could not resolve {}: {error}", path.display()),
        )
    })
}

#[cfg(target_os = "linux")]
fn spawn_piped(command: &mut Command) -> io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

#[cfg(target_os = "linux")]
type CommandOutput = (ExitStatus, Vec<u8>, Vec<u8>);

#[cfg(target_os = "linux")]
fn collect_output(
    child: &mut Child,
    deadline: Instant,
    output_limit: usize,
    label: &str,
    control: Option<&ImportControl>,
) -> io::Result<CommandOutput> {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let mut output = Vec::new();
    let mut diagnostics = Vec::new();
    loop {
        if let Some(control) = control {
            control.check()?;
        }
        if stdout.is_none() && stderr.is_none() {
            if let Some(status) = child.try_wait()? {
                return Ok((status, output, diagnostics));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(timed_out(label));
        }
        let mut pipes = [
            libc::pollfd {
                fd: stdout.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: stderr.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let wait = remaining.as_millis().clamp(1, 50) as i32;
        let ready = unsafe { libc::poll(pipes.as_mut_ptr(), pipes.len() as libc::nfds_t, wait) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if pipes[0].revents != 0 {
            consume_pipe(&mut stdout, &mut output, output_limit, "result")?;
        }
        if pipes[1].revents != 0 {
            consume_pipe(
                &mut stderr,
                &mut diagnostics,
                DIAGNOSTIC_LIMIT,
                "diagnostic",
            )?;
        }
    }
}

#[cfg(target_os = "linux")]
fn consume_pipe(
    pipe: &mut Option<impl Read>,
    output: &mut Vec<u8>,
    limit: usize,
    stream: &str,
) -> io::Result<()> {
    let Some(reader) = pipe else {
        return Ok(());
    };
    let mut buffer = [0; 32 * 1024];
    let count = reader.read(&mut buffer)?;
    if count == 0 {
        *pipe = None;
    } else if count > limit.saturating_sub(output.len()) {
        return Err(invalid(&format!(
            "The converter exceeded its {stream} limit. Nothing was published."
        )));
    } else {
        output.extend_from_slice(&buffer[..count]);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn read_result_tar(bytes: &[u8]) -> io::Result<BTreeMap<String, Vec<u8>>> {
    read_result_tar_with_limit(bytes, RESULT_LIMIT, RESULT_ENTRIES)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_result_tar_with_limit(
    bytes: &[u8],
    result_limit: usize,
    entry_limit: usize,
) -> io::Result<BTreeMap<String, Vec<u8>>> {
    let mut archive = Archive::new(io::Cursor::new(bytes));
    archive.set_preserve_permissions(false);
    archive.set_unpack_xattrs(false);
    let mut files = BTreeMap::new();
    let mut count = 0usize;
    let mut total = 0usize;
    for entry in archive
        .entries()
        .map_err(|_| invalid("The converter returned an unusable result."))?
    {
        let mut entry = entry.map_err(|_| invalid("The converter returned an unusable result."))?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            return Err(invalid(
                "The converter returned a link or special file. Nothing was published.",
            ));
        }
        let path = entry
            .path()
            .map_err(|_| invalid("The converter returned an unsafe path."))?
            .into_owned();
        let relative = normalize_result_path(&path)?;
        if files.contains_key(&relative) {
            return Err(invalid(
                "The converter returned a duplicate path. Nothing was published.",
            ));
        }
        let mut body = Vec::new();
        entry
            .by_ref()
            .take((result_limit + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| invalid("The converter returned an unusable result."))?;
        count += 1;
        total = total.saturating_add(body.len());
        if count > entry_limit || total > result_limit {
            return Err(invalid(
                "The converter exceeded the result entry or size limit. Nothing was published.",
            ));
        }
        files.insert(relative, body);
    }
    Ok(files)
}

fn normalize_result_path(path: &Path) -> io::Result<String> {
    let mut text = path
        .to_str()
        .ok_or_else(|| invalid("The converter returned a path that is not UTF-8."))?
        .to_string();
    while text.starts_with("./") {
        text = text[2..].to_string();
    }
    if text.is_empty() || text.starts_with('/') || text.contains('\\') || text.contains('\0') {
        return Err(invalid("The converter returned an unsafe path."));
    }
    for part in text.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid("The converter returned an unsafe path."));
        }
    }
    Ok(text)
}

#[cfg(target_os = "linux")]
fn manager_command(label: &str, args: &[&str], budget: Duration) -> io::Result<CommandOutput> {
    let mut command = Command::new(tool_on_path("systemctl", "systemd", label)?);
    command.arg("--user").args(args);
    let mut child = spawn_piped(&mut command)?;
    let result = collect_output(
        &mut child,
        Instant::now() + budget,
        DIAGNOSTIC_LIMIT,
        label,
        None,
    );
    if result.is_err() {
        let _ = child.kill();
        child.wait()?;
    }
    result
}

#[cfg(target_os = "linux")]
fn stop_unit(label: &str, unit: &str, launcher: &mut Child) -> io::Result<()> {
    let deadline = Instant::now() + CLEANUP_BUDGET;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let stopped = manager_command(label, &["stop", unit], remaining.min(MANAGEMENT_BUDGET));
        if launcher.try_wait()?.is_some() {
            return confirm_stopped(label, unit, MANAGEMENT_BUDGET);
        }
        if stopped.is_ok_and(|(status, _, _)| status.success()) {
            while Instant::now() < deadline {
                if launcher.try_wait()?.is_some() {
                    return confirm_stopped(label, unit, MANAGEMENT_BUDGET);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = launcher.kill();
    launcher.wait()?;
    Err(io::Error::other(format!(
        "Could not confirm converter unit {unit} stopped before the cleanup deadline."
    )))
}

#[cfg(target_os = "linux")]
fn confirm_stopped(label: &str, unit: &str, budget: Duration) -> io::Result<()> {
    let (status, stdout, stderr) = manager_command(
        label,
        &["show", "-p", "LoadState", "-p", "ActiveState", unit],
        budget,
    )?;
    let states = String::from_utf8_lossy(&stdout);
    if status.success()
        && states
            .lines()
            .any(|line| matches!(line, "ActiveState=inactive" | "ActiveState=failed"))
    {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Could not confirm converter unit {unit} stopped. {}",
        diagnostic_text(&stderr, &stdout)
    )))
}

pub(crate) fn diagnostic_text(stderr: &[u8], stdout: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stderr).trim().to_string();
    if text.is_empty() {
        text = String::from_utf8_lossy(stdout).trim().to_string();
    }
    let mut compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.len() > 2_000 {
        compact.truncate(compact.floor_char_boundary(2_000));
    }
    compact
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        write!(&mut text, "{byte:02x}").expect("hash text");
    }
    text
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn cancelled(label: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        format!("{label} was cancelled. Nothing was published."),
    )
}

fn timed_out(label: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!("{label} exceeded the 60 second limit and was stopped. Nothing was published."),
    )
}

pub(crate) fn write_tree(root: &Path, files: &BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    for (relative, bytes) in files {
        let path = checked_child(root, relative)?;
        if let Some(parent) = path.parent() {
            ensure_dirs(root, parent)?;
        }
        let mut file = crate::platform::open_with(
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644),
            &path,
            false,
            false,
        )?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    Ok(())
}

fn checked_child(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if relative.is_empty() || relative.starts_with('/') || relative.contains('\\') {
        return Err(invalid("The import result used an unsafe path."));
    }
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid("The import result used an unsafe path."));
        }
        path.push(part);
    }
    Ok(path)
}

fn ensure_dirs(root: &Path, directory: &Path) -> io::Result<()> {
    let relative = directory
        .strip_prefix(root)
        .map_err(|_| invalid("The import result escaped its folder."))?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("The import result escaped its folder."));
        };
        current.push(name);
        match open_dir(&current) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new().mode(0o755).create(&current)?;
                open_dir(&current)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn open_dir(path: &Path) -> io::Result<fs::File> {
    crate::platform::open_nofollow(path, true)
}
