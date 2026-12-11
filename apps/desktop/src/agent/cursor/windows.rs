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
    ffi::OsString,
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
    let capabilities = cursor_capabilities(capability)?;
    if let Some(parent) = binary.parent() {
        if !sandbox::readable_by_packages(parent, capability)? {
            sandbox::grant(parent, capability, READ_EXECUTE)?;
        }
        // Node queries every ancestor of an absolute path. Grant attribute
        // reads on the profile directories the user owns. The drive root is
        // not one of them: Windows refuses the volume-root capability for
        // this container, and a normal user cannot change C:\.
        open_profile_ancestors(parent, capability)?;
    }
    let _ = super::remove_private_file(&super::auth_file(home));
    let container = Container::create("cursor")?;
    if home.is_dir() {
        copy_tree(home, container.folder(), true)?;
    }
    open_profile_ancestors(container.folder(), capability)?;
    let staged = super::stage_auth(container.folder(), material)?;
    let work = container.folder().join("work");
    let (program, args) = command(binary, &work, run);
    let folder = container.folder().to_owned();
    let env = process_env(&folder);
    let mut child = sandbox::spawn(
        &container,
        &Launch {
            program: &program,
            args: &args,
            env: &env,
            directory: &work,
            capabilities: &capabilities,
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

fn cursor_capabilities(cursor: &'static windows::Sid) -> io::Result<Vec<&'static windows::Sid>> {
    Ok(vec![cursor, windows::internet_client()])
}

fn process_env(folder: &Path) -> Vec<(OsString, OsString)> {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    [
        ("HOME", folder.as_os_str().to_owned()),
        ("USERPROFILE", folder.as_os_str().to_owned()),
        ("APPDATA", folder.as_os_str().to_owned()),
        ("LOCALAPPDATA", folder.as_os_str().to_owned()),
        ("SystemRoot", system.clone()),
        ("SYSTEMROOT", system),
        ("AGENT_CLI_CREDENTIAL_STORE", OsString::from("file")),
        ("CURSOR_AGENT_DISABLE_DEBUG_LOG", OsString::from("1")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

/// Attribute reads for profile directories on the way to `path`.
///
/// The profile directory itself is left unchanged. Changing its access list
/// can stall, and Windows already lets the user-profile capability traverse it.
fn open_profile_ancestors(path: &Path, capability: &windows::Sid) -> io::Result<()> {
    let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) else {
        return Ok(());
    };
    let mut current = path.to_owned();
    loop {
        if !under_profile(&current, &profile)
            || current
                .as_os_str()
                .eq_ignore_ascii_case(profile.as_os_str())
        {
            break;
        }
        if !sandbox::readable_by_packages(&current, capability)? {
            sandbox::grant_attributes(&current, capability)?;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent.to_owned();
    }
    Ok(())
}

fn under_profile(path: &Path, profile: &Path) -> bool {
    let path = path.as_os_str().to_string_lossy();
    let profile = profile.as_os_str().to_string_lossy();
    path.len() >= profile.len()
        && path.as_bytes()[..profile.len()].eq_ignore_ascii_case(profile.as_bytes())
        && (path.len() == profile.len()
            || matches!(path.as_bytes().get(profile.len()), Some(b'\\' | b'/')))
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
}
