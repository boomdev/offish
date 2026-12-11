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
    process::{self, Job},
    sandbox::Container,
};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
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
            "The Cursor executable could not be started.",
        ));
    }
    let _ = super::remove_private_file(&super::auth_file(home));
    let container = Container::create("cursor")?;
    if home.is_dir() {
        copy_tree(home, container.folder(), true)?;
    }
    let staged = super::stage_auth(container.folder(), material)?;
    let work = container.folder().join("work");
    fs::create_dir_all(&work)?;
    let (program, args) = command(binary, &work, run);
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
        let _ = copy_tree(&self.folder, &self.persistent, true);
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
        ("SYSTEMROOT", system.clone()),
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

fn command(binary: &Path, work: &Path, run: &Run) -> (PathBuf, Vec<OsString>) {
    let mut args = super::arguments(work, run);
    // The published launcher is a cmd script that starts PowerShell.
    // AppContainer refuses that start. The package also ships node.exe.
    if let Some((node, script)) = node_entry(binary) {
        args.insert(0, script);
        return (node, args);
    }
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

/// `node.exe` and `index.js` beside the launcher, or in its newest version folder.
fn node_entry(binary: &Path) -> Option<(PathBuf, OsString)> {
    let directory = binary.parent()?;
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

fn collect_stderr(pipe: impl Read, output: &Mutex<String>) {
    let mut bytes = Vec::new();
    let _ = pipe.take(8192).read_to_end(&mut bytes);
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
        let (node, script) = node_entry(&root.join("cursor-agent.cmd")).unwrap();
        assert_eq!(node, versions.join("2026.12.10-bbb5732").join("node.exe"));
        assert_eq!(
            script,
            versions
                .join("2026.12.10-bbb5732")
                .join("index.js")
                .as_os_str()
        );
        let _ = fs::remove_dir_all(&root);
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
        let work = std::env::temp_dir().join(format!("offish-cursor-ver-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).unwrap();
        let (program, args) = command(&binary, &work, &Run::Version);
        let env = process_env(&work);
        let (mut child, _job) = spawn_cli(&program, &args, &env, &work, false).unwrap();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_thread = thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = stdout_pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let stderr_thread = thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = stderr_pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let code = child.wait().unwrap().code().unwrap_or(-1);
        let stdout = stdout_thread.join().unwrap();
        let stderr = stderr_thread.join().unwrap();
        let _ = fs::remove_dir_all(&work);
        assert!(
            code == 0 && super::super::supported_cli(&stdout),
            "code {code}\nprogram {}\nstdout {stdout}\nstderr {stderr}",
            program.display()
        );
    }
}
