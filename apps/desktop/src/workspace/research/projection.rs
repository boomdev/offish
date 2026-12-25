//! Private preimages. Only the working tree is visible to a worker.
//! The caller owns the temporary directory and must reap all writers before diff.
use super::*;
use crate::platform::{self, MetadataExt};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;

#[derive(PartialEq, Eq)]
pub(crate) struct Original {
    pub text: String,
    pub revision: String,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Manifest {
    pub files: BTreeMap<String, Original>,
    directories: BTreeMap<String, (u64, u64)>,
}

/// Retain identities and revisions during review without pinning every file's text.
#[derive(PartialEq, Eq)]
pub(crate) struct Baseline {
    revisions: BTreeMap<String, String>,
    directories: BTreeMap<String, (u64, u64)>,
}

fn invalid() -> io::Error {
    io::Error::other(
        "The private workspace contains an unsupported, ambiguous or incomplete change. No edits were imported.",
    )
}

fn provider_config(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "agents.md" | "agents.override.md" | "claude.md" | "gemini.md"
        )
    })
}

fn check_name(path: &str) -> io::Result<()> {
    if path.split('/').any(|part| {
        !visible(part)
            || part.contains(['\\', ':'])
            || part.chars().any(char::is_control)
            || part.ends_with([' ', '.'])
    }) {
        return Err(invalid());
    }
    Ok(())
}

/// Watch the opened directories, including atomic replacements of either
/// ignore file. A lost watch or an overflowing event queue revokes the turn.
pub(crate) struct ScopeWatch {
    #[cfg(target_os = "linux")]
    inner: File,
    #[cfg(windows)]
    inner: WindowsWatch,
}

#[cfg(windows)]
struct WindowsWatch {
    directories: std::sync::Mutex<Vec<(PathBuf, (u64, u64))>>,
    ignores: std::sync::Mutex<Vec<(PathBuf, Option<Vec<u8>>)>>,
}

impl ScopeWatch {
    fn new() -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::FromRawFd;
            // SAFETY: inotify_init1 returns a fresh descriptor on success.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                inner: unsafe { File::from_raw_fd(fd) },
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                inner: WindowsWatch {
                    directories: std::sync::Mutex::new(Vec::new()),
                    ignores: std::sync::Mutex::new(Vec::new()),
                },
            })
        }
    }

    fn register(&self, directory: &File) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let path =
                std::ffi::CString::new(descriptor(directory).as_os_str().as_encoded_bytes())?;
            let mask = libc::IN_MODIFY
                | libc::IN_ATTRIB
                | libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_MOVE
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF
                | libc::IN_ONLYDIR;
            // SAFETY: both descriptors and the terminated path are live until the call returns.
            if unsafe { libc::inotify_add_watch(self.inner.as_raw_fd(), path.as_ptr(), mask) } < 0 {
                return Err(io::Error::other(format!(
                    "Cannot monitor workspace exclusions. {}",
                    io::Error::last_os_error()
                )));
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            let path = descriptor(directory);
            let identity = identity(&platform::stat(directory)?);
            self.inner
                .directories
                .lock()
                .map_err(|_| changed())?
                .push((path.clone(), identity));
            let mut ignores = self.inner.ignores.lock().map_err(|_| changed())?;
            for name in [".offishignore", ".gitignore"] {
                let file = path.join(name);
                let contents = fs::read(&file).ok();
                ignores.push((file, contents));
            }
            Ok(())
        }
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut buffer = [0; 8192];
            loop {
                let count = match (&self.inner).read(&mut buffer) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                    Ok(0) => return Err(changed()),
                    other => other?,
                };
                let mut events = &buffer[..count];
                while !events.is_empty() {
                    let header = size_of::<libc::inotify_event>();
                    if events.len() < header {
                        return Err(changed());
                    }
                    // SAFETY: at least one full header is available. The byte array has no alignment guarantee.
                    let event = unsafe {
                        events
                            .as_ptr()
                            .cast::<libc::inotify_event>()
                            .read_unaligned()
                    };
                    let end = header + event.len as usize;
                    let name = events
                        .get(header..end)
                        .ok_or_else(changed)?
                        .split(|b| *b == 0)
                        .next()
                        .unwrap_or_default();
                    if event.len == 0 || name == b".offishignore" || name == b".gitignore" {
                        return Err(io::Error::other(
                            "Workspace access or exclusion rules changed. Send again to use the current saved files.",
                        ));
                    }
                    events = &events[end..];
                }
            }
        }
        #[cfg(windows)]
        {
            let directories = self.inner.directories.lock().map_err(|_| changed())?;
            for (path, expected) in directories.iter() {
                let current = platform::lstat_path(path)?;
                if current.is_symlink()
                    || crate::platform::windows::workspace::is_reparse(&current)
                    || identity(&current) != *expected
                {
                    return Err(changed());
                }
            }
            let ignores = self.inner.ignores.lock().map_err(|_| changed())?;
            for (path, expected) in ignores.iter() {
                if fs::read(path).ok() != *expected {
                    return Err(io::Error::other(
                        "Workspace access or exclusion rules changed. Send again to use the current saved files.",
                    ));
                }
            }
            Ok(())
        }
    }
}

impl Grant {
    pub(crate) fn pilot_access(&self) -> std::sync::Weak<()> {
        self.root_access.clone()
    }

    pub(crate) fn snapshot(&self, stop: &AtomicBool, deadline: Instant) -> io::Result<Manifest> {
        self.capture_files(stop, deadline, None)
    }

    fn capture_files(
        &self,
        stop: &AtomicBool,
        deadline: Instant,
        monitor: Option<&ScopeWatch>,
    ) -> io::Result<Manifest> {
        let mut files = BTreeMap::new();
        let mut directories = BTreeMap::new();
        for index in 0..self.roots.len() {
            let incomplete = self.walk_entries(
                index,
                "",
                stop,
                deadline,
                |path, dir| {
                    if let Some(watch) = monitor {
                        watch.register(dir)?;
                    }
                    let name = path.trim_end_matches('/');
                    check_name(name)?;
                    directories.insert(name.to_owned(), identity(&platform::stat(dir)?));
                    Ok(())
                },
                |path, text, stat| {
                    check_name(path)?;
                    if provider_config(path) {
                        return Ok(true);
                    }
                    if text.contains('\0') {
                        return Err(invalid());
                    }
                    files.insert(
                        path.to_owned(),
                        Original {
                            text: text.into(),
                            revision: revision(stat, text.as_bytes()),
                        },
                    );
                    Ok(true)
                },
            )?;
            if incomplete {
                return Err(invalid());
            }
        }
        let mut names = BTreeSet::new();
        for name in files.keys().chain(directories.keys()) {
            if !names.insert(name.to_lowercase()) {
                return Err(invalid());
            }
        }
        Ok(Manifest { files, directories })
    }

    pub(crate) fn verify_runtime_location(&self, path: &Path) -> io::Result<()> {
        let overlaps = |other: &Path| path.starts_with(other) || other.starts_with(path);
        if self.roots.iter().any(|root| overlaps(&root.root_path))
            || self.private.iter().any(|private| overlaps(private))
        {
            return Err(io::Error::other(
                "The provider installation overlaps a workspace or private Offish folder.",
            ));
        }
        Ok(())
    }

    pub(crate) fn project(
        &self,
        path: &Path,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<(Manifest, ScopeWatch)> {
        let parent = fs::canonicalize(path.parent().ok_or_else(invalid)?)?;
        if self
            .roots
            .iter()
            .any(|root| parent.starts_with(&root.root_path))
        {
            return Err(invalid());
        }
        let watch = ScopeWatch::new()?;
        let manifest = self.capture_files(stop, deadline, Some(&watch))?;
        platform::create_private_dir(path, false)?;
        for dir in manifest.directories.keys() {
            self.ready(stop, deadline)?;
            fs::create_dir_all(path.join(dir))?;
        }
        for (name, file) in &manifest.files {
            self.ready(stop, deadline)?;
            let target = path.join(name);
            fs::write(&target, &file.text)?;
            #[cfg(target_os = "linux")]
            fs::set_permissions(target, fs::Permissions::from_mode(0o600))?;
        }
        manifest.verify(self, stop, deadline)?;
        watch.check()?;
        Ok((manifest, watch))
    }
}

impl Manifest {
    pub(crate) fn into_baseline(self) -> Baseline {
        Baseline {
            revisions: self
                .files
                .into_iter()
                .map(|(path, file)| (path, file.revision))
                .collect(),
            directories: self.directories,
        }
    }

    pub(crate) fn verify(
        &self,
        grant: &Grant,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<()> {
        if *self != grant.snapshot(stop, deadline)? {
            return Err(changed());
        }
        Ok(())
    }

    // Only read files discovered by the host inside the settled tree. Do not
    // use model paths, tool events or Git to decide which changes to import.
    pub(crate) fn changes(&self, tree: &Path) -> io::Result<BTreeMap<String, String>> {
        let mut pending = vec![String::new()];
        let mut missing: BTreeSet<_> = self
            .files
            .keys()
            .chain(self.directories.keys())
            .cloned()
            .collect();
        let mut names = BTreeSet::new();
        let mut changes = BTreeMap::new();
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(tree.join(&dir))? {
                let entry = entry?;
                let name = entry.file_name().into_string().map_err(|_| invalid())?;
                check_name(&name)?;
                let routed = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                if !names.insert(routed.to_lowercase()) {
                    return Err(invalid());
                }
                let meta = platform::lstat_path(&entry.path())?;
                missing.remove(&routed);
                if meta.is_dir() {
                    if !self.directories.contains_key(&routed) {
                        return Err(invalid());
                    }
                    pending.push(routed);
                    continue;
                }
                if !settled_file(&entry.path(), &meta)?
                    || !self.directories.contains_key(&dir)
                    || self.directories.contains_key(&routed)
                {
                    return Err(invalid());
                }
                let text = fs::read_to_string(entry.path())?;
                let before = self.files.get(&routed);
                if before.is_some() && !settled_mode(&entry.path(), &meta)? {
                    return Err(invalid());
                }
                if before.is_some_and(|file| file.text == text) {
                    continue;
                }
                if provider_config(&routed)
                    || !is_markdown(Path::new(&routed))
                    || text.contains('\0')
                {
                    return Err(invalid());
                }
                if let Some(file) = before {
                    let (from, _) = editable_span(&file.text).ok_or_else(invalid)?;
                    if !text.starts_with(&file.text[..from])
                        || editable_span(&text).map(|p| p.0) != Some(from)
                    {
                        return Err(invalid());
                    }
                }
                changes.insert(routed, text);
            }
        }
        if !missing.is_empty() {
            return Err(invalid());
        }
        Ok(changes)
    }
}

fn settled_file(path: &Path, meta: &Stat) -> io::Result<bool> {
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > super::super::LIMIT {
        return Ok(false);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as UnixStat;
        let unix = fs::symlink_metadata(path)?;
        Ok(unix.mode() & 0o7111 == 0)
    }
    #[cfg(windows)]
    {
        crate::platform::windows::workspace::refuse_escape(path)?;
        Ok(!meta.is_symlink())
    }
}

fn settled_mode(path: &Path, meta: &Stat) -> io::Result<bool> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as UnixStat;
        let _ = meta;
        Ok(fs::symlink_metadata(path)?.mode() & 0o777 == 0o600)
    }
    #[cfg(windows)]
    {
        let _ = (path, meta);
        Ok(true)
    }
}
