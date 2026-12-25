//! One Cursor CLI turn on Windows.
//!
//! The published CLI is Node. Node checks that the drive root exists before
//! it loads, and an AppContainer is not allowed to see that root. The process
//! runs as the user in a kill-on-close job instead. Its home, profile, and
//! temporary directories are a private folder that is deleted with the job.
//! The environment does not include the real profile or the user `PATH`.
//! Codex stays in its AppContainer.

use super::{Process, Run, auth::Material};
use crate::platform::windows::{
    self as platform, MetadataExt,
    process::{self, Job},
    sandbox::{
        self, CURSOR_CAPABILITY, Contained, Container, INTERNET_CAPABILITY,
        Launch as SandboxLaunch, Limits, Stream,
    },
    workspace::ViewGuard,
};
use std::os::windows::fs::MetadataExt as WindowsMetadataExt;
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) fn launch(
    binary: &Path,
    home: &Path,
    material: &Material,
    run: &Run,
) -> io::Result<Box<dyn Process>> {
    if !binary.is_file() {
        return Err(io::Error::other(
            "The Cursor executable could not be started.",
        ));
    }
    let _ = super::remove_private_file(&super::auth_file(home));
    let container = Container::create("cursor")?;
    prepare_home(&container)?;
    if home.is_dir() {
        copy_tree(home, container.folder())?;
    }
    let staged = super::stage_auth(container.folder(), material)?;
    let work = container.folder().join("work");
    fs::create_dir_all(&work)?;
    let (program, args) = command(binary, &work, run)?;
    let folder = container.folder().to_owned();
    let env = process_env(&folder);
    let (mut child, job) = spawn_cli(
        &program,
        &args,
        &env,
        &work,
        matches!(run, Run::Prompt { .. }),
    )?;
    let stderr = Arc::new(Mutex::new(String::new()));
    let stderr_thread = child.stderr.take().map(|file| {
        let stderr = Arc::clone(&stderr);
        thread::spawn(move || collect_stderr(file, &stderr))
    });
    Ok(Box::new(WindowsProcess {
        container,
        child,
        job,
        stderr,
        stderr_thread,
        previous_refresh: material.refresh.clone(),
        persistent: home.to_owned(),
        copied: false,
        folder,
        staged: Some(staged),
    }))
}

struct WindowsProcess {
    /// Kept alive so its drop deletes the private home.
    #[allow(dead_code)]
    container: Container,
    child: Child,
    job: Job,
    stderr: Arc<Mutex<String>>,
    stderr_thread: Option<JoinHandle<()>>,
    previous_refresh: String,
    persistent: PathBuf,
    copied: bool,
    folder: PathBuf,
    staged: Option<super::StagedAuth>,
}

impl WindowsProcess {
    fn finish_stderr(&mut self) {
        if let Some(thread) = self.stderr_thread.take() {
            let _ = thread.join();
        }
    }

    fn copy_back(&mut self) {
        if self.copied {
            return;
        }
        self.copied = true;
        self.staged.take();
        let _ = super::remove_private_file(&super::auth_file(&self.folder));
        let _ = copy_tree(&self.folder, &self.persistent);
    }
}

impl Process for WindowsProcess {
    fn kill(&mut self) {
        self.job.terminate();
        let _ = self.child.kill();
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.child
            .stdin
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Write + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        Ok(self
            .child
            .try_wait()?
            .map(|status| status.code().unwrap_or(-1)))
    }

    fn wait(&mut self) -> io::Result<i32> {
        let code = self.child.wait().map(|status| status.code().unwrap_or(-1));
        self.finish_stderr();
        code
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .stdout
            .take()
            .map(|file| Box::new(file) as Box<dyn Read + Send>)
    }

    fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default()
    }

    fn rotated(&self) -> Option<(String, String)> {
        read_rotation(&super::auth_file(&self.folder), &self.previous_refresh)
    }

    fn scrub(&mut self) {
        self.copy_back();
    }
}

impl Drop for WindowsProcess {
    fn drop(&mut self) {
        self.job.terminate();
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.finish_stderr();
        self.copy_back();
    }
}

fn prepare_home(container: &Container) -> io::Result<()> {
    sandbox::grant(container.folder(), container.sid(), 0x001F_01FF)?;
    sandbox::set_label(container.folder(), true)
}

fn process_env(folder: &Path) -> Vec<(OsString, OsString)> {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let drive = std::env::var_os("SystemDrive").unwrap_or_else(|| OsString::from("C:"));
    let path = PathBuf::from(&system).join("System32");
    let folder = folder.as_os_str().to_owned();
    [
        ("HOME", folder.clone()),
        ("USERPROFILE", folder.clone()),
        ("APPDATA", folder.clone()),
        ("LOCALAPPDATA", folder.clone()),
        ("TEMP", folder.clone()),
        ("TMP", folder),
        ("SystemRoot", system.clone()),
        ("windir", system),
        ("SystemDrive", drive),
        ("PATH", path.as_os_str().to_owned()),
        ("PATHEXT", OsString::from(".COM;.EXE;.BAT;.CMD")),
        ("AGENT_CLI_CREDENTIAL_STORE", OsString::from("file")),
        ("CURSOR_AGENT_DISABLE_DEBUG_LOG", OsString::from("1")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

fn spawn_cli(
    program: &Path,
    args: &[OsString],
    env: &[(OsString, OsString)],
    directory: &Path,
    piped_stdin: bool,
) -> io::Result<(Child, Job)> {
    let mut command = Command::new(program);
    command.args(args);
    command.current_dir(directory);
    command.env_clear();
    command.envs(env.iter().map(|(name, value)| (name, value)));
    command.stdin(if piped_stdin {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    process::spawn_in_job(&mut command).map_err(|error| {
        io::Error::other(format!(
            "The Cursor executable could not be started. {error}"
        ))
    })
}

fn command(binary: &Path, work: &Path, run: &Run) -> io::Result<(PathBuf, Vec<OsString>)> {
    let mut args = super::arguments(work, run);
    if binary
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Ok((binary.to_owned(), args));
    }
    // Use the installed package's Node entry point for the official launcher.
    // Avoid passing options or paths through a command interpreter.
    if binary
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cursor-agent.cmd"))
        && let Some((node, script)) = node_entry(binary)
    {
        args.insert(0, script);
        return Ok((node, args));
    }
    Err(io::Error::other(
        "Offish could not find the Cursor CLI executable or its Node entry point. Reinstall Cursor CLI or set OFFISH_CURSOR_BINARY to its executable.",
    ))
}

/// `node.exe` and `index.js` beside the launcher, or in its newest version folder.
fn node_entry(binary: &Path) -> Option<(PathBuf, OsString)> {
    let directory = binary.parent()?;
    node_in(directory).or_else(|| newest_version(directory))
}

pub(super) fn node_entry_paths(directory: &Path) -> Option<(PathBuf, OsString)> {
    node_in(directory).or_else(|| newest_version(directory))
}

fn node_in(directory: &Path) -> Option<(PathBuf, OsString)> {
    let node = directory.join("node.exe");
    let script = directory.join("index.js");
    (node.is_file() && script.is_file()).then(|| (node, script.as_os_str().to_owned()))
}

fn newest_version(directory: &Path) -> Option<(PathBuf, OsString)> {
    let mut best: Option<(super::CliVersion, PathBuf)> = None;
    for entry in fs::read_dir(directory.join("versions")).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(version) = super::parse_cli_version(name) else {
            continue;
        };
        let path = entry.path();
        if node_in(&path).is_none() {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| version > *current) {
            best = Some((version, path));
        }
    }
    best.and_then(|(_, path)| node_in(&path))
}

fn collect_stderr(mut pipe: impl Read, output: &Mutex<String>) {
    let mut bytes = Vec::new();
    let _ = (&mut pipe).take(8192).read_to_end(&mut bytes);
    // Keep draining even when the retained diagnostic reaches its cap.
    let _ = io::copy(&mut pipe, &mut io::sink());
    let text: String = bytes
        .into_iter()
        .map(|byte| {
            if byte.is_ascii_graphic() || byte == b' ' || byte == b'\n' {
                byte as char
            } else {
                ' '
            }
        })
        .collect();
    if let Ok(mut slot) = output.lock() {
        *slot = text;
    }
}

fn read_rotation(path: &Path, previous: &str) -> Option<(String, String)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let access = value.get("accessToken")?.as_str()?.to_owned();
    let refresh = value.get("refreshToken")?.as_str()?.to_owned();
    (refresh != previous && super::auth::valid_token(&access) && super::auth::valid_token(&refresh))
        .then_some((access, refresh))
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let name = entry.file_name();
        let meta = fs::symlink_metadata(&source)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || name.eq_ignore_ascii_case("auth.json")
        {
            continue;
        }
        let target = to.join(&name);
        match platform::lstat_path(&target) {
            Ok(existing)
                if existing.attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    || existing.is_dir() != meta.is_dir()
                    || (!existing.is_dir() && existing.nlink() != 1) =>
            {
                continue;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if meta.is_dir() {
                    fs::create_dir(&target)?;
                }
            }
            Err(error) => return Err(error),
        }
        if meta.is_dir() {
            copy_tree(&source, &target)?;
        } else if meta.is_file() && platform::lstat_path(&source)?.nlink() == 1 {
            fs::copy(source, target)?;
        }
    }
    Ok(())
}

struct WorkspaceCli {
    directory: PathBuf,
    _cleanup: crate::agent::workspace::CopyCleanup,
}

impl WorkspaceCli {
    fn stage(package: &Path) -> io::Result<Self> {
        let directory = crate::agent::workspace::private_dir("offish-cursor-runtime")?;
        let cleanup = crate::agent::workspace::CopyCleanup::start(&directory)?;
        copy_tree(package, &directory)?;
        if node_in(&directory).is_none() {
            return Err(io::Error::other(
                "The staged Cursor CLI Node package is incomplete.",
            ));
        }
        let capability = sandbox::capability(CURSOR_CAPABILITY)?;
        sandbox::grant(&directory, capability, sandbox::READ_EXECUTE)?;
        Ok(Self {
            directory,
            _cleanup: cleanup,
        })
    }

    fn program(&self) -> PathBuf {
        self.directory.join("node.exe")
    }

    fn arguments(&self, arguments: Vec<OsString>) -> Vec<OsString> {
        let mut args = vec![
            OsString::from("--preserve-symlinks"),
            OsString::from("--preserve-symlinks-main"),
            self.directory.join("index.js").into_os_string(),
        ];
        args.extend(arguments);
        args
    }
}

#[cfg(test)]
pub(in crate::agent) fn contained_cli_version(binary: &Path) -> io::Result<String> {
    let package = super::workspace::distribution(binary)?;
    let runtime = WorkspaceCli::stage(&package)?;
    let container = Container::create("cursor-startup")?;
    prepare_home(&container)?;
    let capability = sandbox::capability(CURSOR_CAPABILITY)?;
    let node = runtime.program();
    run_startup_probe(
        &container,
        &node,
        &[
            OsString::from("-e"),
            OsString::from("process.stdout.write('ok')"),
        ],
        capability,
        "Node startup",
        |output| output == b"ok",
    )?;
    run_startup_probe(
        &container,
        &node,
        &runtime.arguments(vec![
            OsString::from("--disable-auto-update"),
            OsString::from("--version"),
        ]),
        capability,
        "Cursor version",
        |output| super::cli_version_supported(&String::from_utf8_lossy(output)),
    )
}

#[cfg(test)]
fn run_startup_probe(
    container: &Container,
    program: &Path,
    args: &[OsString],
    capability: &platform::Sid,
    step: &str,
    valid: impl FnOnce(&[u8]) -> bool,
) -> io::Result<String> {
    use std::time::{Duration, Instant};

    let env = process_env(container.folder());
    let mut child = sandbox::spawn(
        container,
        &SandboxLaunch {
            program,
            args,
            env: &env,
            directory: container.folder(),
            capabilities: &[capability],
            stdin: Stream::Null,
            stdout: Stream::Piped,
            stderr: Stream::Null,
            limits: Limits {
                processes: Some(8),
                ..Limits::default()
            },
        },
    )
    .map_err(|error| io::Error::other(format!("{step} could not start: {error}")))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut pipe = process::PolledReader::new(child.stdout.take().expect("piped stdout"));
    let mut output = Vec::new();
    let mut eof = false;
    loop {
        if !eof {
            let mut chunk = [0; 1024];
            match pipe.read(&mut chunk) {
                Ok(0) => eof = true,
                Ok(count) if output.len() + count <= 8192 => {
                    output.extend_from_slice(&chunk[..count])
                }
                Ok(_) => {
                    return Err(io::Error::other(format!(
                        "{step} produced too much output."
                    )));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
        if eof && let Some(code) = child.try_wait()? {
            child.drain_workspace_until(deadline + Duration::from_secs(2))?;
            if code != 0 {
                return Err(io::Error::other(format!("{step} exited with code {code}.")));
            }
            if !valid(&output) {
                return Err(io::Error::other(format!(
                    "{step} produced unexpected output."
                )));
            }
            return Ok(String::from_utf8_lossy(&output).trim().to_owned());
        }
        if Instant::now() >= deadline {
            child.drain_workspace_until(deadline + Duration::from_secs(2))?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{step} timed out inside AppContainer."),
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Native workspace launch. The process starts inside an AppContainer with
/// access only to the private view, the CLI package and the container home.
pub(super) fn launch_workspace(
    home: &Path,
    material: &Material,
    run: &Run,
) -> io::Result<Box<dyn Process>> {
    let Run::Workspace(launch) = run else {
        return Err(io::Error::other(
            "The Cursor native workspace launcher received a mediated turn.",
        ));
    };
    let _ = super::remove_private_file(&super::auth_file(home));
    let container = Container::create("cursor-workspace")?;
    prepare_home(&container)?;
    if home.is_dir() {
        copy_tree(home, container.folder())?;
    }
    let staged = super::stage_auth(container.folder(), material)?;
    let runtime = WorkspaceCli::stage(&launch.package)?;
    let program = runtime.program();
    let args = runtime.arguments(super::workspace::arguments(launch));
    let cursor = sandbox::capability(CURSOR_CAPABILITY)?;
    let view = ViewGuard::apply(
        &launch.tree,
        container.sid(),
        launch.mode == super::Mode::Edit,
    )?;
    let internet = sandbox::capability(INTERNET_CAPABILITY)?;
    let folder = container.folder().to_owned();
    let env = process_env(&folder);
    let contained = sandbox::spawn(
        &container,
        &SandboxLaunch {
            program: &program,
            args: &args,
            env: &env,
            directory: &launch.tree,
            capabilities: &[cursor, internet],
            stdin: Stream::Piped,
            stdout: Stream::Piped,
            stderr: Stream::Piped,
            limits: Limits {
                processes: Some(32),
                ..Limits::default()
            },
        },
    )?;
    let stderr = Arc::new(Mutex::new(String::new()));
    let mut contained = contained;
    let stderr_thread = contained.stderr.take().map(|file| {
        let stderr = Arc::clone(&stderr);
        thread::spawn(move || collect_stderr(file, &stderr))
    });
    Ok(Box::new(ContainedCursor {
        child: contained,
        _runtime: runtime,
        container,
        view,
        stderr,
        stderr_thread,
        previous_refresh: material.refresh.clone(),
        folder,
        staged: Some(staged),
    }))
}

struct ContainedCursor {
    child: Contained,
    _runtime: WorkspaceCli,
    container: Container,
    view: ViewGuard,
    stderr: Arc<Mutex<String>>,
    stderr_thread: Option<JoinHandle<()>>,
    previous_refresh: String,
    folder: PathBuf,
    staged: Option<super::StagedAuth>,
}

impl ContainedCursor {
    fn finish_stderr(&mut self) {
        if let Some(thread) = self.stderr_thread.take() {
            let _ = thread.join();
        }
    }
}

impl Process for ContainedCursor {
    fn kill(&mut self) {
        self.child.kill();
    }

    fn stop_and_drain(&mut self) -> io::Result<()> {
        let result = self.child.drain_workspace();
        if result.is_err() {
            self.child.kill();
        }
        result
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.child
            .stdin
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Write + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.child.try_wait()
    }

    fn wait(&mut self) -> io::Result<i32> {
        loop {
            if let Some(code) = self.child.try_wait()? {
                self.finish_stderr();
                return Ok(code);
            }
            thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .stdout
            .take()
            .map(|file| Box::new(file) as Box<dyn Read + Send>)
    }

    fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default()
    }

    fn rotated(&self) -> Option<(String, String)> {
        read_rotation(&super::auth_file(&self.folder), &self.previous_refresh)
    }

    fn scrub(&mut self) {
        self.staged.take();
        let _ = super::remove_private_file(&super::auth_file(&self.folder));
    }
}

impl Drop for ContainedCursor {
    fn drop(&mut self) {
        self.child.kill();
        self.finish_stderr();
        self.scrub();
        let _ = &self.container;
        let _ = &self.view;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_resolves_node_in_the_newest_version_folder() {
        let root = std::env::temp_dir().join(format!("offish-cursor-node-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let versions = root.join("versions");
        fs::create_dir_all(versions.join("2026.12.04-3564be9")).unwrap();
        fs::create_dir_all(versions.join("2026.12.10-bbb5732")).unwrap();
        fs::write(versions.join("2026.12.04-3564be9").join("node.exe"), b"old").unwrap();
        fs::write(versions.join("2026.12.04-3564be9").join("index.js"), b"old").unwrap();
        fs::write(versions.join("2026.12.10-bbb5732").join("node.exe"), b"new").unwrap();
        fs::write(versions.join("2026.12.10-bbb5732").join("index.js"), b"new").unwrap();
        fs::write(root.join("cursor-agent.cmd"), b"@echo off").unwrap();
        let (node, args) = command(&root.join("cursor-agent.cmd"), &root, &Run::Version).unwrap();
        let script = &args[0];
        let exe = root.join("cursor-agent.exe");
        let (program, args) = command(&exe, &root, &Run::Version).unwrap();
        assert_eq!(program, exe);
        assert_eq!(args, [OsString::from("--version")]);
        assert!(command(&root.join("custom.cmd"), &root, &Run::Version).is_err());
        assert_eq!(node, versions.join("2026.12.10-bbb5732").join("node.exe"));
        assert_eq!(
            script.as_os_str(),
            versions
                .join("2026.12.10-bbb5732")
                .join("index.js")
                .as_os_str()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_back_skips_credentials_and_linked_destinations() {
        let root = super::super::TemporaryHome(super::super::tempfile_home().unwrap());
        let source = root.0.join("source");
        let destination = root.0.join("destination");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(source.join("AUTH.JSON"), b"credential").unwrap();
        fs::write(source.join("linked"), b"replacement").unwrap();
        fs::write(source.join("session"), b"session data").unwrap();
        let outside = root.0.join("outside");
        fs::write(&outside, b"original").unwrap();
        fs::hard_link(&outside, destination.join("linked")).unwrap();

        copy_tree(&source, &destination).unwrap();

        assert!(!destination.join("auth.json").exists());
        assert_eq!(fs::read(outside).unwrap(), b"original");
        assert_eq!(
            fs::read(destination.join("session")).unwrap(),
            b"session data"
        );
    }

    #[test]
    fn installed_cli_prints_a_version_as_the_user() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let binary = PathBuf::from(local)
            .join("cursor-agent")
            .join("cursor-agent.cmd");
        if !binary.is_file() {
            return;
        }
        super::super::verify_version(&binary, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    }
}
