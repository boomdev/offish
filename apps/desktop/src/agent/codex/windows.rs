//! The Codex app-server in a per-turn AppContainer.
//!
//! Codex and the relay launcher run from copies in the Offish runtime
//! directory, readable only through the Offish runtime capability. The
//! container's own storage is the Codex home, deleted after the turn.

use super::relay;
use crate::platform::{
    self,
    windows::sandbox::{self, Contained, Container, Launch, Limits, RUNTIME_CAPABILITY, Stream},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

const LAUNCHER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/codex-relay-launcher.exe"));
pub(super) const PROCESS_LIMIT: u32 = 32;

/// A command for one sandboxed run with the same builder calls as `Command`.
pub(in crate::agent) struct Sandbox {
    container: Arc<Container>,
    program: PathBuf,
    args: Vec<OsString>,
    pub(super) env: Vec<(OsString, OsString)>,
    state: Option<PathBuf>,
    directory: PathBuf,
    view: Option<crate::platform::windows::workspace::ViewGuard>,
}

impl Sandbox {
    pub fn arg(&mut self, argument: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(argument.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(&mut self, arguments: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for argument in arguments {
            self.arg(argument);
        }
        self
    }

    pub fn env(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        let name = name.as_ref().to_owned();
        self.env
            .retain(|(existing, _)| !existing.eq_ignore_ascii_case(&name));
        self.env.push((name, value.as_ref().to_owned()));
        self
    }

    pub(super) fn spawn(&mut self) -> io::Result<Contained> {
        let capability = sandbox::capability(RUNTIME_CAPABILITY)?;
        sandbox::spawn(
            &self.container,
            &Launch {
                program: &self.program,
                args: &self.args,
                env: &self.env,
                directory: &self.directory,
                capabilities: &[capability],
                stdin: Stream::Piped,
                stdout: Stream::Piped,
                stderr: Stream::Null,
                limits: Limits {
                    processes: Some(PROCESS_LIMIT),
                    ..Limits::default()
                },
            },
        )
    }
}

impl Sandbox {
    pub(super) fn workspace(&mut self, view: &Path, writable: bool) -> io::Result<()> {
        self.view = Some(crate::platform::windows::workspace::ViewGuard::apply(
            view,
            self.container.sid(),
            writable,
        )?);
        self.directory = view.to_owned();
        Ok(())
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Some(state) = &self.state {
            let _ = sandbox::set_access(state, &[], true);
            let _ = sandbox::set_label(state, false);
        }
        drop(self.view.take());
    }
}

pub(super) fn sandbox(
    binary: &Path,
    relay: Option<&relay::Relay>,
    state: Option<&Path>,
) -> io::Result<Sandbox> {
    let unavailable = |_| io::Error::other("Could not prepare the Codex AppContainer sandbox.");
    let runtime = runtime_dir().map_err(unavailable)?;
    let codex = install_binary(&runtime, binary).map_err(unavailable)?;
    let container = match relay {
        Some(relay) => relay.container.clone(),
        None => Arc::new(Container::create("codex").map_err(unavailable)?),
    };
    let home = container.folder().to_path_buf();
    let temp = home.join("temp");
    fs::create_dir_all(&temp).map_err(unavailable)?;
    let codex_home = match state {
        Some(state) => state.to_path_buf(),
        None => {
            let directory = home.join("codex");
            fs::create_dir_all(&directory).map_err(unavailable)?;
            directory
        }
    };
    // AppContainer processes cannot write medium-integrity storage, and Codex
    // 0.180 treats a failed CODEX_HOME canonicalize as fatal for App Server.
    for directory in [&home, &temp, &codex_home] {
        sandbox::set_access(
            directory,
            &[sandbox::allow(container.sid(), "FA", true).map_err(unavailable)?],
            true,
        )
        .map_err(unavailable)?;
        sandbox::set_label(directory, true).map_err(unavailable)?;
    }
    let mut command = Sandbox {
        container,
        program: codex.clone(),
        args: Vec::new(),
        env: Vec::new(),
        state: None,
        directory: home.clone(),
        view: None,
    };
    if let Some(state) = state {
        command.state = Some(state.to_path_buf());
    }
    for name in ["SystemRoot", "SystemDrive", "windir"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("APPDATA", &home)
        .env("LOCALAPPDATA", &home)
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("CODEX_HOME", &codex_home)
        .env("CODEX_SQLITE_HOME", &codex_home)
        .env("PATH", &runtime);
    if let Some(relay) = relay {
        command.program = install_launcher(&runtime).map_err(unavailable)?;
        command
            .env("OFFISH_RELAY_ACCEPTS", relay.policy.wire())
            .env("OFFISH_RELAY_PIPE", &relay.pipe)
            .env("OFFISH_RELAY_PROGRAM", &codex);
    }
    Ok(command)
}

fn runtime_dir() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("The local application data folder is unavailable."))?;
    let directory = base.join("org.offish.desktop").join("runtime");
    platform::create_private_dir(&directory, true)?;
    if !platform::private_path(&directory)? {
        return Err(io::Error::other(
            "The Offish runtime folder is not private.",
        ));
    }
    Ok(directory)
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Copy the resolved Codex executable where the container can execute it.
/// The copy is keyed by the source path, size and modification time.
fn install_binary(runtime: &Path, binary: &Path) -> io::Result<PathBuf> {
    let metadata = fs::metadata(binary)?;
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let key = digest(&[
        binary.as_os_str().as_encoded_bytes(),
        &metadata.len().to_le_bytes(),
        &modified.to_le_bytes(),
    ]);
    let installed = place(runtime, "codex", &key, |file| {
        io::copy(&mut File::open(binary)?, file).map(|_| ())
    })?;
    install_helpers(runtime, binary)?;
    Ok(installed)
}

/// App Server resolves `codex-code-mode-host.exe` beside the launched binary.
fn install_helpers(runtime: &Path, binary: &Path) -> io::Result<()> {
    let Some(directory) = binary.parent() else {
        return Ok(());
    };
    for name in ["codex-code-mode-host.exe", "codex-exec-server.exe"] {
        let source = directory.join(name);
        let Some(source) = native_executable(&source) else {
            continue;
        };
        let target = runtime.join(name);
        if fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_file())
            && fs::metadata(&source)?.len() == fs::metadata(&target)?.len()
        {
            grant_runtime_file(&target)?;
            continue;
        }
        let staging = runtime.join(format!(".{name}.{}.pending", std::process::id()));
        let result = (|| {
            io::copy(&mut File::open(&source)?, &mut File::create(&staging)?)?;
            grant_runtime_file(&staging)?;
            match fs::rename(&staging, &target) {
                Err(_) if target.is_file() => Ok(()),
                result => result,
            }
        })();
        if result.is_err() {
            let _ = fs::remove_file(&staging);
        }
        result?;
        grant_runtime_file(&target)?;
    }
    Ok(())
}

fn grant_runtime_file(path: &Path) -> io::Result<()> {
    let capability = sandbox::capability(RUNTIME_CAPABILITY)?;
    sandbox::set_access(path, &[sandbox::allow(capability, "GRGX", false)?], false)
}

fn install_launcher(runtime: &Path) -> io::Result<PathBuf> {
    let key = digest(&[LAUNCHER]);
    place(runtime, "launcher", &key, |file| {
        io::Write::write_all(file, LAUNCHER)
    })
}

fn place(
    runtime: &Path,
    stem: &str,
    key: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let target = runtime.join(format!("{stem}-{key}.exe"));
    if fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(target);
    }
    let staging = runtime.join(format!(".{stem}-{key}.{}.pending", std::process::id()));
    let result = (|| {
        let mut file = File::create(&staging)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        let capability = sandbox::capability(RUNTIME_CAPABILITY)?;
        sandbox::set_access(
            &staging,
            &[sandbox::allow(capability, "GRGX", false)?],
            false,
        )?;
        match fs::rename(&staging, &target) {
            Err(_) if target.is_file() => Ok(()),
            result => result,
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staging);
        return result.map(|()| target);
    }
    if let Ok(entries) = fs::read_dir(runtime) {
        let prefix = format!("{stem}-");
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&prefix) && entry.path() != target {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(target)
}

/// Executables Offish may resolve as Codex: an absolute, regular PE file.
pub(super) fn native_executable(path: &Path) -> Option<PathBuf> {
    use std::io::Read;
    if !path.is_absolute() {
        return None;
    }
    let path = platform::canonicalize(path).ok()?;
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file()
        || !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        || path
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("mise"))
    {
        return None;
    }
    let mut magic = [0; 2];
    File::open(&path).ok()?.read_exact(&mut magic).ok()?;
    (magic == *b"MZ").then_some(path)
}

/// The executable that the npm package `@openai/codex` installs.
pub(super) fn npm_binaries() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    let package = appdata.join(r"npm\node_modules\@openai\codex\vendor");
    ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]
        .into_iter()
        .map(|target| package.join(target).join(r"codex\codex.exe"))
        .collect()
}
