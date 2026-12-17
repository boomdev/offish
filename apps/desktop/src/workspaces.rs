//! Local workspace settings and root routing for the desktop.
use crate::platform::{self, OpenOptionsExt};
use crate::workspace::{Entry, Workspace};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SavedWorkspace {
    pub id: u64,
    pub roots: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub retired_root_ids: BTreeSet<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_documents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_document: Option<String>,
}

impl SavedWorkspace {
    fn root_ids(&self) -> impl Iterator<Item = usize> + '_ {
        (0..)
            .filter(|id| !self.retired_root_ids.contains(id))
            .take(self.roots.len())
    }

    fn root_position(&self, id: usize) -> Option<usize> {
        self.root_ids().position(|key| key == id)
    }

    pub fn name(&self) -> String {
        if let Some(name) = &self.custom_name {
            return name.clone();
        }
        let Some(root) = self.roots.first() else {
            return "Workspace".into();
        };
        let first = root_label(root);
        if self.roots.len() == 1 {
            first
        } else {
            format!("{first} + {}", self.roots.len() - 1)
        }
    }
}

fn root_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownPreview {
    #[default]
    Wysiwyg,
    Visible,
}

impl MarkdownPreview {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wysiwyg => "wysiwyg",
            Self::Visible => "visible",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "wysiwyg" => Some(Self::Wysiwyg),
            "visible" => Some(Self::Visible),
            _ => None,
        }
    }

    fn is_default(value: &Self) -> bool {
        *value == Self::Wysiwyg
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Catalog {
    pub last: Option<u64>,
    pub saved: Vec<SavedWorkspace>,
    #[serde(default)]
    pub suppress_workspace_ai_notice: bool,
    #[serde(default, skip_serializing_if = "MarkdownPreview::is_default")]
    pub markdown_preview: MarkdownPreview,
}

impl Catalog {
    pub fn recent(&self) -> Option<&SavedWorkspace> {
        self.saved.iter().find(|entry| Some(entry.id) == self.last)
    }

    pub fn reopen(&mut self, id: u64) -> io::Result<SavedWorkspace> {
        let entry = self
            .saved
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| io::Error::other("This saved workspace is unavailable."))?;
        self.last = Some(id);
        Ok(entry.clone())
    }

    pub fn rename(&mut self, id: u64, name: &str) -> io::Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Enter a workspace name on a single line.",
            ));
        }
        let entry = self
            .saved
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| io::Error::other("This saved workspace is unavailable."))?;
        entry.custom_name = Some(name.into());
        Ok(entry.name())
    }

    pub fn add_roots(
        &mut self,
        current: &SavedWorkspace,
        roots: Vec<PathBuf>,
    ) -> io::Result<SavedWorkspace> {
        let entry = self
            .saved
            .iter_mut()
            .find(|entry| entry.id == current.id)
            .ok_or_else(|| io::Error::other("This saved workspace is unavailable."))?;
        if entry.retired_root_ids != current.retired_root_ids
            || !entry.roots.starts_with(&current.roots)
        {
            return Err(io::Error::other(
                "This workspace changed on disk. Reopen it before adding folders.",
            ));
        }
        for root in roots {
            if !entry.roots.contains(&root) {
                entry.roots.push(root);
            }
        }
        self.last = Some(entry.id);
        Ok(entry.clone())
    }

    pub fn remove_root(
        &mut self,
        current: &SavedWorkspace,
        id: usize,
    ) -> io::Result<SavedWorkspace> {
        let entry = self
            .saved
            .iter_mut()
            .find(|entry| entry.id == current.id)
            .ok_or_else(|| io::Error::other("This saved workspace is unavailable."))?;
        if entry.roots != current.roots || entry.retired_root_ids != current.retired_root_ids {
            return Err(io::Error::other(
                "This workspace changed on disk. Reopen it before removing a folder.",
            ));
        }
        let position = entry
            .root_position(id)
            .ok_or_else(|| io::Error::other("This folder is no longer in the workspace."))?;
        entry.roots.remove(position);
        entry.retired_root_ids.insert(id);
        Ok(entry.clone())
    }

    pub fn remember(&mut self, roots: Vec<PathBuf>) -> io::Result<SavedWorkspace> {
        let entry = if let Some(entry) = self.saved.iter().find(|entry| entry.roots == roots) {
            entry.clone()
        } else {
            let id = self
                .saved
                .iter()
                .map(|entry| entry.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Workspace ID limit reached."))?;
            let entry = SavedWorkspace {
                id,
                roots,
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            };
            self.saved.push(entry.clone());
            entry
        };
        self.last = Some(entry.id);
        Ok(entry)
    }

    pub fn set_open_documents(
        &mut self,
        current: &SavedWorkspace,
        paths: Vec<String>,
        active: Option<String>,
    ) -> io::Result<SavedWorkspace> {
        let entry = self
            .saved
            .iter_mut()
            .find(|entry| entry.id == current.id)
            .ok_or_else(|| io::Error::other("This saved workspace is unavailable."))?;
        if entry.roots != current.roots || entry.retired_root_ids != current.retired_root_ids {
            return Err(io::Error::other(
                "This workspace changed on disk. Reopen it before updating open files.",
            ));
        }
        let mut open_documents = Vec::new();
        for path in paths {
            if !valid_document_path(&path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Choose a file inside this workspace.",
                ));
            }
            if !open_documents.contains(&path) {
                open_documents.push(path);
            }
        }
        if open_documents.len() > 32 {
            return Err(io::Error::other(
                "Close a file before opening more than 32 documents.",
            ));
        }
        if active
            .as_ref()
            .is_some_and(|path| !open_documents.contains(path))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The active file is not open.",
            ));
        }
        entry.open_documents = open_documents;
        entry.active_document = active;
        Ok(entry.clone())
    }
}

fn valid_document_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !path.chars().any(char::is_control)
}

pub struct CatalogStore(PathBuf);

impl CatalogStore {
    pub fn new(directory: PathBuf) -> Self {
        Self(directory)
    }

    pub fn load(&self) -> io::Result<Catalog> {
        let path = self.0.join("workspaces.json");
        let file = match platform::open_with(OpenOptions::new().read(true), &path, false, false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Catalog::default()),
            Err(error) => return Err(error),
        };
        Ok(serde_json::from_reader(file)?)
    }

    pub fn update<T>(&self, update: impl FnOnce(&mut Catalog) -> io::Result<T>) -> io::Result<T> {
        platform::create_private_dir(&self.0, true)?;
        let lock = platform::open_with(
            OpenOptions::new().write(true).create(true).mode(0o600),
            &self.0.join("workspaces.lock"),
            false,
            false,
        )?;
        lock.lock()?;
        let mut catalog = self.load()?;
        let result = update(&mut catalog)?;
        let staging = self.0.join("workspaces.json.pending");
        let mut file = platform::open_with(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600),
            &staging,
            false,
            false,
        )?;
        serde_json::to_writer_pretty(&mut file, &catalog)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&staging, self.0.join("workspaces.json"))?;
        platform::sync_dir_path(&self.0)?;
        Ok(result)
    }
}

pub struct ActiveWorkspace {
    pub record: SavedWorkspace,
    roots: Vec<Option<Workspace>>,
    // A worker's cloned directory handles can outlive workspace access.
    root_access: std::sync::Arc<()>,
}

impl ActiveWorkspace {
    pub fn open(record: SavedWorkspace, recovery: &Path) -> Self {
        let roots = record
            .roots
            .iter()
            .map(|path| open_root(path, recovery))
            .collect();
        Self {
            record,
            roots,
            root_access: Default::default(),
        }
    }

    pub fn extend(&mut self, record: SavedWorkspace, recovery: &Path) {
        // Saved root order is append-only. Keep existing handles and routing
        // keys so open tabs still refer to the same directories.
        for (index, path) in record.roots.iter().enumerate() {
            if let Some(root) = self.roots.get_mut(index) {
                if root.is_none() {
                    *root = open_root(path, recovery);
                }
            } else {
                self.roots.push(open_root(path, recovery));
            }
        }
        self.record = record;
    }

    pub(crate) fn root_access(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.root_access)
    }

    pub fn remove_root(&mut self, record: SavedWorkspace, position: usize) {
        self.root_access = Default::default();
        self.roots.remove(position);
        self.record = record;
    }

    pub fn root_position(&self, path: &str) -> io::Result<(usize, usize)> {
        let id =
            root_id(path).ok_or_else(|| io::Error::other("Choose a workspace root folder."))?;
        let position = self
            .record
            .root_position(id)
            .ok_or_else(|| io::Error::other("This workspace root is unavailable."))?;
        Ok((id, position))
    }

    pub fn root_entries(&self) -> Vec<Entry> {
        self.record
            .root_ids()
            .zip(self.record.roots.iter().zip(&self.roots))
            .map(|(id, (path, root))| {
                let summary = root.as_ref().map(Workspace::git_summary);
                Entry {
                    name: format!("root-{id}"),
                    kind: if root.is_some() {
                        "root"
                    } else {
                        "unavailable"
                    },
                    label: Some(root_label(path)),
                    hint: Some(path.display().to_string()),
                    git: summary.as_ref().and_then(|info| {
                        (info.state == crate::workspace::git::GitState::Unavailable)
                            .then(|| "unavailable".to_string())
                    }),
                    branch: summary.and_then(|info| info.branch),
                }
            })
            .collect()
    }

    pub fn route<'a>(&self, path: &'a str) -> io::Result<(usize, &Workspace, &'a str)> {
        let (key, relative) = path.split_once('/').unwrap_or((path, ""));
        let (id, position) = self.root_position(key)?;
        let root = self.roots[position]
            .as_ref()
            .ok_or_else(|| io::Error::other("This workspace root is unavailable."))?;
        Ok((id, root, relative))
    }

    pub fn available_roots(&self) -> impl Iterator<Item = (usize, &Workspace)> {
        self.record
            .root_ids()
            .zip(&self.roots)
            .filter_map(|(id, root)| Some((id, root.as_ref()?)))
    }

    pub(crate) fn reference_label(&self, path: &str) -> io::Result<String> {
        let (index, workspace, relative) = self.route(path)?;
        let root = root_label(Path::new(&workspace.name));
        let root = if root.starts_with('/') {
            format!("root-{index}")
        } else if self
            .record
            .roots
            .iter()
            .filter(|path| root_label(path) == root)
            .count()
            > 1
        {
            format!("{root} (root-{index})")
        } else {
            root
        };
        Ok(if relative.is_empty() {
            root
        } else {
            format!("{root}/{relative}")
        })
    }

    pub fn empty_trash(&self) -> io::Result<()> {
        let mut errors = Vec::new();
        for (path, root) in self.record.roots.iter().zip(&self.roots) {
            match root {
                Some(root) => {
                    if let Err(error) = root.empty_trash() {
                        errors.push(format!("{}: {error}", path.display()));
                    }
                }
                None => errors.push(format!("{}: root is unavailable", path.display())),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "Some Trash contents may remain. {}",
                errors.join("; ")
            )))
        }
    }

    pub fn selected_file(&self, path: &Path) -> io::Result<Option<String>> {
        // Choose the deepest root when roots overlap.
        let mut candidates: Vec<_> = self.available_roots().collect();
        candidates
            .sort_by_key(|(_, root)| std::cmp::Reverse(Path::new(&root.name).components().count()));
        for (index, root) in candidates {
            if let Some(relative) = root.selected_file(path)? {
                return Ok(Some(format!("root-{index}/{relative}")));
            }
        }
        Ok(None)
    }
}

fn root_id(key: &str) -> Option<usize> {
    let id = key.strip_prefix("root-")?.parse().ok()?;
    (key == format!("root-{id}")).then_some(id)
}

fn open_root(path: &Path, recovery: &Path) -> Option<Workspace> {
    // A saved path that now resolves elsewhere stays unavailable.
    let workspace = Workspace::open(path).ok()?;
    if Path::new(&workspace.name) != path {
        return None;
    }
    Some(workspace.with_recovery(recovery.into()))
}

pub fn canonical_roots(paths: Vec<PathBuf>) -> io::Result<Vec<PathBuf>> {
    let mut roots = Vec::new();
    for path in paths {
        let path = crate::platform::canonicalize(&path)?;
        if !path.is_dir() || path.to_str().is_none() {
            return Err(io::Error::other("Choose a local folder with a UTF-8 path."));
        }
        if !roots.contains(&path) {
            roots.push(path);
        }
    }
    if roots.is_empty() {
        return Err(io::Error::other("Choose at least one root folder."));
    }
    Ok(roots)
}
