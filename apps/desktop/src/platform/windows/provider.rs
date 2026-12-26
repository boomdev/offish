//! Private, disposable working profile for a trusted mediated provider.
//! The Job owns the process tree. Native workspace access requires sandbox::spawn.
use super::sandbox::{self, Contained, Launch, Limits, Stream};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct Profile(PathBuf);
impl Profile {
    pub(crate) fn create() -> io::Result<Self> {
        let mut bytes = [0u8; 16];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("Provider profile creation failed."))?;
        let root = super::canonicalize(&std::env::temp_dir())?.join(format!(
            "offish-provider-{:032x}",
            u128::from_le_bytes(bytes)
        ));
        super::create_private_dir(&root, false)?;
        Ok(Self(root))
    }
    pub(crate) fn folder(&self) -> &Path {
        &self.0
    }
    pub(crate) fn launch(
        &self,
        program: &Path,
        args: &[OsString],
        env: &[(OsString, OsString)],
        directory: &Path,
        piped: bool,
    ) -> io::Result<Contained> {
        if !program.is_absolute() || !super::canonicalize(directory)?.starts_with(&self.0) {
            return Err(io::Error::other(
                "Invalid provider executable or working directory.",
            ));
        }
        sandbox::spawn_user_job(&Launch {
            program,
            args,
            env,
            directory,
            capabilities: &[],
            stdin: if piped { Stream::Piped } else { Stream::Null },
            stdout: Stream::Piped,
            stderr: Stream::Piped,
            limits: Limits {
                processes: Some(32),
                ..Limits::default()
            },
        })
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn environment(folder: &Path) -> Vec<(OsString, OsString)> {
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
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

#[test]
fn mediated_windows_job_drains_descendants() {
    use std::{
        os::windows::fs::OpenOptionsExt,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    const ROLE: &str = "OFFISH_TEST_PROVIDER_JOB_ROLE";
    const TEST: &str = "mediated_windows_job_drains_descendants";
    let program = std::env::current_exe().unwrap();
    match std::env::var(ROLE).as_deref() {
        Ok("parent") => {
            let status = Command::new(program)
                .arg(TEST)
                .env(ROLE, "child")
                .status()
                .unwrap();
            panic!("descendant exited before cancellation: {status}");
        }
        Ok("child") => {
            // The profile cannot be deleted while this descendant is running.
            let _guard = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open("child.lock")
                .unwrap();
            thread::sleep(Duration::from_secs(30));
            return;
        }
        _ => {}
    }
    let profile = Profile::create().unwrap();
    let folder = profile.folder().to_owned();
    let mut env = environment(&folder);
    env.push((ROLE.into(), "parent".into()));
    assert!(
        profile
            .launch(&folder.join("missing.exe"), &[], &env, &folder, false)
            .is_err()
    );
    let mut process = profile
        .launch(&program, &[TEST.into()], &env, &folder, true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !folder.join("child.lock").is_file() {
        assert!(process.try_wait().unwrap().is_none() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    process.drain_workspace().unwrap();
    assert!(process.try_wait().unwrap().is_some());
    drop(process);
    drop(profile);
    assert!(!folder.exists());
}
