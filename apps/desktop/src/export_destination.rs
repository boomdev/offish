//! Publish one validated export at a destination chosen by the user.

use crate::{
    converter::ImportControl,
    platform,
    workspace::{Staged, identity, stage_file},
};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub struct Destination {
    chosen_parent: PathBuf,
    path: PathBuf,
    directory: File,
    name: OsString,
    observed: Option<FileState>,
}

#[derive(Debug, PartialEq, Eq)]
struct FileState {
    identity: (u64, u64),
    changed: (i64, i64),
    size: u64,
    mode: u32,
}

pub struct StagedExport {
    destination: Destination,
    output: Staged,
}

impl Destination {
    pub fn prepare(path: &Path, extension: &str, protected: &[PathBuf]) -> io::Result<Self> {
        let name = path
            .file_name()
            .filter(|_| path.is_absolute())
            .ok_or_else(|| io::Error::other("Choose an absolute export filename."))?;
        if !matches!(extension, "docx" | "pdf")
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
            || name.to_string_lossy().starts_with(".offish-save-")
        {
            return Err(io::Error::other(format!(
                "Choose a filename ending in .{extension}."
            )));
        }
        let chosen_parent = path
            .parent()
            .expect("absolute file has a parent")
            .to_owned();
        let parent = chosen_parent.canonicalize()?;
        let directory = platform::open_nofollow(&parent, true)?;
        let path = parent.join(name);
        if path.components().any(|part| part.as_os_str() == ".git")
            || protected.iter().any(|item| {
                path.starts_with(item)
                    || item
                        .canonicalize()
                        .is_ok_and(|canonical| path.starts_with(canonical))
            })
        {
            return Err(io::Error::other(
                "Choose a destination outside private data and separate from the working document.",
            ));
        }
        let observed = observe(&platform::descriptor(&directory).join(name))?;
        Ok(Self {
            chosen_parent,
            path,
            directory,
            name: name.into(),
            observed,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.observed.is_some()
    }

    pub fn stage(self, bytes: &[u8], control: &ImportControl) -> io::Result<StagedExport> {
        control.check()?;
        let (mut output, staged) = stage_file(&self.directory)?;
        for chunk in bytes.chunks(64 * 1024) {
            control.check()?;
            output.write_all(chunk)?;
        }
        output.sync_all()?;
        Ok(StagedExport {
            destination: self,
            output: staged,
        })
    }
}

impl StagedExport {
    pub fn publish(self, overwrite: bool, control: &ImportControl) -> io::Result<()> {
        let Self {
            destination,
            output,
        } = self;
        if overwrite != destination.exists() {
            return Err(io::Error::other(
                "The export needs confirmation for the selected destination.",
            ));
        }
        control.check()?;

        let _lock = platform::try_lock(&destination.directory).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                io::Error::other(
                    "Another operation is publishing in this export folder. Try again.",
                )
            } else {
                error
            }
        })?;
        let parent = destination
            .chosen_parent
            .canonicalize()
            .map_err(|_| destination_changed())?;
        let current = platform::open_nofollow(&parent, true).map_err(|_| destination_changed())?;
        if parent
            != destination
                .path
                .parent()
                .expect("prepared export has a parent")
            || identity(&current.metadata()?) != identity(&destination.directory.metadata()?)
        {
            return Err(destination_changed());
        }
        let target = platform::descriptor(&destination.directory).join(&destination.name);
        if observe(&target).map_err(|_| destination_changed())? != destination.observed {
            return Err(destination_changed());
        }
        control.begin_publication()?;
        if overwrite {
            // Like ordinary saves, the atomic replacement follows the last state
            // check. A non-cooperating external writer can race that final check.
            output.replace(&target)?;
        } else {
            output
                .publish(&destination.directory, Path::new(&destination.name))
                .map_err(|error| {
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        destination_changed()
                    } else {
                        error
                    }
                })?;
        }
        platform::sync_dir(&destination.directory).map_err(|error| {
            io::Error::other(format!(
                "The export was saved, but its directory could not be synced: {error}"
            ))
        })
    }
}

fn observe(path: &Path) -> io::Result<Option<FileState>> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::other(
            "Choose a new file or a regular file without links.",
        ));
    }
    Ok(Some(FileState {
        identity: identity(&metadata),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
        size: metadata.len(),
        mode: metadata.mode(),
    }))
}

fn destination_changed() -> io::Error {
    io::Error::other("The export destination changed. Choose it again before exporting.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::symlink,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            loop {
                let path = std::env::temp_dir().join(format!(
                    "offish-export-destination-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match platform::create_private_dir(&path, false) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("{error}"),
                }
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn publishes_one_file_and_requires_confirmation_for_replacement() {
        let scratch = Scratch::new();
        let markdown = scratch.0.join("source.md");
        let pdf = scratch.0.join("source.PDF");
        fs::write(&markdown, b"# Saved Markdown\n").unwrap();
        let protected = [markdown.clone()];
        let control = ImportControl::labelled("Export");
        let destination = Destination::prepare(&pdf, "pdf", &protected).unwrap();
        assert!(!destination.exists());
        let staged = destination.stage(b"first PDF", &control).unwrap();
        assert!(!pdf.exists());
        staged.publish(false, &control).unwrap();

        let control = ImportControl::labelled("Export");
        let destination = Destination::prepare(&pdf, "pdf", &protected).unwrap();
        assert!(destination.exists());
        let staged = destination
            .stage(b"declined replacement", &control)
            .unwrap();
        assert!(staged.publish(false, &control).is_err());
        assert_eq!(fs::read(&pdf).unwrap(), b"first PDF");

        let destination = Destination::prepare(&pdf, "pdf", &protected).unwrap();
        destination
            .stage(b"second PDF", &control)
            .unwrap()
            .publish(true, &control)
            .unwrap();
        assert_eq!(fs::read(&pdf).unwrap(), b"second PDF");
        assert_eq!(fs::read(&markdown).unwrap(), b"# Saved Markdown\n");
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 2);
    }

    #[test]
    fn refuses_changed_destinations_and_cleans_cancelled_staging() {
        let scratch = Scratch::new();
        let path = scratch.0.join("report.docx");
        let destination = Destination::prepare(&path, "docx", &[]).unwrap();
        fs::write(&path, b"appeared during export").unwrap();
        let control = ImportControl::labelled("Export");
        assert!(
            destination
                .stage(b"export", &control)
                .unwrap()
                .publish(false, &control)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"appeared during export");

        let destination = Destination::prepare(&path, "docx", &[]).unwrap();
        let staged = destination.stage(b"export", &control).unwrap();
        fs::write(&path, b"changed after confirmation").unwrap();
        assert!(staged.publish(true, &control).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"changed after confirmation");

        let destination = Destination::prepare(&path, "docx", &[]).unwrap();
        let staged = destination.stage(b"cancelled", &control).unwrap();
        control.cancel().unwrap();
        assert!(staged.publish(true, &control).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"changed after confirmation");
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
    }

    #[test]
    fn refuses_links_private_paths_and_replaced_parent_directories() {
        let scratch = Scratch::new();
        let parent = scratch.0.join("exports");
        fs::create_dir(&parent).unwrap();
        let path = parent.join("document.pdf");
        let source = scratch.0.join("source.md");
        fs::write(&source, b"# Source\n").unwrap();
        assert!(Destination::prepare(&path, "pdf", std::slice::from_ref(&parent)).is_err());
        symlink(&source, &path).unwrap();
        assert!(Destination::prepare(&path, "pdf", &[]).is_err());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&source, &path).unwrap();
        assert!(Destination::prepare(&path, "pdf", &[]).is_err());
        fs::remove_file(&path).unwrap();

        let destination = Destination::prepare(&path, "pdf", &[]).unwrap();
        let control = ImportControl::labelled("Export");
        let staged = destination.stage(b"output", &control).unwrap();
        let old_parent = scratch.0.join("old");
        fs::rename(&parent, &old_parent).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(staged.publish(false, &control).is_err());
        assert!(!path.exists());
        assert_eq!(fs::read_dir(&old_parent).unwrap().count(), 0);
        assert_eq!(fs::read(&source).unwrap(), b"# Source\n");
    }
}
