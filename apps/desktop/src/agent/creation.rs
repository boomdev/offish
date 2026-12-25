use crate::{
    workspace::{Workspace, context::ContextReader, identity},
    workspaces::ActiveWorkspace,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, io, path::PathBuf};

use super::REPLACEMENT_BYTES;

#[derive(Clone, Serialize)]
pub(super) struct Folder {
    #[serde(skip)]
    pub(super) key: String,
    pub(super) label: String,
}

impl Folder {
    pub(super) fn for_request(workspace: &ActiveWorkspace, folder: Option<&str>) -> Option<Self> {
        let roots = workspace.root_entries();
        let key = folder
            .filter(|path| workspace.route(path).is_ok())
            .or_else(|| {
                roots
                    .iter()
                    .find(|entry| entry.kind == "root")
                    .map(|entry| entry.name.as_str())
            })?;
        let (_, _, relative) = workspace.route(key).ok()?;
        let root_key = key.split('/').next()?;
        let label = roots
            .iter()
            .find(|entry| entry.name == root_key)?
            .label
            .as_ref()?;
        Some(Self {
            key: key.into(),
            label: if relative.is_empty() {
                label.clone()
            } else {
                format!("{label}/{relative}")
            },
        })
    }

    fn destination(&self, workspace: &ActiveWorkspace, path: &str) -> io::Result<String> {
        if path.len() > 4096
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            return Err(io::Error::other(
                "Choose a relative path for the new Markdown file.",
            ));
        }
        if let Some((prefix, relative)) = path.split_once('/') {
            if prefix.starts_with("root-") && workspace.root_position(prefix).is_ok() {
                return Ok(format!("{prefix}/{relative}"));
            }
            let roots = workspace.root_entries();
            let mut matches = roots
                .iter()
                .filter(|entry| entry.label.as_deref() == Some(prefix));
            if let Some(entry) = matches.next() {
                if matches.next().is_some() {
                    return Err(io::Error::other(
                        "Multiple workspace roots have that name. Use a path relative to the selected folder.",
                    ));
                }
                return Ok(format!("{}/{relative}", entry.name));
            }
        }
        Ok(format!("{}/{path}", self.key))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    pub(super) path: String,
    pub(super) text: String,
}

pub(super) struct Pending {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) text: String,
    pub(super) parent: (u64, u64),
    sources: Vec<(String, String)>,
    access: Option<std::sync::Weak<()>>,
}

#[derive(Serialize)]
pub struct Created {
    pub path: String,
    pub warning: Option<String>,
}

pub struct Receipt {
    path: String,
    parent: (u64, u64),
    revision: String,
}

fn destination<'a>(
    workspace: &'a ActiveWorkspace,
    private: &[PathBuf],
    path: &str,
) -> io::Result<(&'a Workspace, File, String)> {
    let (_, root, relative) = workspace.route(path)?;
    let (directory, name) = ContextReader::new(private).creation_parent(root, relative)?;
    Ok((root, directory, name))
}

impl Pending {
    pub(super) fn stage(
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        folder: &Folder,
        id: &str,
        candidate: Candidate,
    ) -> io::Result<Self> {
        if candidate.text.len() > REPLACEMENT_BYTES || candidate.text.contains('\0') {
            return Err(io::Error::other(
                "A new Markdown file needs UTF-8 text up to 64 KiB without NUL characters.",
            ));
        }
        let path = folder.destination(workspace, &candidate.path)?;
        let (root, directory, name) = destination(workspace, private, &path)?;
        root.vacant_markdown(&directory, &name)?;
        Ok(Self {
            id: id.into(),
            path,
            text: candidate.text,
            parent: identity(&crate::platform::stat(&directory)?),
            sources: vec![],
            access: None,
        })
    }

    // Bind only revision metadata. Never retain the reference text or a live
    // research grant with a pending creation.
    pub(super) fn bind_sources(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        grant: &crate::workspace::research::Grant,
    ) -> io::Result<()> {
        if !grant.documents.is_empty() {
            grant.revalidate(workspace)?;
            self.access = Some(workspace.root_access());
            self.sources = grant
                .documents
                .iter()
                .map(|doc| (doc.source.path.clone(), doc.source.revision.clone()))
                .collect();
            self.check_sources(workspace, private)?;
        }
        Ok(())
    }

    fn check_sources(&self, workspace: &ActiveWorkspace, private: &[PathBuf]) -> io::Result<()> {
        if let Some(access) = &self.access {
            if access.strong_count() == 0 || !access.ptr_eq(&workspace.root_access()) {
                return Err(io::Error::other(
                    "The workspace changed. Request the file again.",
                ));
            }
            let mut reader = ContextReader::new(private);
            for (path, revision) in &self.sources {
                let (_, root, relative) = workspace.route(path)?;
                if reader.reference_document(root, relative)?.revision != *revision {
                    return Err(io::Error::other(
                        "A referenced document changed. Request the file again.",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn accept(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<(Created, Receipt)> {
        let current_parent = || {
            let (root, directory, name) = destination(workspace, private, &self.path)?;
            if identity(&crate::platform::stat(&directory)?) != self.parent {
                return Err(io::Error::other(
                    "The destination folder changed. Request the file again.",
                ));
            }
            Ok((root, directory, name))
        };
        let (root, directory, name) = current_parent()?;
        let (revision, warning) = root.publish_markdown(&directory, &name, &self.text, || {
            current_parent()?;
            self.check_sources(workspace, private)
        })?;
        let created = Created {
            path: self.path.clone(),
            warning,
        };
        let receipt = Receipt {
            path: self.path.clone(),
            parent: self.parent,
            revision,
        };
        Ok((created, receipt))
    }
}

impl Receipt {
    pub fn undo(&self, workspace: &ActiveWorkspace, path: &str) -> io::Result<Created> {
        if self.path != path {
            return Err(io::Error::other("The undo action is for a different file."));
        }
        let (_, root, relative) = workspace.route(path)?;
        let warning = root.trash_created_markdown(relative, self.parent, &self.revision)?;
        Ok(Created {
            path: path.into(),
            warning,
        })
    }
}
