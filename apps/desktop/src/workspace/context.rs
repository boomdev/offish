//! Read-only snapshots for explicit conversation attachments.

pub mod history;

use super::search::{resolved_location, rules};
use super::{Workspace, descriptor, document, identity, is_markdown, open, snapshot_file};
use crate::platform::{self, MetadataExt, Stat};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const FILE_BYTES: u64 = 4096;
/// An explicitly named file uses the same budget as an approved document.
const MENTION_BYTES: u64 = 48 * 1024;
enum Origin<'a> {
    Named(Option<&'a str>),
    Folder,
}

const FILES: usize = 8;
const ENTRIES: usize = 256;
const DEPTH: usize = 8;
const PATH_DEPTH: usize = 32;

#[derive(Clone, Serialize)]
pub struct Snippet {
    pub path: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Local binding only. The grant creates a separate provider-facing descriptor.
pub(crate) struct TextSource {
    pub path: String,
    pub revision: String,
    pub bytes: u64,
}

pub struct ContextReader {
    pub(crate) allow_text_references: bool,
    pub(crate) references: Vec<TextSource>,
    private: Vec<PathBuf>,
    private_ids: Vec<(u64, u64)>,
    selection_id: Option<(u64, u64)>,
    entries_left: usize,
    pub files: Vec<Snippet>,
    pub limited: bool,
}

impl ContextReader {
    pub fn new(private_paths: &[PathBuf]) -> Self {
        let private: Vec<_> = private_paths
            .iter()
            .filter_map(|path| resolved_location(path))
            .collect();
        let private_ids = private
            .iter()
            .filter_map(|path| {
                platform::stat_path(path)
                    .ok()
                    .map(|metadata| identity(&metadata))
            })
            .collect();
        Self {
            private,
            private_ids,
            selection_id: None,
            allow_text_references: false,
            references: Vec::new(),
            entries_left: ENTRIES,
            files: Vec::new(),
            limited: false,
        }
    }

    pub fn selection_document(
        &mut self,
        workspace: &Workspace,
        path: &str,
    ) -> io::Result<super::Document> {
        if !is_markdown(Path::new(path)) {
            return Err(io::Error::other("Choose a saved Markdown selection."));
        }
        self.reference_document(workspace, path)
    }

    pub(crate) fn reference_document(
        &mut self,
        workspace: &Workspace,
        path: &str,
    ) -> io::Result<super::Document> {
        let (file, _, root) = self.resolve(workspace, path, false)?;
        let (metadata, bytes) = snapshot_file(&file)?;
        self.check_handle(&file, &root, &metadata, false)?;
        self.selection_id = Some(identity(&metadata));
        Ok(document(&metadata, bytes))
    }

    pub(crate) fn creation_parent(
        &self,
        workspace: &Workspace,
        path: &str,
    ) -> io::Result<(File, String)> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if !visible_name(name) || !is_markdown(Path::new(name)) || name.contains('\0') {
            return Err(io::Error::other("Choose a visible Markdown filename."));
        }
        let (directory, mut rules, root) = self.resolve(workspace, parent, true)?;
        if root != Path::new(&workspace.name)
            || platform::real_path(&directory)? != root.join(parent)
        {
            return Err(io::Error::other(
                "The destination folder moved. Reopen it and try again.",
            ));
        }
        rules.push(rules::DirectoryRules::read(&directory, parent).map_err(|_| excluded())?);
        if rules::excluded(&rules, path, name, false) {
            return Err(excluded());
        }
        Ok((directory, name.into()))
    }

    pub fn mention(
        &mut self,
        workspace: &Workspace,
        root_index: usize,
        path: &str,
        directory: bool,
        expected: Option<&str>,
    ) -> io::Result<()> {
        if expected.is_some() && (directory || !is_markdown(Path::new(path))) {
            return Err(io::Error::other("Choose a saved Markdown document."));
        }
        let (handle, mut rules, root) = self.resolve(workspace, path, directory)?;
        if directory {
            self.folder(&handle, &root, root_index, path, &mut rules, 0);
            Ok(())
        } else {
            self.snippet(&handle, &root, root_index, path, Origin::Named(expected))
        }
    }

    pub(crate) fn check_folder(&self, workspace: &Workspace, path: &str) -> io::Result<()> {
        self.resolve(workspace, path, true).map(|_| ())
    }

    pub(crate) fn open_confined(
        &self,
        workspace: &Workspace,
        path: &str,
        directory: bool,
    ) -> io::Result<File> {
        let mut handle = workspace.root.try_clone()?;
        let root = platform::real_path(&handle)?;
        if root.components().any(|part| part.as_os_str() == ".git") {
            return Err(excluded());
        }
        self.check_handle(&handle, &root, &platform::stat(&handle)?, true)?;
        let mut rules = Vec::new();
        let mut prefix = String::new();
        if path.is_empty() && directory {
            return Ok(handle);
        }
        if path.len() > 4096 {
            return Err(excluded());
        }
        let mut names = path.split('/').peekable();
        while let Some(name) = names.next() {
            if !visible_name(name) || rules.len() == PATH_DEPTH {
                return Err(excluded());
            }
            rules.push(rules::DirectoryRules::read(&handle, &prefix).map_err(|_| excluded())?);
            prefix = join(&prefix, name);
            let is_dir = names.peek().is_some() || directory;
            if rules::excluded(&rules, &prefix, name, is_dir) {
                return Err(excluded());
            }
            handle = open(&descriptor(&handle).join(name), is_dir).map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    io::Error::new(io::ErrorKind::NotFound, "The requested file was not found.")
                } else {
                    excluded()
                }
            })?;
            self.check_handle(&handle, &root, &platform::stat(&handle)?, is_dir)?;
        }
        Ok(handle)
    }

    pub(crate) fn read_bounded_bytes(
        &self,
        workspace: &Workspace,
        path: &str,
        limit: u64,
    ) -> io::Result<Vec<u8>> {
        let file = self.open_confined(workspace, path, false)?;
        let root = platform::real_path(&workspace.root)?;
        let metadata = platform::stat(&file)?;
        self.check_handle(&file, &root, &metadata, false)?;
        if metadata.len() > limit {
            return Err(io::Error::other(format!(
                "This file exceeds the {} MiB size limit.",
                (limit / (1024 * 1024)).max(1)
            )));
        }
        let mut bytes = Vec::new();
        (&file).take(limit + 1).read_to_end(&mut bytes)?;
        let after = platform::stat(&file)?;
        self.check_handle(&file, &root, &after, false)?;
        if bytes.len() as u64 > limit
            || bytes.len() as u64 != after.len()
            || metadata.ctime() != after.ctime()
            || metadata.ctime_nsec() != after.ctime_nsec()
            || metadata.mtime() != after.mtime()
            || metadata.mtime_nsec() != after.mtime_nsec()
        {
            return Err(io::Error::other(
                "A bundle file changed while being read or exceeded its size limit.",
            ));
        }
        Ok(bytes)
    }

    pub(crate) fn read_bounded_text(
        &self,
        workspace: &Workspace,
        path: &str,
        limit: u64,
    ) -> io::Result<String> {
        let bytes = self.read_bounded_bytes(workspace, path, limit)?;
        String::from_utf8(bytes)
            .ok()
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| io::Error::other("Bundle text must be valid UTF-8 without NUL bytes."))
    }

    pub(crate) fn list_markdown_siblings(
        &self,
        workspace: &Workspace,
        folder: &str,
    ) -> io::Result<Vec<String>> {
        let directory = self.open_confined(workspace, folder, true)?;
        let mut names = Vec::new();
        for entry in fs::read_dir(descriptor(&directory))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !visible_name(&name) || !is_markdown(Path::new(&name)) {
                continue;
            }
            let kind = entry.file_type()?;
            if !kind.is_dir() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn resolve(
        &self,
        workspace: &Workspace,
        path: &str,
        directory: bool,
    ) -> io::Result<(File, Vec<rules::DirectoryRules>, PathBuf)> {
        let mut handle = workspace.root.try_clone()?;
        let root = platform::real_path(&handle)?;
        if root.components().any(|part| part.as_os_str() == ".git") {
            return Err(excluded());
        }
        self.check_handle(&handle, &root, &platform::stat(&handle)?, true)?;
        let mut rules = Vec::new();
        let mut prefix = String::new();
        if path.is_empty() && directory {
            return Ok((handle, rules, root));
        }
        if path.len() > 4096 {
            return Err(excluded());
        }
        let mut names = path.split('/').peekable();
        while let Some(name) = names.next() {
            if !visible_name(name) || rules.len() == PATH_DEPTH {
                return Err(excluded());
            }
            rules.push(rules::DirectoryRules::read(&handle, &prefix).map_err(|_| excluded())?);
            prefix = join(&prefix, name);
            let is_dir = names.peek().is_some() || directory;
            if rules::excluded(&rules, &prefix, name, is_dir) {
                return Err(excluded());
            }
            handle = open(&descriptor(&handle).join(name), is_dir).map_err(|_| excluded())?;
            self.check_handle(&handle, &root, &platform::stat(&handle)?, is_dir)?;
        }
        Ok((handle, rules, root))
    }

    fn check_handle(
        &self,
        file: &File,
        root: &Path,
        metadata: &Stat,
        directory: bool,
    ) -> io::Result<()> {
        let location = platform::real_path(file)?;
        if !location.starts_with(root)
            || self
                .private
                .iter()
                .any(|private| location.starts_with(private))
            || self.private_ids.contains(&identity(metadata))
            || if directory {
                !metadata.is_dir()
            } else {
                !metadata.is_file() || metadata.nlink() != 1
            }
        {
            return Err(excluded());
        }
        Ok(())
    }

    fn folder(
        &mut self,
        directory: &File,
        root: &Path,
        root_index: usize,
        relative: &str,
        rules: &mut Vec<rules::DirectoryRules>,
        depth: usize,
    ) {
        if depth >= DEPTH
            || self.entries_left == 0
            || self.files.len() + self.references.len() >= FILES
        {
            self.limited = true;
            return;
        }
        let (Ok(local), Ok(entries)) = (
            rules::DirectoryRules::read(directory, relative),
            fs::read_dir(descriptor(directory)),
        ) else {
            self.limited = true;
            return;
        };
        let mut entries: Vec<_> = entries.take(self.entries_left + 1).collect();
        if entries.len() > self.entries_left {
            entries.pop();
            self.limited = true;
        }
        self.entries_left -= entries.len();
        entries.sort_by_cached_key(|entry| entry.as_ref().ok().map(|entry| entry.file_name()));
        rules.push(local);
        for entry in entries {
            if self.files.len() + self.references.len() >= FILES {
                self.limited = true;
                break;
            }
            let Ok(entry) = entry else {
                self.limited = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                self.limited = true;
                continue;
            };
            if !visible_name(&name) || !(kind.is_dir() || kind.is_file()) {
                continue;
            }
            let path = join(relative, &name);
            if rules::excluded(rules, &path, &name, kind.is_dir()) {
                continue;
            }
            let Ok(handle) = open(&descriptor(directory).join(&name), kind.is_dir()) else {
                self.limited = true;
                continue;
            };
            if kind.is_dir() {
                if platform::stat(&handle)
                    .is_ok_and(|metadata| self.check_handle(&handle, root, &metadata, true).is_ok())
                {
                    self.folder(&handle, root, root_index, &path, rules, depth + 1);
                }
            } else if self
                .snippet(&handle, root, root_index, &path, Origin::Folder)
                .is_err()
            {
                self.limited = true;
            }
        }
        rules.pop();
    }

    fn snippet(
        &mut self,
        file: &File,
        root: &Path,
        root_index: usize,
        relative: &str,
        origin: Origin<'_>,
    ) -> io::Result<()> {
        let verify = |revision: &str| {
            if matches!(origin, Origin::Named(Some(expected)) if revision != expected) {
                return Err(io::Error::other(
                    "The active document changed on disk. Reopen it or remove it from Ask.",
                ));
            }
            Ok(())
        };
        let limit = match origin {
            Origin::Named(_) => MENTION_BYTES,
            Origin::Folder => FILE_BYTES,
        };
        let path = format!("root-{root_index}/{relative}");
        if self.files.iter().any(|item| item.path == path)
            || self.references.iter().any(|item| item.path == path)
        {
            return Ok(());
        }
        let metadata = platform::stat(file)?;
        self.check_handle(file, root, &metadata, false)?;
        if Some(identity(&metadata)) == self.selection_id {
            // The active document already has its own, possibly narrower snapshot.
            return Ok(());
        }
        let paged = self.allow_text_references
            && matches!(origin, Origin::Named(_))
            && super::research::supported_text(relative);
        if !paged && self.files.len() + self.references.len() >= FILES {
            return Err(too_many());
        }
        // Keep initial snapshots small. Additional files stay independently readable.
        if metadata.len() > limit || (paged && self.files.len() >= FILES) {
            if matches!(origin, Origin::Folder) || (!paged && !is_markdown(Path::new(relative))) {
                return Err(too_large(limit));
            }
            if !self.allow_text_references {
                return Err(io::Error::other(
                    "This chat cannot retrieve Markdown files over 48 KiB. Attach a shorter passage instead.",
                ));
            }
            // Hash the same confined, stable snapshot used for saved selections.
            // Retain no document text after validating it.
            let (after, bytes) = snapshot_file(file)?;
            self.check_handle(file, root, &after, false)?;
            if after.len() != metadata.len() || bytes.len() as u64 != after.len() {
                return Err(io::Error::other(
                    "The document changed. Prepare the context again.",
                ));
            }
            let saved = document(&after, bytes);
            verify(&saved.revision)?;
            if saved.text.is_none() {
                return Err(io::Error::other("Choose a saved UTF-8 text document."));
            }
            self.references.push(TextSource {
                path,
                revision: saved.revision,
                bytes: after.len(),
            });
            return Ok(());
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        let after = platform::stat(file)?;
        self.check_handle(file, root, &after, false)?;
        if bytes.len() as u64 > limit
            || bytes.len() as u64 != after.len()
            || metadata.ctime() != after.ctime()
            || metadata.ctime_nsec() != after.ctime_nsec()
            || metadata.mtime() != after.mtime()
            || metadata.mtime_nsec() != after.mtime_nsec()
        {
            return Err(io::Error::other(
                "A reference changed while being read or exceeded the limit.",
            ));
        }
        if matches!(origin, Origin::Named(Some(_))) {
            verify(&super::revision(&after, &bytes))?;
        }
        let text = String::from_utf8(bytes)
            .ok()
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| io::Error::other("References must be UTF-8 text."))?;
        self.files.push(Snippet {
            path,
            text,
            label: None,
        });
        Ok(())
    }
}

fn excluded() -> io::Error {
    io::Error::other("This entry is unavailable for conversation context.")
}

fn too_many() -> io::Error {
    io::Error::other("References are limited to eight text files.")
}

fn too_large(limit: u64) -> io::Error {
    io::Error::other(format!(
        "A referenced file must be UTF-8 text of at most {} KiB.",
        limit / 1024
    ))
}

fn visible_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.chars().any(char::is_control)
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}
