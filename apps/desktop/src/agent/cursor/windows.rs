//! One Cursor CLI turn in a Windows AppContainer.
//!
//! The container can reach Cursor's API and the CLI install. It does not
//! receive the workspace, the user profile, or Offish chat transcripts.

use super::{Process, Run, auth::Material};
use crate::platform::windows::{
    self,
    sandbox::{
        self, CURSOR_CAPABILITY, Contained, Container, Launch, Limits, READ_EXECUTE, Stream,
    },
};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};

pub(super) fn launch(
    binary: &Path,
    home: &Path,
    material: &Material,
    run: &Run,
) -> io::Result<Box<dyn Process>> {
    if !binary.is_file() {
        return Err(io::Error::other(
            "The isolated Cursor executable could not run in its Windows AppContainer.",
        ));
    }
    let capability = sandbox::capability(CURSOR_CAPABILITY)?;
    if let Some(parent) = binary.parent() {
        if !sandbox::readable_by_packages(parent, capability)? {
            sandbox::grant(parent, capability, READ_EXECUTE)?;
        }
    }
    let _ = super::remove_private_file(&super::auth_file(home));
    let container = Container::create("cursor")?;
    if home.is_dir() {
        copy_tree(home, container.folder(), true)?;
    }
    let staged = super::stage_auth(container.folder(), material)?;
    let work = container.folder().join("work");
    let (program, args) = command(binary, &work, run);
    let folder = container.folder().to_owned();
    let env = [
        ("HOME", folder.as_os_str()),
        ("USERPROFILE", folder.as_os_str()),
        ("APPDATA", folder.as_os_str()),
        ("LOCALAPPDATA", folder.as_os_str()),
        ("AGENT_CLI_CREDENTIAL_STORE", OsStr::new("file")),
        ("CURSOR_AGENT_DISABLE_DEBUG_LOG", OsStr::new("1")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value.to_owned()))
    .collect::<Vec<_>>();
    let internet = windows::internet_client();
    let mut child = sandbox::spawn(
        &container,
        &Launch {
            program: &program,
            args: &args,
            env: &env,
            directory: &work,
            capabilities: &[capability, internet],
            stdin: if matches!(run, Run::Prompt { .. }) {
                Stream::Piped
            } else {
                Stream::Null
            },
            stdout: Stream::Piped,
            stderr: Stream::Piped,
            limits: Limits {
                processes: Some(64),
                ..Limits::default()
            },
        },
    )
    .map_err(|_| {
        io::Error::other(
            "The isolated Cursor executable could not run in its Windows AppContainer.",
        )
    })?;
    let stderr = Arc::new(Mutex::new(String::new()));
    let stderr_thread = child.stderr.take().map(|file| {
        let stderr = Arc::clone(&stderr);
        thread::spawn(move || collect_stderr(file, &stderr))
    });
    Ok(Box::new(WindowsProcess {
        container,
        child,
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
    /// Kept alive so its drop deletes the AppContainer profile.
    #[allow(dead_code)]
    container: Container,
    child: Contained,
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
        let _ = copy_tree(&self.folder, &self.persistent, true);
    }
}

impl Process for WindowsProcess {
    fn kill(&mut self) {
        self.child.kill();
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
        let code = self.child.wait();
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
        self.child.kill();
        let _ = self.child.wait();
        self.finish_stderr();
        self.copy_back();
    }
}

fn command(binary: &Path, work: &Path, run: &Run) -> (PathBuf, Vec<OsString>) {
    let mut args = super::arguments(work, run);
    if binary
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd"))
    {
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32")
            .join("cmd.exe");
        let mut command = vec![
            OsString::from("/d"),
            OsString::from("/c"),
            binary.as_os_str().to_owned(),
        ];
        command.append(&mut args);
        (system, command)
    } else {
        (binary.to_owned(), args)
    }
}

fn collect_stderr(file: fs::File, output: &Mutex<String>) {
    let mut bytes = Vec::new();
    let _ = file.take(8192).read_to_end(&mut bytes);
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

fn copy_tree(from: &Path, to: &Path, skip_auth: bool) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if skip_auth && name == "auth.json" {
            continue;
        }
        let target = to.join(&name);
        if meta.is_dir() {
            copy_tree(&entry.path(), &target, skip_auth)?;
        } else if meta.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
