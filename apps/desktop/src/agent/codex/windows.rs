//! Mediated Codex uses a private user Job. Native workspaces require an AppContainer.
//!
//! In native mode Codex and the relay launcher run from copies in the Offish runtime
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
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};

const LAUNCHER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/codex-relay-launcher.exe"));
pub(super) const PROCESS_LIMIT: u32 = 32;
const HELPERS: [&str; 2] = ["codex-code-mode-host.exe", "codex-exec-server.exe"];
static STAGING: AtomicU64 = AtomicU64::new(0);

use crate::platform::windows::provider::{self, Profile};

pub(super) struct Mediated {
    profile: Profile,
    program: PathBuf,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl Mediated {
    pub(super) fn new(
        binary: &Path,
        relay: Option<&relay::Relay>,
        state: Option<&Path>,
    ) -> io::Result<Self> {
        let profile = Profile::create()?;
        let home = profile.folder();
        let state = match state {
            Some(path) => {
                if !path.is_absolute() || !platform::private_path(path)? {
                    return Err(io::Error::other("Codex session storage is not private."));
                }
                platform::canonicalize(path)?
            }
            None => {
                let fresh = home.join("codex");
                platform::create_private_dir(&fresh, false)?;
                fresh
            }
        };
        // Codex refuses to install its helpers beneath the process temp root.
        let temp = home.join("tmp");
        platform::create_private_dir(&temp, false)?;
        let mut env = provider::environment(home);
        for (name, value) in &mut env {
            if name == "TEMP" || name == "TMP" {
                *value = temp.clone().into_os_string();
            }
        }
        env.push(("CODEX_HOME".into(), state.clone().into_os_string()));
        env.push(("CODEX_SQLITE_HOME".into(), state.into_os_string()));
        let program = if let Some(relay) = relay {
            let key = relay
                .local_key
                .as_deref()
                .ok_or_else(super::protocol_error)?;
            env.push(("ACCESS_TOKEN".into(), key.into()));
            env.push(("OFFISH_RELAY_ACCEPTS".into(), relay.policy.wire().into()));
            env.push(("OFFISH_RELAY_PIPE".into(), relay.pipe.clone().into()));
            env.push(("OFFISH_RELAY_PROGRAM".into(), binary.as_os_str().to_owned()));
            // The helper inherits the Job and starts the installed executable
            // in place, keeping package-relative helpers available.
            let launcher = home.join("relay.exe");
            io::Write::write_all(&mut File::create_new(&launcher)?, LAUNCHER)?;
            launcher
        } else {
            binary.to_owned()
        };
        Ok(Self {
            profile,
            program,
            env,
            args: Vec::new(),
        })
    }
    pub(super) fn arg(&mut self, value: &str) -> &mut Self {
        self.args.push(value.into());
        self
    }
    pub(super) fn args(&mut self, values: &[&str]) -> &mut Self {
        self.args.extend(values.iter().map(OsString::from));
        self
    }
}

impl super::Spawn for Mediated {
    fn cwd(&self) -> PathBuf {
        self.profile.folder().to_owned()
    }
    fn start(&mut self) -> io::Result<(super::Process, super::Input, super::Output)> {
        let mut child = self.profile.launch(
            &self.program,
            &self.args,
            &self.env,
            self.profile.folder(),
            true,
        )?;
        let input = super::Input::new(child.stdin.take().expect("piped input"));
        let output = super::Output::new(child.stdout.take().expect("piped output"));
        Ok((super::Process::Contained(child), input, output))
    }
}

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
                stderr: Stream::Piped,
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
        restore_state(self.state.as_deref());
        drop(self.view.take());
    }
}

struct PreparedState(Option<PathBuf>);

impl PreparedState {
    fn disarm(&mut self) -> Option<PathBuf> {
        self.0.take()
    }
}

impl Drop for PreparedState {
    fn drop(&mut self) {
        restore_state(self.0.as_deref());
    }
}

fn restore_state(state: Option<&Path>) {
    if let Some(state) = state {
        let _ = sandbox::set_access(state, &[], true);
        let _ = sandbox::set_label(state, false);
    }
}

pub(super) fn sandbox(
    binary: &Path,
    relay: Option<&relay::Relay>,
    state: Option<&Path>,
) -> io::Result<Sandbox> {
    let runtime = runtime_dir()?;
    let bundle = install_bundle(&runtime, binary)?;
    let container = match relay {
        Some(relay) => relay.container.clone().ok_or_else(super::protocol_error)?,
        None => Arc::new(Container::create("codex")?),
    };
    let home = container.folder().to_path_buf();
    let temp = home.join("temp");
    fs::create_dir_all(&temp)?;
    let mut prepared = PreparedState(None);
    let codex_home = match state {
        Some(state) => {
            prepared = PreparedState(Some(state.to_path_buf()));
            state.to_path_buf()
        }
        None => {
            let directory = home.join("codex");
            fs::create_dir_all(&directory)?;
            directory
        }
    };
    // AppContainer processes need low-integrity storage for their private state.
    for directory in [&home, &temp, &codex_home] {
        sandbox::set_access(
            directory,
            &[sandbox::allow(container.sid(), "FA", true)?],
            true,
        )?;
        sandbox::set_label(directory, true)?;
    }
    let mut command = Sandbox {
        container,
        program: bundle.codex.clone(),
        args: Vec::new(),
        env: Vec::new(),
        state: prepared.disarm(),
        directory: home.clone(),
        view: None,
    };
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
        .env("PATH", &bundle.directory);
    if let Some(relay) = relay {
        command.program = install_launcher(&runtime)?;
        command
            .env("OFFISH_RELAY_ACCEPTS", relay.policy.wire())
            .env("OFFISH_RELAY_PIPE", &relay.pipe)
            .env("OFFISH_RELAY_PROGRAM", &bundle.codex);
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

struct Bundle {
    directory: PathBuf,
    codex: PathBuf,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    path: PathBuf,
    len: u64,
    modified: u128,
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let metadata = fs::metadata(path)?;
    Ok(Stamp {
        path: path.to_owned(),
        len: metadata.len(),
        modified: metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    })
}

fn helper_sources(binary: &Path) -> Vec<(String, PathBuf)> {
    let Some(directory) = binary.parent() else {
        return Vec::new();
    };
    HELPERS
        .into_iter()
        .filter_map(|name| {
            native_executable(&directory.join(name)).map(|source| (name.to_owned(), source))
        })
        .collect()
}

fn bundle_key(binary: &Stamp, helpers: &[(String, Stamp)]) -> String {
    let mut parts: Vec<Vec<u8>> = vec![
        binary.path.as_os_str().as_encoded_bytes().to_vec(),
        binary.len.to_le_bytes().to_vec(),
        binary.modified.to_le_bytes().to_vec(),
    ];
    for (name, helper) in helpers {
        parts.push(name.as_bytes().to_vec());
        parts.push(helper.path.as_os_str().as_encoded_bytes().to_vec());
        parts.push(helper.len.to_le_bytes().to_vec());
        parts.push(helper.modified.to_le_bytes().to_vec());
    }
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    digest(&refs)
}

fn bundle_matches(directory: &Path, binary: &Stamp, helpers: &[(String, Stamp)]) -> bool {
    let matches = |name: &str, expected: u64| {
        fs::symlink_metadata(directory.join(name))
            .ok()
            .filter(|metadata| metadata.is_file() && metadata.len() == expected)
            .is_some()
    };
    fs::symlink_metadata(directory).is_ok_and(|metadata| {
        metadata.is_dir()
            && std::os::windows::fs::MetadataExt::file_attributes(&metadata)
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                == 0
    }) && matches("codex.exe", binary.len)
        && helpers
            .iter()
            .all(|(name, helper)| matches(name, helper.len))
}

fn grant_runtime_tree(path: &Path) -> io::Result<()> {
    let capability = sandbox::capability(RUNTIME_CAPABILITY)?;
    sandbox::grant(path, capability, sandbox::READ_EXECUTE)
}

fn grant_runtime_file(path: &Path) -> io::Result<()> {
    let capability = sandbox::capability(RUNTIME_CAPABILITY)?;
    sandbox::set_access(path, &[sandbox::allow(capability, "GRGX", false)?], false)
}

fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    let mut file = File::create_new(target)?;
    io::copy(&mut File::open(source)?, &mut file)?;
    file.sync_all()?;
    drop(file);
    grant_runtime_file(target)
}

struct Staging(PathBuf);

impl Staging {
    fn publish(mut self, target: &Path) -> io::Result<()> {
        match fs::rename(&self.0, target) {
            Ok(()) => {
                self.0 = PathBuf::new();
                Ok(())
            }
            Err(_) if target.is_dir() || target.is_file() => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.0.as_os_str().is_empty() {
            return;
        }
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(&self.0);
    }
}

fn staging_path(runtime: &Path, stem: &str) -> PathBuf {
    runtime.join(format!(
        ".{stem}.{}.{}.pending",
        std::process::id(),
        STAGING.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Copy the resolved Codex executable and its sibling helpers into a private
/// version-specific directory the container can execute.
fn install_bundle(runtime: &Path, binary: &Path) -> io::Result<Bundle> {
    let binary = stamp(binary)?;
    let helpers: Vec<(String, Stamp)> = helper_sources(&binary.path)
        .into_iter()
        .map(|(name, path)| stamp(&path).map(|stamp| (name, stamp)))
        .collect::<io::Result<_>>()?;
    let key = bundle_key(&binary, &helpers);
    let directory = runtime.join(format!("codex-bundle-{key}"));
    let published = Bundle {
        codex: directory.join("codex.exe"),
        directory: directory.clone(),
    };
    if bundle_matches(&directory, &binary, &helpers) {
        return Ok(published);
    }
    let staging = Staging(staging_path(runtime, &format!("codex-{key}")));
    fs::create_dir(&staging.0)?;
    copy_file(&binary.path, &staging.0.join("codex.exe"))?;
    for (name, helper) in &helpers {
        copy_file(&helper.path, &staging.0.join(name))?;
    }
    if stamp(&binary.path)? != binary
        || helpers
            .iter()
            .any(|(_, file)| stamp(&file.path).as_ref().ok() != Some(file))
    {
        return Err(io::Error::other(
            "The installed Codex CLI changed while being copied.",
        ));
    }
    grant_runtime_tree(&staging.0)?;
    staging.publish(&directory)?;
    if !bundle_matches(&directory, &binary, &helpers) {
        return Err(io::Error::other(
            "The staged Codex runtime bundle did not match the installed CLI.",
        ));
    }
    Ok(published)
}

fn install_launcher(runtime: &Path) -> io::Result<PathBuf> {
    let key = digest(&[LAUNCHER]);
    let target = runtime.join(format!("launcher-{key}.exe"));
    if fs::read(&target).is_ok_and(|bytes| bytes == LAUNCHER) {
        return Ok(target);
    }
    let staging = Staging(staging_path(runtime, &format!("launcher-{key}")));
    {
        let mut file = File::create_new(&staging.0)?;
        io::Write::write_all(&mut file, LAUNCHER)?;
        file.sync_all()?;
    }
    grant_runtime_file(&staging.0)?;
    staging.publish(&target)?;
    if fs::read(&target)? != LAUNCHER {
        return Err(io::Error::other(
            "The staged Codex relay launcher did not match the built helper.",
        ));
    }
    Ok(target)
}

/// Executables Offish may resolve as Codex: an absolute, regular PE file.
pub(super) fn native_executable(path: &Path) -> Option<PathBuf> {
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
    npm_candidates(&appdata.join(r"npm\node_modules\@openai"))
}

fn npm_candidates(scope: &Path) -> Vec<PathBuf> {
    let codex = scope.join("codex");
    let (arch, target) = if cfg!(target_arch = "aarch64") {
        ("arm64", "aarch64-pc-windows-msvc")
    } else {
        ("x64", "x86_64-pc-windows-msvc")
    };
    let package = format!("codex-win32-{arch}");
    [
        codex.join(r"node_modules\@openai").join(&package),
        scope.join(package),
        codex,
    ]
    .into_iter()
    .flat_map(|root| {
        let vendor = root.join("vendor").join(target);
        [
            vendor.join(r"bin\codex.exe"),
            vendor.join(r"codex\codex.exe"),
        ]
    })
    .collect()
}

#[test]
fn mediated_windows_profile_is_private_and_never_uses_workspace_or_account_env() {
    let binary = std::env::current_exe().unwrap();
    let command = Mediated::new(&binary, None, None).unwrap();
    let folder = command.profile.folder().to_owned();
    let env = |name: &str| {
        command
            .env
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| PathBuf::from(v))
    };
    assert!(platform::private_path(&folder).unwrap());
    assert_eq!(env("HOME"), Some(folder.clone()));
    assert_eq!(env("USERPROFILE"), Some(folder.clone()));
    let home = env("CODEX_HOME").unwrap();
    assert!(home.starts_with(&folder) && home.is_dir());
    assert!(!home.starts_with(env("TEMP").unwrap()));
    for key in [
        "ACCESS_TOKEN",
        "OPENAI_API_KEY",
        "CURSOR_API_KEY",
        "OFFISH_RELAY_PIPE",
    ] {
        assert!(env(key).is_none());
    }
    assert!(
        command
            .profile
            .launch(&binary, &[], &command.env, folder.parent().unwrap(), false)
            .is_err()
    );
    drop(command);
    assert!(!folder.exists());
}

#[test]
fn mediated_windows_resolves_new_and_legacy_npm_layouts() {
    let scope = Path::new(r"C:\User Files\npm\node_modules\@openai");
    let paths = npm_candidates(scope);
    assert!(paths.iter().any(|p| p.ends_with(r"bin\codex.exe")));
    assert!(paths.iter().any(|p| p.ends_with(r"codex\codex.exe")));
    assert!(paths.iter().all(|p| p.starts_with(scope)));
}
