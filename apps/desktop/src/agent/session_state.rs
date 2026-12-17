use crate::platform;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn private_dir(path: &Path) -> io::Result<()> {
    match platform::create_private_dir(path, false) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let dir = platform::open_nofollow(path, true)?;
    if !platform::private(&dir)? {
        return Err(io::Error::other(
            "The Codex session directory is not private.",
        ));
    }
    Ok(())
}

fn chat_dir(root: &Path, workspace: u64, chat: u32) -> PathBuf {
    root.join("codex-bindings")
        .join(workspace.to_string())
        .join(chat.to_string())
}

// A sibling of the mounted state stays outside the provider sandbox. Legacy
// threads retain their original tools and can still handle ordinary turns.
fn document_marker(chat: &Path, generation: u64) -> PathBuf {
    chat.join(format!("{generation}.read-document-v1"))
}

pub(super) fn require_document_tool(
    root: &Path,
    workspace: u64,
    chat: u32,
    generation: u64,
) -> io::Result<()> {
    let path = document_marker(&chat_dir(root, workspace, chat), generation);
    if platform::open_nofollow(&path, true)
        .and_then(|dir| platform::private(&dir))
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(io::Error::other(
            "This Codex chat predates large document support. Start a new chat or attach a shorter passage.",
        ))
    }
}

/// Called only while the host owns the turn lease.
pub(super) fn prepare(
    root: &Path,
    workspace: u64,
    chat: u32,
    generation: u64,
    resume: bool,
) -> io::Result<PathBuf> {
    let chat = chat_dir(root, workspace, chat);
    for path in [
        chat.parent().unwrap().parent().unwrap(),
        chat.parent().unwrap(),
        &chat,
    ] {
        private_dir(path)?;
    }
    let state = chat.join(generation.to_string());
    let marker = document_marker(&chat, generation);
    for entry in fs::read_dir(&chat)? {
        let entry = entry?;
        if !resume || (entry.path() != state && entry.path() != marker) {
            remove(&entry.path())?;
        }
    }
    if resume {
        // A missing rollout must not quietly turn a resume into a fresh send.
        let directory = platform::open_nofollow(&state, true)?;
        if !platform::private(&directory)? {
            return Err(io::Error::other(
                "The saved Codex session directory is not private.",
            ));
        }
    } else {
        private_dir(&state)?;
        private_dir(&marker)?;
    }
    Ok(state)
}

pub(crate) fn clear(root: &Path, workspace: u64, chat: u32) -> io::Result<()> {
    let path = chat_dir(root, workspace, chat);
    for parent in [
        path.parent().unwrap().parent().unwrap(),
        path.parent().unwrap(),
    ] {
        match platform::open_nofollow(parent, true) {
            Ok(dir) if platform::private(&dir)? => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "The Codex session directory is not private.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    remove(&path)
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
