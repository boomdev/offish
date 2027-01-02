pub mod context;
pub mod git;
mod private_storage;
pub mod research;
pub mod review;
pub mod search;
mod trash;
pub use trash::TrashEntry;

use crate::markdown::SourceEdits;
#[cfg(windows)]
use crate::platform::preserve_metadata;
use crate::platform::{
    self, DirBuilderExt, MetadataExt, OpenOptionsExt, Stat, descriptor, rename_noreplace,
};
use private_storage::read_private_record;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
#[cfg(target_os = "linux")]
use std::{
    ffi::{CStr, CString},
    os::fd::AsRawFd,
};

const LIMIT: u64 = 16 * 1024 * 1024;
const PREVIEW_IMAGE_LIMIT: u64 = 4 * 1024 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn invalid(error: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

fn path_stays_lexical(root: &Path, relative: &str) -> bool {
    let mut current = root.to_path_buf();
    for part in Path::new(relative).components() {
        let Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    true
}

fn open(path: &Path, directory: bool) -> io::Result<File> {
    platform::open_nofollow(path, directory)
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub name: String,
    pub kind: &'static str,
    pub label: Option<String>,
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Document {
    pub revision: String,
    pub text: Option<String>,
    pub reason: Option<&'static str>,
}

impl Document {
    pub fn outline(&self) -> io::Result<crate::markdown::outline::Outline<'_>> {
        let source = self
            .text
            .as_deref()
            .ok_or_else(|| invalid("Choose a saved UTF-8 Markdown document."))?;
        crate::markdown::outline::Outline::parse(source, &self.revision)
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Save {
    Saved { revision: String },
    Conflict { disk: Document },
}

pub struct Workspace {
    root: File,
    recovery: Option<PathBuf>,
    pub name: String,
}

#[derive(Serialize)]
pub struct PreviewImage {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl Workspace {
    pub fn open(root: &Path) -> io::Result<Self> {
        let path = platform::canonicalize(root)?;
        let directory = open(&path, true)?;
        Ok(Self {
            root: directory,
            recovery: None,
            name: path.display().to_string(),
        })
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            root: self.root.try_clone()?,
            recovery: self.recovery.clone(),
            name: self.name.clone(),
        })
    }

    pub fn selected_file(&self, path: &Path) -> io::Result<Option<String>> {
        let root = platform::real_path(&self.root)?;
        let Ok(relative) = path.strip_prefix(root) else {
            return Ok(None);
        };
        let relative = portable_relative(relative)?;
        // Use the same confined reader as the explorer. In particular, links
        // inside the workspace cannot authorize reads elsewhere.
        self.read(&relative)?;
        Ok(Some(relative))
    }

    pub fn with_recovery(mut self, path: PathBuf) -> Self {
        self.recovery = Some(path);
        self
    }

    pub(crate) fn recovery_path(&self) -> Option<&Path> {
        self.recovery.as_deref()
    }

    fn recovery_directory(&self) -> io::Result<Option<File>> {
        let Some(path) = &self.recovery else {
            return Ok(None);
        };
        // Check the intended location before creating anything in the opened folder.
        let root = platform::real_path(&self.root)?;
        let mut ancestor = path.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| invalid("Invalid recovery directory."))?;
        }
        let location = platform::canonicalize(ancestor)?
            .join(path.strip_prefix(ancestor).map_err(io::Error::other)?);
        if location.starts_with(&root) {
            return Err(invalid(
                "Private recovery storage is inside this workspace. Open a narrower folder.",
            ));
        }
        platform::create_private_dir(&location, true)?;
        let directory = open(&location, true)?;
        if !platform::private(&directory)? {
            return Err(invalid(
                "Recovery directory must be private to the current user.",
            ));
        }
        Ok(Some(directory))
    }

    fn journal_name(&self, directory: &File, name: &Path) -> io::Result<String> {
        // An overlapping workspace can reach the same document. Key the journal
        // by its containing directory identity and filename.
        let metadata = platform::stat(directory)?;
        let key = format!("{}:{}:{}", metadata.dev(), metadata.ino(), name.display());
        Ok(format!("{}.json", checksum(key.as_bytes())))
    }

    pub fn recovery_draft(&self, path: &str) -> io::Result<Option<String>> {
        let (parent, name) = self.parent(path)?;
        let Some(directory) = self.recovery_directory()? else {
            return Ok(None);
        };
        let target = descriptor(&parent).join(&name);
        let journal = descriptor(&directory).join(self.journal_name(&parent, &name)?);
        let Some(pending) = read_pending(&journal)? else {
            return Ok(None);
        };
        match snapshot(&target) {
            Ok((_, bytes)) if bytes == pending.text.as_bytes() => Ok(None),
            Ok(_) => Ok(Some(pending.text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Some(pending.text)),
            Err(error) => Err(error),
        }
    }

    pub fn discard_recovery(&self, path: &str, draft: &str) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        let parent = open(&descriptor(&parent).join("."), true)?;
        let _lock = platform::lock(&parent)?;
        if let Some(directory) = self.recovery_directory()? {
            let journal = descriptor(&directory).join(self.journal_name(&parent, &name)?);
            if let Some(pending) = read_pending(&journal)? {
                if pending.text != draft {
                    return Err(invalid(
                        "The recovery draft changed. Reopen the file to review it.",
                    ));
                }
                fs::remove_file(journal)?;
                platform::sync_dir(&directory)?;
            }
        }
        Ok(())
    }

    fn directory(&self, path: &Path) -> io::Result<File> {
        let mut current = self.root.try_clone()?;
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(invalid("Choose a path inside the workspace."));
            };
            current = open(&descriptor(&current).join(name), true)?;
        }
        Ok(current)
    }

    fn parent(&self, path: &str) -> io::Result<(File, PathBuf)> {
        let path = Path::new(path);
        let name = path.file_name().ok_or_else(|| invalid("Choose a file."))?;
        let directory = self.directory(path.parent().unwrap_or(Path::new("")))?;
        Ok((directory, name.into()))
    }

    pub fn containing_folder(&self, path: &str) -> io::Result<PathBuf> {
        if path.is_empty() {
            let root = platform::real_path(&self.root)?;
            return Ok(root.parent().unwrap_or(&root).to_owned());
        }
        let (parent, name) = self.parent(path)?;
        ordinary_entry(&descriptor(&parent).join(name))?;
        platform::real_path(&parent)
    }

    pub fn list(&self, path: &str) -> io::Result<Vec<Entry>> {
        let directory = self.directory(Path::new(path))?;
        let git = self.git_info(path);
        let mut entries = Vec::new();
        for item in fs::read_dir(descriptor(&directory))? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if name.starts_with(".offish-save-") || git.hides(&name) {
                continue;
            }
            let file_type = item.file_type()?;
            let kind = if file_type.is_dir() {
                "folder"
            } else if file_type.is_file() && is_docx(Path::new(&name)) {
                "docx"
            } else if file_type.is_file() && is_markdown(Path::new(&name)) {
                "markdown"
            } else if file_type.is_file() && is_sheet(Path::new(&name)) {
                "sheet"
            } else if file_type.is_file() {
                "reference"
            } else {
                "unsupported"
            };
            entries.push(Entry {
                name: name.clone(),
                kind,
                label: None,
                hint: None,
                git: git.child_mark(&name).map(str::to_string),
                branch: None,
            });
        }
        entries.sort_by(|a, b| (a.kind != "folder", &a.name).cmp(&(b.kind != "folder", &b.name)));
        Ok(entries)
    }

    fn git_info(&self, relative: &str) -> git::GitInfo {
        let Ok(root) = platform::real_path(&self.root) else {
            return git::GitInfo::plain();
        };
        if !relative.is_empty() && !path_stays_lexical(&root, relative) {
            return git::GitInfo::plain();
        }
        let dir = if relative.is_empty() {
            root
        } else {
            root.join(relative)
        };
        git::GitInfo::describe(&dir)
    }

    pub fn git_summary(&self) -> git::GitInfo {
        self.git_info("")
    }

    pub fn create_entry(
        &self,
        parent: &str,
        name: &str,
        folder: bool,
    ) -> io::Result<Option<String>> {
        let name = entry_name(name)?;
        let directory = open(
            &descriptor(&self.directory(Path::new(parent))?).join("."),
            true,
        )?;
        let _lock = platform::lock(&directory)?;
        let target = descriptor(&directory).join(name);
        if folder {
            fs::create_dir(&target)?;
        } else {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            if is_sheet(name) {
                file.write_all(b"version: 1\n")?;
            }
            if let Err(error) = file.sync_all() {
                return Ok(Some(format!(
                    "The file was created, but could not be synced: {error}"
                )));
            }
        }
        Ok(entry_sync_warning(&directory))
    }

    pub fn contained_regular(&self, path: &Path) -> io::Result<Option<String>> {
        let root = platform::real_path(&self.root)?;
        let Ok(relative) = path.strip_prefix(&root) else {
            return Ok(None);
        };
        if relative.as_os_str().is_empty() {
            return Ok(None);
        }
        let relative = portable_relative(relative)?;
        let relative = relative.as_str();
        let (directory, name) = match self.parent(relative) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let file = match open(&descriptor(&directory).join(name), false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !file.metadata()?.is_file() {
            return Err(invalid("Choose an ordinary file."));
        }
        Ok(Some(relative.to_string()))
    }

    pub(crate) fn read_bounded(&self, relative: &str, limit: u64) -> io::Result<Vec<u8>> {
        let (directory, name) = self.parent(relative)?;
        let mut file = open(&descriptor(&directory).join(name), false)?;
        let metadata = platform::stat(&file)?;
        if !metadata.is_file() {
            return Err(invalid("Choose an ordinary file."));
        }
        if metadata.len() > limit {
            return Err(invalid(&format!(
                "The file exceeds the {} MiB import limit.",
                limit / (1024 * 1024)
            )));
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(invalid(&format!(
                "The file exceeds the {} MiB import limit.",
                limit / (1024 * 1024)
            )));
        }
        let after = platform::stat(&file)?;
        if metadata.len() != after.len()
            || metadata.mtime() != after.mtime()
            || metadata.mtime_nsec() != after.mtime_nsec()
            || metadata.ctime() != after.ctime()
            || metadata.ctime_nsec() != after.ctime_nsec()
        {
            return Err(io::Error::other(
                "The file changed while it was being read. Try again.",
            ));
        }
        Ok(bytes)
    }

    pub(crate) fn prepare_import_destination(&self, parent: &str, name: &str) -> io::Result<File> {
        let directory = self.directory(Path::new(parent))?;
        self.vacant_markdown(&directory, name)?;
        Ok(directory)
    }

    pub(crate) fn publish_new_directory(
        &self,
        parent: &str,
        expected: &File,
        name: &str,
        populate: impl FnOnce(&Path) -> io::Result<()>,
        begin_publication: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<String>> {
        let name_path = entry_name(name)?;
        let directory = open(&descriptor(expected).join("."), true)?;
        let _lock = platform::lock(&directory)?;
        self.verify_import_destination(parent, &directory)?;
        self.vacant_markdown(&directory, name)?;
        let stage = stage_directory(&directory)?;
        let staged = open(&stage.0, true)?;
        populate(&descriptor(&staged))?;
        reject_untrusted_tree(&staged)?;
        sync_tree(&staged)?;
        platform::sync_dir(&staged)?;
        let staged_name = stage
            .0
            .file_name()
            .ok_or_else(|| invalid("The import staging directory disappeared."))?;
        let staged_entry = platform::lstat_path(&stage.0)?;
        if identity(&staged_entry) != identity(&platform::stat(&staged)?) {
            return Err(invalid(
                "The import staging directory changed before publication.",
            ));
        }
        self.verify_import_destination(parent, &directory)?;
        begin_publication()?;
        rename_noreplace(&directory, Path::new(staged_name), &directory, name_path)?;
        stage.retain();
        Ok(entry_sync_warning(&directory))
    }

    fn verify_import_destination(&self, parent: &str, expected: &File) -> io::Result<()> {
        let unchanged = platform::real_path(&self.root)? == Path::new(&self.name)
            && self
                .directory(Path::new(parent))
                .and_then(|current| platform::stat(&current))
                .is_ok_and(|current| {
                    platform::stat(expected)
                        .is_ok_and(|expected| identity(&current) == identity(&expected))
                });
        if !unchanged {
            return Err(invalid(
                "The import destination moved or was replaced. Choose it again.",
            ));
        }
        Ok(())
    }

    pub(crate) fn vacant_markdown(&self, directory: &File, name: &str) -> io::Result<()> {
        let name = entry_name(name)?;
        match fs::symlink_metadata(descriptor(directory).join(name)) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "An entry already uses the proposed filename.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Some(recovery) = self.recovery_directory()? {
            let journal = descriptor(&recovery).join(self.journal_name(directory, name)?);
            if read_pending(&journal)?.is_some() {
                return Err(invalid("The destination has a recovery draft."));
            }
        }
        Ok(())
    }

    pub(crate) fn publish_markdown(
        &self,
        directory: &File,
        name: &str,
        text: &str,
        revalidate: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<(String, Option<String>)> {
        let directory = independent_directory(directory)?;
        let _lock = platform::lock(&directory)?;
        self.vacant_markdown(&directory, name)?;
        let (mut file, stage) = stage_file(&directory)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        let revision = revision(&platform::stat(&file)?, text.as_bytes());
        revalidate()?;
        stage.publish(&directory, Path::new(name))?;
        Ok((revision, entry_sync_warning(&directory)))
    }

    pub fn rename_entry(&self, path: &str, new_name: &str) -> io::Result<Option<String>> {
        let new_name = entry_name(new_name)?;
        let (directory, old_name) = self.parent(path)?;
        let destination = directory.try_clone()?;
        self.relocate(directory, &old_name, destination, new_name, |_| Ok(()))
    }

    pub fn move_entry(&self, path: &str, folder: &str) -> io::Result<Option<String>> {
        let (source, name) = self.parent(path)?;
        let destination = self.directory(Path::new(folder))?;
        self.relocate(source, &name, destination, &name, |_| Ok(()))
    }

    fn relocate(
        &self,
        source: File,
        old_name: &Path,
        destination: File,
        new_name: &Path,
        mut hook: impl FnMut(MoveStep) -> io::Result<()>,
    ) -> io::Result<Option<String>> {
        let old_name = checked_leaf(old_name)?;
        let new_name = checked_leaf(new_name)?;
        let source = independent_directory(&source)?;
        let destination = independent_directory(&destination)?;
        let first = identity(&platform::stat(&source)?);
        let second = identity(&platform::stat(&destination)?);
        // All multi-directory operations take the same lock order.
        let (source_lock, destination_lock) = match first.cmp(&second) {
            std::cmp::Ordering::Less => {
                let source = platform::lock(&source)?;
                (Some(source), Some(platform::lock(&destination)?))
            }
            std::cmp::Ordering::Greater => {
                let destination = platform::lock(&destination)?;
                (Some(platform::lock(&source)?), Some(destination))
            }
            std::cmp::Ordering::Equal => (Some(platform::lock(&source)?), None),
        };
        let target = descriptor(&source).join(old_name);
        let metadata = ordinary_entry(&target)?;
        if first == second && old_name == new_name {
            return Ok(None);
        }
        let source = LockedTarget {
            directory: source,
            name: old_name.into(),
            _lock: source_lock,
        };
        let destination = LockedTarget {
            directory: destination,
            name: new_name.into(),
            _lock: destination_lock,
        };
        let review_move = if metadata.is_file()
            && let Some(recovery) = self.recovery_directory()?
        {
            let journal =
                descriptor(&recovery).join(self.journal_name(&destination.directory, new_name)?);
            if read_pending(&journal)?.is_some() {
                return Err(invalid(
                    "The destination has a recovery draft. Choose another destination.",
                ));
            }
            self.clear_committed_journal(&source.directory, old_name, &recovery)?;
            self.prepare_review_move(&recovery, &source, &destination, &metadata)?
        } else {
            None
        };
        hook(MoveStep::Prepared)?;
        if let Err(error) = rename_noreplace(
            &source.directory,
            old_name,
            &destination.directory,
            new_name,
        ) {
            if let Some(pending) = review_move {
                let _ = pending.finish(None);
            }
            return Err(error);
        }
        hook(MoveStep::Renamed)?;
        let source_warning = entry_sync_warning(&source.directory);
        let warning = if first == second {
            source_warning
        } else {
            let destination_warning = entry_sync_warning(&destination.directory);
            source_warning.or(destination_warning)
        };
        if warning.is_none()
            && let Some(pending) = review_move
            && let Err(error) = pending.finish(Some(&destination))
        {
            return Ok(Some(format!(
                "The entry moved, but its checkpoint location could not be finalized: {error}"
            )));
        }
        Ok(warning)
    }

    fn clear_committed_journal(
        &self,
        source: &File,
        name: &Path,
        recovery: &File,
    ) -> io::Result<()> {
        let journal = descriptor(recovery).join(self.journal_name(source, name)?);
        if let Some(pending) = read_pending(&journal)? {
            let (_, bytes) = snapshot(&descriptor(source).join(name))?;
            if bytes != pending.text.as_bytes() {
                return Err(invalid(
                    "Resolve the interrupted save before changing this file's location.",
                ));
            }
            // A save can have published the bytes just before a directory sync failed.
            platform::sync_dir(source)?;
            fs::remove_file(journal)?;
            platform::sync_dir(recovery)?;
        }
        Ok(())
    }

    pub fn duplicate_entry(&self, path: &str, new_name: &str) -> io::Result<Option<String>> {
        let new_name = entry_name(new_name)?;
        let (directory, old_name) = self.parent(path)?;
        let directory = independent_directory(&directory)?;
        let _lock = platform::lock(&directory)?;
        let original = descriptor(&directory).join(checked_leaf(&old_name)?);
        ordinary_entry(&original)?;
        let destination = descriptor(&directory).join(new_name);
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "An entry already uses that name.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Some(recovery) = self.recovery_directory()? {
            let journal = descriptor(&recovery).join(self.journal_name(&directory, new_name)?);
            if read_pending(&journal)?.is_some() {
                return Err(invalid(
                    "The destination has a recovery draft. Choose another name.",
                ));
            }
        }
        let stage = stage_directory(&directory)?;
        let container = open(&stage.0, true)?;
        copy_entry(&original, &descriptor(&container).join("copy"))?;
        rename_noreplace(&container, Path::new("copy"), &directory, new_name)?;
        Ok(entry_sync_warning(&directory))
    }

    pub fn read(&self, path: &str) -> io::Result<Document> {
        let (directory, name) = self.parent(path)?;
        let (metadata, bytes) = snapshot(&descriptor(&directory).join(&name))?;
        Ok(document(&metadata, bytes))
    }

    pub(crate) fn read_revision_bytes(
        &self,
        path: &str,
        budget: usize,
    ) -> io::Result<(Vec<u8>, String)> {
        let (directory, name) = self.parent(path)?;
        let file = open(&descriptor(&directory).join(name), false)?;
        let (metadata, bytes) = snapshot_up_to(&file, LIMIT.min(budget as u64))?;
        let revision = revision(&metadata, &bytes);
        Ok((bytes, revision))
    }

    pub fn store_markdown_image(
        &self,
        document: &str,
        bytes: &[u8],
    ) -> io::Result<(String, Option<String>)> {
        if bytes.len() as u64 > PREVIEW_IMAGE_LIMIT || !is_markdown(Path::new(document)) {
            return Err(invalid(
                "Choose an image up to 4 MiB and an open Markdown file.",
            ));
        }
        let extension = match bytes {
            [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => "png",
            [255, 216, 255, ..] => "jpg",
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "gif",
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => "webp",
            _ => return Err(invalid("The clipboard does not contain a supported image.")),
        };
        let (parent, name) = self.parent(document)?;
        let file = open(&descriptor(&parent).join(&name), false)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("Choose a regular Markdown file."));
        }
        let destination = descriptor(&parent).join("images");
        match fs::create_dir(&destination) {
            Ok(()) => platform::sync_dir(&parent)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        let directory = open(&destination, true)?;
        let _lock = platform::lock(&directory)?;
        let stem: String = name
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .chars()
            .take(64)
            .collect::<String>()
            .to_ascii_lowercase();
        let stem = if stem.is_empty() {
            "image".to_owned()
        } else {
            format!("{stem}-image")
        };
        let (mut file, mut stage) = stage_file(&directory)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let mut index = 1;
        loop {
            let name = if index == 1 {
                format!("{stem}.{extension}")
            } else {
                format!("{stem}-{index}.{extension}")
            };
            match stage.publish_to(&directory, Path::new(&name)) {
                Ok(()) => return Ok((format!("images/{name}"), entry_sync_warning(&directory))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => index += 1,
                Err(error) => return Err(error),
            }
        }
    }

    pub fn read_preview_image(&self, document: &str, reference: &str) -> io::Result<PreviewImage> {
        let document = Path::new(document);
        if !is_markdown(document)
            || reference.is_empty()
            || reference.starts_with('/')
            || reference.contains([':', '?', '#', '\\', '\0'])
        {
            return Err(invalid(
                "Choose a local image within the document's workspace root.",
            ));
        }
        let mut relative = document.parent().unwrap_or(Path::new("")).to_path_buf();
        if !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(invalid("Invalid Markdown document path."));
        }
        for component in Path::new(reference).components() {
            match component {
                Component::Normal(name) => relative.push(name),
                Component::CurDir => (),
                Component::ParentDir if relative.pop() => (),
                _ => return Err(invalid("Image reference leaves the workspace root.")),
            }
        }
        let mime = match relative
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpeg" | "jpg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            Some("svg") => "image/svg+xml",
            _ => return Err(invalid("Unsupported preview image type.")),
        };
        let path = relative
            .to_str()
            .ok_or_else(|| invalid("Invalid image path."))?;
        let bytes = self.read_bounded_image(path)?;
        Ok(PreviewImage { mime, bytes })
    }

    pub fn read_standalone_image(&self, path: &str) -> io::Result<PreviewImage> {
        let mime = match Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => "image/png",
            Some("svg") => "image/svg+xml",
            _ => return Err(invalid("Choose a PNG or SVG file inside the workspace.")),
        };
        let bytes = self.read_bounded_image(path)?;
        if mime == "image/png" && !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(invalid("The file is not a PNG image."));
        }
        Ok(PreviewImage { mime, bytes })
    }

    fn read_bounded_image(&self, path: &str) -> io::Result<Vec<u8>> {
        let (directory, name) = self.parent(path)?;
        let file = open(&descriptor(&directory).join(name), false)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > PREVIEW_IMAGE_LIMIT {
            return Err(invalid("Preview images must be regular files up to 4 MiB."));
        }
        let mut bytes = Vec::new();
        file.take(PREVIEW_IMAGE_LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > PREVIEW_IMAGE_LIMIT {
            return Err(invalid("Preview image exceeds 4 MiB."));
        }
        Ok(bytes)
    }

    pub fn save(&self, path: &str, base: &str, text: &str) -> io::Result<Save> {
        self.save_with_hook(path, base, text, |_| Ok(()))
    }

    pub fn save_source_edits(
        &self,
        path: &str,
        base: &str,
        batch: &SourceEdits,
    ) -> io::Result<Save> {
        self.save_candidate(
            path,
            base,
            |source| batch.apply(source, LIMIT as usize).map(Cow::Owned),
            |_| Ok(()),
        )
    }

    fn save_with_hook(
        &self,
        path: &str,
        base: &str,
        text: &str,
        hook: impl FnMut(SaveStep) -> io::Result<()>,
    ) -> io::Result<Save> {
        if text.len() as u64 > LIMIT || text.as_bytes().contains(&0) {
            return Err(invalid(
                "Only Markdown and spreadsheet files up to 16 MiB are editable.",
            ));
        }
        self.save_candidate(path, base, |_| Ok(Cow::Borrowed(text)), hook)
    }

    fn save_candidate<'a>(
        &self,
        path: &str,
        base: &str,
        candidate: impl FnOnce(&str) -> io::Result<Cow<'a, str>>,
        mut hook: impl FnMut(SaveStep) -> io::Result<()>,
    ) -> io::Result<Save> {
        let locked = self.locked_document(path)?;
        let target = locked.target();
        let (metadata, bytes) = snapshot(&target)?;
        if revision(&metadata, &bytes) != base {
            return Ok(Save::Conflict {
                disk: document(&metadata, bytes),
            });
        }
        let source = std::str::from_utf8(&bytes)
            .ok()
            .filter(|_| !bytes.contains(&0))
            .ok_or_else(|| invalid("This file cannot be edited as UTF-8 text."))?;
        let candidate = candidate(source)?;
        let text = candidate.as_ref();
        if is_sheet(Path::new(path)) {
            crate::sheet::validate_save(source, text)?;
        }
        if text.as_bytes() == bytes {
            return Ok(Save::Saved {
                revision: base.into(),
            });
        }
        let recovery = self.recovery_directory()?;
        let journal = recovery
            .as_ref()
            .map(|recovery| {
                self.journal_name(&locked.directory, &locked.name)
                    .map(|name| descriptor(recovery).join(name))
            })
            .transpose()?;
        if let Some(journal) = &journal
            && let Some(pending) = read_pending(journal)?
            && pending.text != text
            && pending.text.as_bytes() != bytes
        {
            return Err(invalid(
                "Review the previous interrupted save before replacing its draft.",
            ));
        }
        if let Some(recovery) = &recovery {
            self.check_review_pending(&locked, recovery, base)?;
        }
        let result = locked.replace(base, &metadata, text, |step, _, _| {
            if step == SaveStep::JournalSynced
                && let (Some(recovery), Some(journal)) = (&recovery, &journal)
            {
                let (mut file, pending) = stage_file(recovery)?;
                serde_json::to_writer(&mut file, &Pending { text: text.into() })?;
                file.sync_all()?;
                pending.replace(journal)?;
                platform::sync_dir(recovery)?;
            }
            hook(step)
        })?;
        if matches!(result, Save::Saved { .. })
            && let (Some(recovery), Some(journal)) = (&recovery, &journal)
        {
            // A remaining journal can still recognize the committed bytes.
            if fs::remove_file(journal).is_ok() {
                let _ = platform::sync_dir(recovery);
            }
        }
        Ok(result)
    }

    fn locked_document(&self, path: &str) -> io::Result<LockedTarget> {
        if !is_markdown(Path::new(path)) && !is_sheet(Path::new(path)) {
            return Err(invalid(
                "Only Markdown and spreadsheet files up to 16 MiB are editable.",
            ));
        }
        let (directory, name) = self.parent(path)?;
        // Open an independent descriptor for the lock, including for root files.
        let directory = open(&descriptor(&directory).join("."), true)?;
        let lock = platform::lock(&directory)?;
        // An ancestor may have moved to Trash while we waited. The open
        // directory handle alone would still allow writes into the moved tree.
        let (current_parent, _) = self.parent(path)?;
        if platform::real_path(&self.root)?.to_string_lossy() != self.name
            || identity(&platform::stat(&directory)?) != identity(&platform::stat(&current_parent)?)
        {
            return Err(invalid(
                "The destination folder moved. Reopen it and try again.",
            ));
        }
        Ok(LockedTarget {
            directory,
            name,
            _lock: Some(lock),
        })
    }
}

struct LockedTarget {
    directory: File,
    name: PathBuf,
    _lock: Option<platform::Lock>,
}

#[derive(PartialEq, Eq)]
enum MoveStep {
    Prepared,
    Renamed,
}

impl LockedTarget {
    fn target(&self) -> PathBuf {
        descriptor(&self.directory).join(&self.name)
    }

    /// The caller has already captured the expected revision under the directory lock.
    fn replace(
        &self,
        base: &str,
        metadata: &Stat,
        text: &str,
        mut hook: impl FnMut(SaveStep, &str, &Path) -> io::Result<()>,
    ) -> io::Result<Save> {
        if metadata.nlink() != 1 {
            return Err(invalid(
                "Saving files with multiple hard links is unsupported.",
            ));
        }
        platform::check_replaceable(metadata)?;
        let target = self.target();
        let (mut staged, stage) = stage_file(&self.directory)?;
        let staged_name = PathBuf::from(
            stage
                .0
                .as_ref()
                .and_then(|path| path.file_name())
                .expect("active stage filename"),
        );
        hook(SaveStep::StageWrite, base, &staged_name)?;
        staged.write_all(text.as_bytes())?;
        let source = open(&target, false)?;
        if identity(&platform::stat(&source)?) != identity(metadata) {
            let (current, bytes) = snapshot(&target)?;
            return Ok(Save::Conflict {
                disk: document(&current, bytes),
            });
        }
        preserve_metadata(&source, &staged, metadata)?;
        staged.sync_all()?;
        let postimage = revision(&platform::stat(&staged)?, text.as_bytes());
        hook(SaveStep::JournalSynced, &postimage, &staged_name)?;
        let (current, bytes) = snapshot(&target)?;
        if revision(&current, &bytes) != base {
            return Ok(Save::Conflict {
                disk: document(&current, bytes),
            });
        }
        if change_time(&current) != change_time(metadata) {
            return Err(io::Error::other(
                "File metadata changed while saving. Try again.",
            ));
        }
        // A non-cooperating external writer can still race this final check.
        stage.replace(&target)?;
        hook(SaveStep::Replaced, &postimage, &staged_name)?;
        platform::sync_dir(&self.directory)?;
        Ok(Save::Saved {
            revision: postimage,
        })
    }
}

#[derive(PartialEq, Eq)]
enum SaveStep {
    StageWrite,
    JournalSynced,
    Replaced,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    text: String,
}

fn read_pending(path: &Path) -> io::Result<Option<Pending>> {
    // A JSON control character can occupy six bytes in the journal.
    let Some(pending) = read_private_record::<Pending>(path, 6 * LIMIT + 64)? else {
        return Ok(None);
    };
    if pending.text.len() as u64 > LIMIT || pending.text.contains('\0') {
        return Err(invalid("The saved recovery draft is invalid."));
    }
    Ok(Some(pending))
}

pub(crate) fn stage_file(directory: &File) -> io::Result<(File, Staged)> {
    let parent = descriptor(directory);
    loop {
        let path = parent.join(format!(
            ".offish-save-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((file, Staged(Some(path)))),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

pub(crate) struct Staged(Option<PathBuf>);
impl Staged {
    pub(crate) fn publish(mut self, directory: &File, target: &Path) -> io::Result<()> {
        self.publish_to(directory, target)
    }

    fn publish_to(&mut self, directory: &File, target: &Path) -> io::Result<()> {
        let name = self
            .0
            .as_ref()
            .and_then(|path| path.file_name())
            .expect("active stage");
        rename_noreplace(directory, Path::new(name), directory, target)?;
        self.0 = None;
        Ok(())
    }

    pub(crate) fn replace(mut self, target: &Path) -> io::Result<()> {
        fs::rename(self.0.as_ref().expect("active stage"), target)?;
        self.0 = None;
        Ok(())
    }
}
impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn checked_leaf(path: &Path) -> io::Result<&Path> {
    entry_name(path.to_str().ok_or_else(|| invalid("Invalid filename."))?)
}

pub(crate) fn identity(metadata: &Stat) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn independent_directory(directory: &File) -> io::Result<File> {
    open(&descriptor(directory).join("."), true)
}

fn ordinary_entry(path: &Path) -> io::Result<Stat> {
    let metadata = platform::lstat_path(path)?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(invalid("Only ordinary files and folders are supported."));
    }
    Ok(metadata)
}

/// Workspace-relative paths use `/` on every platform.
fn portable_relative(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| invalid("The file path is not valid UTF-8."))?;
    Ok(if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_string()
    })
}

fn stage_directory(directory: &File) -> io::Result<StagedDirectory> {
    let parent = descriptor(directory);
    loop {
        let path = parent.join(format!(
            ".offish-save-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(StagedDirectory(path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

struct StagedDirectory(PathBuf);
impl StagedDirectory {
    fn retain(mut self) {
        self.0.clear();
    }
}
impl Drop for StagedDirectory {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn copy_entry(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = ordinary_entry(source)?;
    let mut input = open(source, metadata.is_dir())?;
    if identity(&platform::stat(&input)?) != identity(&metadata) {
        return Err(io::Error::other(
            "The source changed while opening it. Try again.",
        ));
    }
    let output = if metadata.is_dir() {
        DirBuilder::new().mode(0o700).create(destination)?;
        let output = open(destination, true)?;
        for child in fs::read_dir(descriptor(&input))? {
            let child = child?;
            let name = child.file_name();
            if name.as_encoded_bytes().starts_with(b".offish-save-") {
                continue;
            }
            copy_entry(&child.path(), &descriptor(&output).join(name))?;
        }
        output
    } else {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(destination)?;
        io::copy(&mut input, &mut output)?;
        output
    };
    preserve_metadata(&input, &output, &metadata)?;
    if metadata.is_dir() {
        platform::sync_dir(&output)?;
    } else {
        output.sync_all()?;
    }
    let after = platform::stat(&input)?;
    if (after.ctime(), after.ctime_nsec(), after.len())
        != (metadata.ctime(), metadata.ctime_nsec(), metadata.len())
    {
        return Err(io::Error::other(
            "The source changed during duplication. Try again.",
        ));
    }
    Ok(())
}

fn entry_sync_warning(directory: &File) -> Option<String> {
    platform::sync_dir(directory).err().map(|error| {
        format!("The change is visible, but its directory could not be synced: {error}")
    })
}

fn entry_name(name: &str) -> io::Result<&Path> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains(['/', '\0'])
        || platform::invalid_name(name)
        || name.starts_with(".offish-save-")
        || !matches!(path.components().next(), Some(Component::Normal(_)))
    {
        return Err(invalid("Enter a single file or folder name."));
    }
    Ok(path)
}

pub(crate) fn is_sheet(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sheet"))
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

fn is_docx(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
}

fn reject_untrusted_tree(root: &File) -> io::Result<()> {
    let mut pending = vec![root.try_clone()?];
    let mut files = 0usize;
    let mut total = 0u64;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(descriptor(&directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid(
                    "Import staging contained a link and was not published.",
                ));
            }
            let child = descriptor(&directory).join(entry.file_name());
            if kind.is_dir() {
                pending.push(open(&child, true)?);
            } else if kind.is_file() {
                let metadata = entry.metadata()?;
                files += 1;
                total = total.saturating_add(metadata.len());
                if files > 10_000 || total > 256 * 1024 * 1024 {
                    return Err(invalid(
                        "Import staging exceeded the result entry or size limit and was not published.",
                    ));
                }
            } else {
                return Err(invalid(
                    "Import staging contained a special file and was not published.",
                ));
            }
        }
    }
    Ok(())
}

fn sync_tree(root: &File) -> io::Result<()> {
    let mut pending = vec![root.try_clone()?];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(descriptor(&directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid(
                    "Import staging contained a link and was not published.",
                ));
            }
            let child = descriptor(&directory).join(entry.file_name());
            if kind.is_dir() {
                pending.push(open(&child, true)?);
            } else if kind.is_file() {
                platform::sync_read_only(&open(&child, false)?)?;
            } else {
                return Err(invalid(
                    "Import staging contained a special file and was not published.",
                ));
            }
        }
        platform::sync_dir(&directory)?;
    }
    Ok(())
}

fn snapshot(path: &Path) -> io::Result<(Stat, Vec<u8>)> {
    let file = open(path, false)?;
    snapshot_file(&file)
}

fn snapshot_file(file: &File) -> io::Result<(Stat, Vec<u8>)> {
    snapshot_up_to(file, LIMIT).map_err(|error| {
        if error.kind() == io::ErrorKind::FileTooLarge {
            invalid("File exceeds the 16 MiB editor limit.")
        } else {
            error
        }
    })
}

fn snapshot_up_to(file: &File, limit: u64) -> io::Result<(Stat, Vec<u8>)> {
    let metadata = platform::stat(file)?;
    if !metadata.is_file() {
        return Err(invalid("Choose an ordinary file."));
    }
    if metadata.len() > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let after = platform::stat(file)?;
    if metadata.len() != after.len()
        || metadata.mtime() != after.mtime()
        || metadata.mtime_nsec() != after.mtime_nsec()
        || metadata.ctime() != after.ctime()
        || metadata.ctime_nsec() != after.ctime_nsec()
    {
        return Err(io::Error::other(
            "File changed while being read. Try again.",
        ));
    }
    Ok((after, bytes))
}

pub(crate) fn checksum(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut text, "{byte:02x}").expect("write to string");
    }
    text
}

fn revision(metadata: &Stat, bytes: &[u8]) -> String {
    format!("{}:{}:{}", metadata.dev(), metadata.ino(), checksum(bytes))
}

fn change_time(stat: &Stat) -> (i64, i64) {
    (stat.ctime(), stat.ctime_nsec())
}

fn document(metadata: &Stat, bytes: Vec<u8>) -> Document {
    let revision = revision(metadata, &bytes);
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|value| !value.contains('\0'));
    let reason = text
        .is_none()
        .then_some("This file is not editable UTF-8 text.");
    Document {
        revision,
        text,
        reason,
    }
}

#[cfg(target_os = "linux")]
fn preserve_metadata(source: &File, staged: &File, metadata: &Stat) -> io::Result<()> {
    let fd = staged.as_raw_fd();
    let current = staged.metadata()?;
    if (current.uid(), current.gid()) != (metadata.uid(), metadata.gid())
        && unsafe { libc::fchown(fd, metadata.uid(), metadata.gid()) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let wanted = attributes(source)?;
    let inherited = attributes(staged)?;
    for name in inherited.keys() {
        if !wanted.contains_key(name) && unsafe { libc::fremovexattr(fd, name.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    for (name, value) in &wanted {
        if inherited.get(name) != Some(value) {
            set_attribute(staged, name, value)?;
        }
    }
    if unsafe { libc::fchmod(fd, metadata.mode() & 0o7777) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let result = staged.metadata()?;
    if (result.uid(), result.gid(), result.mode() & 0o7777)
        != (metadata.uid(), metadata.gid(), metadata.mode() & 0o7777)
        || attributes(staged)? != wanted
    {
        return Err(io::Error::other(
            "The filesystem could not preserve the file metadata.",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn attributes(file: &File) -> io::Result<BTreeMap<CString, Vec<u8>>> {
    let fd = file.as_raw_fd();
    let names =
        read_attribute_bytes(|buffer, size| unsafe { libc::flistxattr(fd, buffer.cast(), size) })?;
    let mut result = BTreeMap::new();
    for name in names
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
    {
        if !name.starts_with(b"user.")
            && name != b"system.posix_acl_access"
            && name != b"system.posix_acl_default"
        {
            return Err(invalid(
                "The file has an unsupported security or filesystem attribute. The draft remains unsaved.",
            ));
        }
        let name = CString::new(name).map_err(io::Error::other)?;
        let value = read_attribute_bytes(|buffer, size| unsafe {
            libc::fgetxattr(fd, name.as_ptr(), buffer, size)
        })?;
        result.insert(name, value);
    }
    Ok(result)
}

#[cfg(target_os = "linux")]
fn read_attribute_bytes(read: impl Fn(*mut libc::c_void, usize) -> isize) -> io::Result<Vec<u8>> {
    let size = read(std::ptr::null_mut(), 0);
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    let mut bytes = vec![0; size as usize];
    let count = read(bytes.as_mut_ptr().cast(), bytes.len());
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    bytes.truncate(count as usize);
    Ok(bytes)
}

#[cfg(target_os = "linux")]
fn set_attribute(file: &File, name: &CStr, value: &[u8]) -> io::Result<()> {
    let status = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_reads_enforce_the_remaining_budget_on_raw_bytes() {
        let path = std::env::temp_dir().join(format!("offish-link-limit-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let _cleanup = TestDirectory(&path);
        let bytes = [0xff, 0, 1, 2];
        fs::write(path.join("input.sheet"), bytes).unwrap();
        let root = Workspace::open(&path).unwrap();
        let error = root
            .read_revision_bytes("input.sheet", bytes.len() - 1)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        let (contents, revision) = root
            .read_revision_bytes("input.sheet", bytes.len())
            .unwrap();
        assert_eq!(contents, bytes);
        assert_eq!(revision, root.read("input.sheet").unwrap().revision);
    }

    #[test]
    fn pasted_images_use_a_sibling_folder_and_never_replace_existing_entries() {
        let path = std::env::temp_dir().join(format!("offish-pasted-image-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let _cleanup = TestDirectory(&path);
        fs::create_dir(path.join("notes")).unwrap();
        fs::write(path.join("notes/My Draft.md"), "Draft").unwrap();
        let root = Workspace::open(&path).unwrap();
        let png = b"\x89PNG\r\n\x1a\nfirst";
        let next_png = b"\x89PNG\r\n\x1a\nsecond";
        let (name, _) = root.store_markdown_image("notes/My Draft.md", png).unwrap();
        assert_eq!(name, "images/my-draft-image.png");
        assert_eq!(
            root.read_preview_image("notes/My Draft.md", &name)
                .unwrap()
                .bytes,
            png
        );
        assert_eq!(
            root.store_markdown_image("notes/My Draft.md", next_png)
                .unwrap()
                .0,
            "images/my-draft-image-2.png"
        );
        assert_eq!(fs::read(path.join("notes").join(name)).unwrap(), png);
        assert!(!path.join("images").exists());
        assert!(
            root.store_markdown_image("notes/My Draft.md", b"not an image")
                .is_err()
        );
        assert!(root.store_markdown_image("notes/missing.md", png).is_err());
        assert!(
            root.store_markdown_image("notes/../outside.md", png)
                .is_err()
        );

        fs::write(path.join("escape.md"), "Draft").unwrap();
        let other = path.join("elsewhere");
        fs::create_dir(&other).unwrap();
        if platform::test_symlink(&other, &path.join("images")) {
            assert!(root.store_markdown_image("escape.md", png).is_err());
            assert_eq!(fs::read_dir(other).unwrap().count(), 0);
        }
    }

    #[test]
    fn containing_folder_resolves_files_directories_and_roots_without_traversal() {
        let path = std::env::temp_dir().join(format!("offish-containing-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let _cleanup = TestDirectory(&path);
        let path = platform::canonicalize(&path).unwrap();
        fs::create_dir(path.join("my folder")).unwrap();
        fs::write(path.join("my folder/file.md"), "hello").unwrap();
        let root = Workspace::open(&path).unwrap();
        assert_eq!(root.containing_folder("").unwrap(), path.parent().unwrap());
        assert_eq!(root.containing_folder("my folder").unwrap(), path);
        assert_eq!(
            root.containing_folder("my folder/file.md").unwrap(),
            path.join("my folder")
        );
        assert!(root.containing_folder("missing").is_err());
        assert!(root.containing_folder("../other").is_err());
        assert!(root.containing_folder("my folder/../my folder").is_err());
        if platform::test_symlink(&path.join("my folder"), &path.join("link")) {
            assert!(root.containing_folder("link/file.md").is_err());
        }
    }

    #[test]
    fn generated_file_publish_never_overwrites_a_late_arrival() {
        let path =
            std::env::temp_dir().join(format!("offish-exclusive-publish-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let _cleanup = TestDirectory(&path);
        let workspace = Workspace::open(&path).unwrap();
        let target = path.join("happy.md");
        let error = workspace
            .publish_markdown(&workspace.root, "happy.md", "Complete poem", || {
                assert!(!target.exists());
                fs::write(&target, "External writer")
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&target).unwrap(), "External writer");
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
    }

    #[test]
    fn interrupted_save_recovers_the_draft_without_overwriting_disk() {
        const CHILD_ROOT: &str = "OFFISH_TEST_INTERRUPTED_SAVE_ROOT";
        const CHILD_STEP: &str = "OFFISH_TEST_INTERRUPTED_SAVE_STEP";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = PathBuf::from(root);
            let workspace = Workspace::open(&root.join("workspace"))
                .unwrap()
                .with_recovery(root.join("private"));
            let initial = workspace.read("brief.md").unwrap();
            workspace
                .save_with_hook("brief.md", &initial.revision, "draft", |step| {
                    let at = if std::env::var(CHILD_STEP).as_deref() == Ok("replaced") {
                        SaveStep::Replaced
                    } else {
                        SaveStep::JournalSynced
                    };
                    if at == step {
                        std::process::exit(73);
                    }
                    Ok(())
                })
                .unwrap();
            panic!("interruption hook was not called");
        }

        let base = std::env::temp_dir().join(format!("offish-recovery-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = TestDirectory(&base);
        let root = base.join("workspace");
        let private = base.join("private");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("brief.md"), "original").unwrap();
        let child = |step| {
            std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workspace::tests::interrupted_save_recovers_the_draft_without_overwriting_disk",
            ])
            .env(CHILD_ROOT, &base)
            .env(CHILD_STEP, step)
            .output()
            .unwrap()
        };
        let before = child("journal");
        assert_eq!(before.status.code(), Some(73), "{before:?}");
        assert_eq!(fs::read(root.join("brief.md")).unwrap(), b"original");
        let journal = fs::read_dir(&private).unwrap().next().unwrap().unwrap();
        #[cfg(unix)]
        assert_eq!(journal.metadata().unwrap().mode() & 0o777, 0o600);
        assert!(platform::private_path(&journal.path()).unwrap());
        fs::write(root.join("brief.md"), "external").unwrap();
        let reopened = Workspace::open(&root).unwrap().with_recovery(private);
        assert_eq!(
            reopened.recovery_draft("brief.md").unwrap().as_deref(),
            Some("draft")
        );
        assert_eq!(reopened.list("").unwrap().len(), 1);
        let rename = reopened.rename_entry("brief.md", "renamed.md").unwrap_err();
        assert!(rename.to_string().contains("Resolve the interrupted save"));
        assert!(!root.join("renamed.md").exists());
        let disk = reopened.read("brief.md").unwrap();
        assert_eq!(disk.text.as_deref(), Some("external"));
        assert!(
            reopened
                .save("brief.md", &disk.revision, "another draft")
                .is_err()
        );
        assert!(matches!(
            reopened.save("brief.md", &disk.revision, "draft").unwrap(),
            Save::Saved { .. }
        ));
        assert!(reopened.recovery_draft("brief.md").unwrap().is_none());
        assert_eq!(fs::read(root.join("brief.md")).unwrap(), b"draft");

        fs::write(root.join("brief.md"), "next original").unwrap();
        let replaced = child("replaced");
        assert_eq!(replaced.status.code(), Some(73), "{replaced:?}");
        assert_eq!(fs::read(root.join("brief.md")).unwrap(), b"draft");
        assert!(reopened.recovery_draft("brief.md").unwrap().is_none());
        let disk = reopened.read("brief.md").unwrap();
        assert!(matches!(
            reopened
                .save("brief.md", &disk.revision, "next edit")
                .unwrap(),
            Save::Saved { .. }
        ));
    }

    #[test]
    fn empty_trash_keeps_nested_interrupted_saves_restorable() {
        let base = std::env::temp_dir().join(format!("offish-draft-trash-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = TestDirectory(&base);
        let root = base.join("workspace");
        fs::create_dir_all(root.join("folder/notes")).unwrap();
        let file = "folder/notes/brief.md";
        fs::write(root.join(file), "original").unwrap();
        let workspace = Workspace::open(&root)
            .unwrap()
            .with_recovery(base.join("private"));
        let revision = workspace.read(file).unwrap().revision;
        assert!(
            workspace
                .save_with_hook(file, &revision, "", |step| {
                    if step == SaveStep::JournalSynced {
                        return Err(io::Error::other("interrupted"));
                    }
                    Ok(())
                })
                .is_err()
        );
        assert!(workspace.discard_recovery(file, "older draft").is_err());
        assert!(workspace.delete_entry("folder").is_err());
        workspace.trash_entry("folder").unwrap();
        assert!(workspace.empty_trash().is_err());
        let items = workspace.list_trash().unwrap();
        assert_eq!(items.len(), 1);
        workspace.restore_entry(&items[0].id).unwrap();
        assert_eq!(workspace.recovery_draft(file).unwrap().as_deref(), Some(""));
        assert_eq!(fs::read(root.join(file)).unwrap(), b"original");
        workspace.discard_recovery(file, "").unwrap();
        {
            let nested = Workspace::open(&root.join("folder")).unwrap();
            {
                let busy = workspace.directory(Path::new("folder/notes")).unwrap();
                let _lock = platform::lock(&busy).unwrap();
                workspace.trash_entry("folder").unwrap();
                assert!(workspace.empty_trash().is_err());
            }
            assert!(
                nested
                    .save("notes/brief.md", &revision, "late save")
                    .is_err()
            );
            assert_eq!(nested.read("notes/brief.md").unwrap().revision, revision);
        }
        workspace.empty_trash().unwrap();
        assert!(workspace.list_trash().unwrap().is_empty());
    }

    #[test]
    fn recovery_records_require_private_bounded_single_link_files_and_valid_text() {
        let base = std::env::temp_dir().join(format!("offish-draft-record-{}", std::process::id()));
        platform::create_private_dir(&base, false).unwrap();
        let _cleanup = TestDirectory(&base);
        let path = base.join("save.json");
        let write = |bytes: &[u8]| {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&path)
                .unwrap();
            file.write_all(bytes).unwrap();
        };
        write(br#"{"text":"ok"}"#);
        assert_eq!(read_pending(&path).unwrap().unwrap().text, "ok");
        assert!(read_private_record::<Pending>(&path, 4).is_err());
        let alias = base.join("alias");
        fs::hard_link(&path, &alias).unwrap();
        assert!(read_pending(&path).is_err());
        fs::remove_file(alias).unwrap();
        write(br#"{"text":"\u0000"}"#);
        assert!(read_pending(&path).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            write(br#"{"text":"private"}"#);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read_pending(&path).is_err());
        }
    }

    #[test]
    fn simulated_io_failures_preserve_disk_and_any_durable_draft() {
        let base = std::env::temp_dir().join(format!("offish-io-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = TestDirectory(&base);
        let root = base.join("workspace");
        fs::create_dir(&root).unwrap();
        let path = root.join("brief.md");
        fs::write(&path, "original").unwrap();
        let workspace = Workspace::open(&root)
            .unwrap()
            .with_recovery(base.join("private"));
        let initial = workspace.read("brief.md").unwrap();

        #[cfg(unix)]
        let (no_space, denied) = (libc::ENOSPC, libc::EACCES);
        #[cfg(windows)]
        let (no_space, denied) = (112, 5);
        for (stage, errno, draft) in [
            (SaveStep::StageWrite, no_space, None),
            (SaveStep::JournalSynced, denied, Some("draft")),
        ] {
            let error = workspace
                .save_with_hook("brief.md", &initial.revision, "draft", |step| {
                    if step == stage {
                        return Err(io::Error::from_raw_os_error(errno));
                    }
                    Ok(())
                })
                .err()
                .expect("the injected failure must prevent saving");
            assert_eq!(error.raw_os_error(), Some(errno));
            assert_eq!(fs::read(&path).unwrap(), b"original");
            assert_eq!(
                workspace.recovery_draft("brief.md").unwrap().as_deref(),
                draft
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_save_preserves_streams_attributes_and_security() {
        use crate::platform::windows::metadata::{
            descriptor_text, extended_attributes, set_extended_attributes, streams,
        };
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

        let base = std::env::temp_dir().join(format!("offish-metadata-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = TestDirectory(&base);
        let target = base.join("brief.md");
        fs::write(&target, "original").unwrap();
        let mut zone = target.as_os_str().to_os_string();
        zone.push(":Zone.Identifier");
        fs::write(&zone, "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        let attribute = (0, b"OFFISH.TEST".to_vec(), b"kept".to_vec());
        set_extended_attributes(
            &OpenOptions::new().write(true).open(&target).unwrap(),
            std::slice::from_ref(&attribute),
        )
        .unwrap();
        // An explicit, non-inherited DACL that differs from the folder's.
        let user = platform::current_user().unwrap().string().unwrap();
        let protected =
            platform::windows::Descriptor::parse(&format!("D:P(A;;FA;;;{user})(A;;FR;;;WD)"))
                .unwrap();
        let file = OpenOptions::new()
            .access_mode(windows_sys::Win32::Storage::FileSystem::WRITE_DAC)
            .open(&target)
            .unwrap();
        assert!(
            unsafe {
                windows_sys::Win32::Security::SetKernelObjectSecurity(
                    std::os::windows::io::AsRawHandle::as_raw_handle(&file) as _,
                    windows_sys::Win32::Security::DACL_SECURITY_INFORMATION,
                    protected.as_ptr(),
                )
            } != 0
        );
        drop(file);
        let status = std::process::Command::new("attrib")
            .args(["+h"])
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        let before = open(&target, false).unwrap();
        let expected_security = descriptor_text(&before).unwrap();
        let expected_streams = streams(&before).unwrap();
        assert_eq!(expected_streams.len(), 1);
        assert_eq!(
            extended_attributes(&before).unwrap(),
            vec![attribute.clone()]
        );
        drop(before);

        let workspace = Workspace::open(&base).unwrap();
        let initial = workspace.read("brief.md").unwrap();
        assert!(matches!(
            workspace
                .save("brief.md", &initial.revision, "saved")
                .unwrap(),
            Save::Saved { .. }
        ));
        let after = open(&target, false).unwrap();
        assert_eq!(descriptor_text(&after).unwrap(), expected_security);
        assert_eq!(streams(&after).unwrap(), expected_streams);
        assert_eq!(extended_attributes(&after).unwrap(), vec![attribute]);
        assert_ne!(
            platform::stat(&after).unwrap().attributes() & FILE_ATTRIBUTE_HIDDEN,
            0
        );
        drop(after);
        assert_eq!(fs::read(&target).unwrap(), b"saved");

        let plain = base.join("plain.md");
        fs::write(&plain, "plain").unwrap();
        let initial = workspace.read("plain.md").unwrap();
        assert!(matches!(
            workspace
                .save("plain.md", &initial.revision, "new plain")
                .unwrap(),
            Save::Saved { .. }
        ));
        assert!(streams(&open(&plain, false).unwrap()).unwrap().is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ordinary_save_preserves_user_attributes_and_access_acl() {
        let base = std::env::temp_dir().join(format!("offish-metadata-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = TestDirectory(&base);
        let target = base.join("brief.md");
        fs::write(&target, "original").unwrap();
        let before = open(&target, false).unwrap();
        set_attribute(&before, c"user.offish_test", b"metadata").unwrap();
        // Linux POSIX ACL xattr v2, including one named user followed by a mask.
        let uid = unsafe { libc::geteuid() };
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, permissions, id) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, uid),
            (4, 0, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(permissions.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        set_attribute(&before, c"system.posix_acl_access", &acl).unwrap();
        let expected = attributes(&before).unwrap();
        let metadata = before.metadata().unwrap();
        let workspace = Workspace::open(&base).unwrap();
        let initial = workspace.read("brief.md").unwrap();
        assert!(matches!(
            workspace
                .save("brief.md", &initial.revision, "saved")
                .unwrap(),
            Save::Saved { .. }
        ));
        let after = open(&target, false).unwrap();
        assert_eq!(attributes(&after).unwrap(), expected);
        let result = after.metadata().unwrap();
        assert_eq!(
            (result.uid(), result.gid(), result.mode()),
            (metadata.uid(), metadata.gid(), metadata.mode())
        );
        assert_eq!(fs::read(target).unwrap(), b"saved");

        let plain = base.join("plain.md");
        fs::write(&plain, "plain").unwrap();
        assert!(
            attributes(&open(&plain, false).unwrap())
                .unwrap()
                .is_empty()
        );
        let parent = open(&base, true).unwrap();
        set_attribute(&parent, c"system.posix_acl_default", &acl).unwrap();
        let (inherited, _stage) = stage_file(&parent).unwrap();
        assert!(
            attributes(&inherited)
                .unwrap()
                .contains_key(c"system.posix_acl_access")
        );
        let initial = workspace.read("plain.md").unwrap();
        assert!(matches!(
            workspace
                .save("plain.md", &initial.revision, "new plain")
                .unwrap(),
            Save::Saved { .. }
        ));
        assert!(
            attributes(&open(&plain, false).unwrap())
                .unwrap()
                .is_empty()
        );
    }

    struct TestDirectory<'a>(&'a Path);
    impl Drop for TestDirectory<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
}
