//! Private, bounded conversation history, separate from workspace documents.

use super::super::{descriptor, open, stage_file};
use super::resolved_location;
use crate::platform::{self, MetadataExt};
use crate::workspaces::ActiveWorkspace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const HISTORY_LIMIT: usize = 20;
const HISTORY_BYTES: u64 = 32 * 1024 * 1024;
const CHAT_LIMIT: usize = 32;
const FOLLOWUP_LIMIT: usize = 4;
const FOLLOWUP_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    Offline,
    Codex,
    Cursor,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Interrupted,
    Cancelled,
    Complete,
    Stale,
    Failed,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub provider: Provider,
    pub id: String,
    pub prompt: String,
    pub answer: String,
    pub references: usize,
    #[serde(default)]
    pub shareable: bool,
    pub outcome: Outcome,
    #[serde(default)]
    pub sources: Vec<crate::workspace::research::SourceRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FollowUp {
    pub prompt: String,
    pub answer: String,
}

#[derive(Serialize)]
pub struct ChatList {
    pub active: Option<u32>,
    pub chats: Vec<ChatSummary>,
}

#[derive(Serialize)]
pub struct ChatSummary {
    pub id: u32,
    pub open: bool,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatAction {
    New,
    Open,
    Close,
    Delete,
}

#[derive(Serialize, Deserialize)]
struct Chat {
    id: u32,
    open: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_context: Option<[u8; 32]>,
    messages: Vec<Message>,
}

#[derive(Serialize, Deserialize)]
struct Catalog {
    version: u8,
    #[serde(skip)]
    needs_upgrade: bool,
    next: u32,
    active: Option<u32>,
    chats: Vec<Chat>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Catalog(Catalog),
    Legacy(Vec<Message>),
}

impl Catalog {
    fn first(messages: Vec<Message>) -> Self {
        Self {
            version: 1,
            needs_upgrade: false,
            next: 2,
            active: Some(1),
            chats: vec![Chat {
                id: 1,
                open: true,
                revision: 0,
                workspace_context: None,
                messages,
            }],
        }
    }

    fn view(&self) -> ChatList {
        ChatList {
            active: self.active,
            chats: self
                .chats
                .iter()
                .map(|chat| {
                    let title = chat
                        .messages
                        .first()
                        .map(|message| {
                            let line = message
                                .prompt
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            let mut chars = line.chars();
                            let mut title: String = chars.by_ref().take(32).collect();
                            if chars.next().is_some() {
                                title.push('…');
                            }
                            title
                        })
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| format!("Chat {}", chat.id));
                    ChatSummary {
                        id: chat.id,
                        open: chat.open,
                        title,
                    }
                })
                .collect(),
        }
    }

    fn chat(&self, id: u32) -> io::Result<&Chat> {
        self.chats
            .iter()
            .find(|chat| chat.id == id)
            .ok_or_else(missing_chat)
    }

    fn chat_mut(&mut self, id: u32) -> io::Result<&mut Chat> {
        self.chats
            .iter_mut()
            .find(|chat| chat.id == id)
            .ok_or_else(missing_chat)
    }

    fn next_open(&self, index: usize) -> Option<u32> {
        self.chats[index..]
            .iter()
            .chain(self.chats[..index].iter().rev())
            .find(|chat| chat.open)
            .map(|chat| chat.id)
    }
}

#[derive(Clone)]
pub struct HistoryStore {
    path: PathBuf,
    workspace_id: u64,
    chat_id: u32,
    roots_key: [u8; 32],
}

impl HistoryStore {
    pub fn new(path: &Path, workspace: &ActiveWorkspace) -> io::Result<Self> {
        let location = resolved_location(path).ok_or_else(storage_error)?;
        let mut roots = Vec::new();
        for (index, root) in workspace.available_roots() {
            let path = platform::real_path(&root.root).map_err(|_| storage_error())?;
            if location.starts_with(&path) || path.starts_with(&location) {
                return Err(io::Error::other(
                    "Open a narrower workspace to keep conversation history outside its folders.",
                ));
            }
            let id = crate::workspace::identity(&platform::stat(&root.root)?);
            roots.push((index, path, id));
        }
        Ok(Self {
            path: location,
            workspace_id: workspace.record.id,
            chat_id: 1,
            roots_key: Sha256::digest(serde_json::to_vec(&(
                &workspace.record.roots,
                &workspace.record.retired_root_ids,
                roots,
            ))?)
            .into(),
        })
    }

    pub fn for_chat(mut self, id: u32) -> Self {
        self.chat_id = id;
        self
    }

    pub fn chat_id(&self) -> u32 {
        self.chat_id
    }

    pub fn generation(&self) -> io::Result<u64> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        Ok(catalog.chat(self.chat_id)?.revision)
    }

    pub fn directory(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> io::Result<ChatList> {
        let (directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        if catalog.needs_upgrade {
            Self::write(&directory, &target, &catalog)?;
        }
        Ok(catalog.view())
    }

    pub fn change(&self, id: Option<u32>, action: ChatAction) -> io::Result<ChatList> {
        self.change_at_generation(id, action, None)
    }

    pub fn delete_at_generation(&self, generation: u64) -> io::Result<ChatList> {
        self.change_at_generation(Some(self.chat_id), ChatAction::Delete, Some(generation))
    }

    fn change_at_generation(
        &self,
        id: Option<u32>,
        action: ChatAction,
        generation: Option<u64>,
    ) -> io::Result<ChatList> {
        self.update(|catalog| {
            match action {
                ChatAction::New => {
                    if catalog.chats.len() >= CHAT_LIMIT {
                        return Err(io::Error::other("This workspace has 32 saved chats. Delete a chat before creating another."));
                    }
                    let id = catalog.next;
                    catalog.next = id.checked_add(1).ok_or_else(storage_error)?;
                    catalog.chats.push(Chat {
                        id, open: true, revision: 0, workspace_context: None, messages: Vec::new(),
                    });
                    catalog.active = Some(id);
                }
                ChatAction::Open => {
                    let id = id.ok_or_else(missing_chat)?;
                    catalog.chat_mut(id)?.open = true;
                    catalog.active = Some(id);
                }
                ChatAction::Close | ChatAction::Delete => {
                    let id = id.ok_or_else(missing_chat)?;
                    let index = catalog.chats.iter().position(|chat| chat.id == id).ok_or_else(missing_chat)?;
                    check_generation(catalog.chats[index].revision, generation)?;
                    if matches!(action, ChatAction::Delete) { catalog.chats.remove(index); }
                    else { catalog.chats[index].open = false; }
                    if catalog.active == Some(id) {
                        catalog.active = catalog.next_open(index);
                    }
                }
            }
            Ok(catalog.view())
        })
    }

    pub fn load(&self) -> io::Result<Vec<Message>> {
        let (_directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        Ok(std::mem::take(
            &mut catalog.chat_mut(self.chat_id)?.messages,
        ))
    }

    pub fn followup(&self) -> io::Result<(u64, Vec<FollowUp>)> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let chat = catalog.chat(self.chat_id)?;
        Self::collect_followup(chat)
    }

    pub(crate) fn workspace_followup(
        &self,
        provider: Provider,
        account: Option<&str>,
    ) -> io::Result<(u64, Vec<FollowUp>)> {
        let context: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&(self.roots_key, provider, account))?).into();
        let (directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        let chat = catalog.chat_mut(self.chat_id)?;
        if chat.workspace_context != Some(context) {
            chat.revision = chat.revision.checked_add(1).ok_or_else(storage_error)?;
            chat.workspace_context = Some(context);
            for message in &mut chat.messages {
                message.shareable = false;
            }
            Self::write(&directory, &target, &catalog)?;
            let chat = catalog.chat(self.chat_id)?;
            return Ok((chat.revision, Vec::new()));
        }
        // Cursor reconstructs from an account-bound native session when available.
        // A fresh Cursor session starts without a local transcript from another account.
        if provider == Provider::Cursor {
            return Ok((chat.revision, Vec::new()));
        }
        Self::collect_followup(chat)
    }

    fn collect_followup(chat: &Chat) -> io::Result<(u64, Vec<FollowUp>)> {
        let mut turns = Vec::new();
        let mut bytes = 0;
        for message in chat
            .messages
            .iter()
            .rev()
            .filter(|message| {
                message.shareable
                    && matches!(message.outcome, Outcome::Complete)
                    && !message.answer.is_empty()
            })
            .take(FOLLOWUP_LIMIT)
        {
            let turn = FollowUp {
                prompt: message.prompt.clone(),
                answer: message.answer.clone(),
            };
            bytes += serde_json::to_vec(&turn)?.len() + 1;
            if bytes > FOLLOWUP_BYTES {
                break;
            }
            turns.push(turn);
        }
        turns.reverse();
        Ok((chat.revision, turns))
    }

    pub fn append(&self, message: Message, revision: Option<u64>) -> io::Result<()> {
        self.update(|catalog| {
            let chat = catalog.chat_mut(self.chat_id)?;
            if revision.is_some_and(|expected| expected != chat.revision) {
                return Err(io::Error::other(
                    "This chat’s history changed. Prepare the message again.",
                ));
            }
            chat.messages.push(message);
            if chat.messages.len() > HISTORY_LIMIT {
                chat.messages.remove(0);
            }
            Ok(())
        })
    }

    pub fn finish(&self, completed: &Message) -> io::Result<bool> {
        self.update(|catalog| {
            let chat = catalog.chat_mut(self.chat_id)?;
            if let Some(saved) = chat
                .messages
                .iter_mut()
                .find(|message| message.id == completed.id)
            {
                let shareable = saved.shareable && completed.shareable;
                saved.clone_from(completed);
                saved.shareable = shareable;
                return Ok(true);
            }
            Ok(false)
        })
    }

    pub fn clear(&self) -> io::Result<()> {
        self.clear_at(None)
    }

    pub fn clear_at_generation(&self, generation: u64) -> io::Result<()> {
        self.clear_at(Some(generation))
    }

    fn clear_at(&self, generation: Option<u64>) -> io::Result<()> {
        self.update(|catalog| {
            let chat = catalog.chat_mut(self.chat_id)?;
            check_generation(chat.revision, generation)?;
            chat.revision = chat.revision.checked_add(1).ok_or_else(storage_error)?;
            chat.messages.clear();
            Ok(())
        })
    }

    fn lock(&self) -> io::Result<(File, PathBuf, platform::Lock)> {
        platform::create_private_dir(&self.path, true).map_err(|_| storage_error())?;
        let directory = open(&self.path, true).map_err(|_| storage_error())?;
        if !platform::private(&directory).map_err(|_| storage_error())? {
            return Err(storage_error());
        }
        let lock = platform::lock(&directory).map_err(|_| storage_error())?;
        // A process killed during replacement may leave a staging file.
        // Writers serialize under this lock and the directory contains only chat.
        for entry in fs::read_dir(descriptor(&directory)).map_err(|_| storage_error())? {
            let entry = entry.map_err(|_| storage_error())?;
            if entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".offish-save-")
            {
                fs::remove_file(entry.path()).map_err(|_| storage_error())?;
            }
        }
        let target = descriptor(&directory).join(format!("{}.json", self.workspace_id));
        Ok((directory, target, lock))
    }

    fn read(target: &Path) -> io::Result<Catalog> {
        let file = match open(target, false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Catalog::first(Vec::new()));
            }
            _ => return Err(storage_error()),
        };
        let metadata = platform::stat(&file).map_err(|_| storage_error())?;
        if !metadata.is_file()
            || metadata.len() > HISTORY_BYTES
            || !platform::private(&file).map_err(|_| storage_error())?
            || metadata.nlink() != 1
        {
            return Err(storage_error());
        }
        let saved: Stored =
            serde_json::from_reader(file.take(HISTORY_BYTES + 1)).map_err(|_| storage_error())?;
        let catalog = match saved {
            Stored::Catalog(catalog) => catalog,
            Stored::Legacy(mut messages) => {
                for message in &mut messages {
                    message.shareable = message.references == 0;
                }
                let mut catalog = Catalog::first(messages);
                catalog.needs_upgrade = true;
                catalog
            }
        };
        let mut ids = std::collections::HashSet::new();
        if catalog.version != 1
            || catalog.chats.len() > CHAT_LIMIT
            || catalog.next < 2
            || catalog.chats.iter().any(|chat| {
                chat.id == 0
                    || chat.id >= catalog.next
                    || !ids.insert(chat.id)
                    || chat.messages.len() > HISTORY_LIMIT
            })
            || catalog
                .active
                .is_some_and(|id| !catalog.chats.iter().any(|chat| chat.id == id && chat.open))
        {
            return Err(storage_error());
        }
        Ok(catalog)
    }

    fn update<T>(&self, update: impl FnOnce(&mut Catalog) -> io::Result<T>) -> io::Result<T> {
        let (directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        let result = update(&mut catalog)?;
        Self::write(&directory, &target, &catalog)?;
        Ok(result)
    }

    fn write(directory: &File, target: &Path, catalog: &Catalog) -> io::Result<()> {
        let bytes = serde_json::to_vec(catalog).map_err(|_| storage_error())?;
        if bytes.len() as u64 > HISTORY_BYTES {
            return Err(storage_error());
        }
        let (mut file, stage) = stage_file(directory).map_err(|_| storage_error())?;
        file.write_all(&bytes).map_err(|_| storage_error())?;
        file.sync_all().map_err(|_| storage_error())?;
        stage.replace(target).map_err(|_| storage_error())?;
        platform::sync_dir(directory).map_err(|_| storage_error())
    }
}

fn check_generation(current: u64, expected: Option<u64>) -> io::Result<()> {
    if expected.is_some_and(|generation| generation != current) {
        return Err(io::Error::other("The conversation changed. Try again."));
    }
    Ok(())
}

fn storage_error() -> io::Error {
    io::Error::other("Private conversation history is unavailable.")
}

fn missing_chat() -> io::Error {
    io::Error::other("This chat is no longer available.")
}
