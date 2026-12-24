//! Private preimages. Only the working tree is mounted in a worker namespace.
//! The caller owns the temporary directory and must reap all writers before diff.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{MetadataExt as UnixStat, PermissionsExt};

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

impl Grant {
    pub(crate) fn pilot_access(&self) -> std::sync::Weak<()> {
        self.root_access.clone()
    }

    pub(crate) fn snapshot(&self, stop: &AtomicBool, deadline: Instant) -> io::Result<Manifest> {
        let mut files = BTreeMap::new();
        let mut directories = BTreeMap::new();
        for index in 0..self.roots.len() {
            let incomplete = self.walk_entries(
                index,
                "",
                stop,
                deadline,
                |path, dir| {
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

    pub(crate) fn project(
        &self,
        path: &Path,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<Manifest> {
        let parent = fs::canonicalize(path.parent().ok_or_else(invalid)?)?;
        if self
            .roots
            .iter()
            .any(|root| parent.starts_with(&root.root_path))
        {
            return Err(invalid());
        }
        let manifest = self.snapshot(stop, deadline)?;
        platform::create_private_dir(path, false)?;
        for dir in manifest.directories.keys() {
            self.ready(stop, deadline)?;
            fs::create_dir_all(path.join(dir))?;
        }
        for (name, file) in &manifest.files {
            self.ready(stop, deadline)?;
            let target = path.join(name);
            fs::write(&target, &file.text)?;
            fs::set_permissions(target, fs::Permissions::from_mode(0o600))?;
        }
        manifest.verify(self, stop, deadline)?;
        Ok(manifest)
    }
}

impl Manifest {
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
                let meta = fs::symlink_metadata(entry.path())?;
                missing.remove(&routed);
                if meta.is_dir() {
                    if !self.directories.contains_key(&routed) {
                        return Err(invalid());
                    }
                    pending.push(routed);
                    continue;
                }
                if !meta.is_file()
                    || meta.nlink() != 1
                    || meta.len() > super::super::LIMIT
                    || meta.mode() & 0o7111 != 0
                    || !self.directories.contains_key(&dir)
                    || self.directories.contains_key(&routed)
                {
                    return Err(invalid());
                }
                let text = fs::read_to_string(entry.path())?;
                let before = self.files.get(&routed);
                if before.is_some() && meta.mode() & 0o777 != 0o600 {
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
