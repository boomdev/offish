//! Private, bounded conversation history, separate from workspace documents.

use super::super::{descriptor, open, stage_file};
use super::resolved_location;
use crate::platform::{self, MetadataExt};
use crate::workspaces::ActiveWorkspace;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(test)]
use std::sync::atomic::AtomicUsize;

const HISTORY_LIMIT: usize = 20;
const HISTORY_BYTES: u64 = 32 * 1024 * 1024;
const CHAT_LIMIT: usize = 32;
const FOLLOWUP_LIMIT: usize = 4;
const FOLLOWUP_BYTES: usize = 8 * 1024;
const SESSION_BYTES: u64 = 64 * 1024;
const SESSION_BINDINGS: usize = 64;
const SESSION_INTENTS: usize = 32;
const SESSION_SETTLED: usize = 32;
const BLOCKED_TURNS: usize = 256;
const REVIEW_DECISIONS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionResume {
    Fresh,
    Continue,
    Retired,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    Offline,
    Codex,
    Cursor,
    Opencode,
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

/// Provider-reported numbers only. Session totals and context occupancy have
/// different meanings and must never be added together.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TokenUsage {
    pub last: Option<u64>,
    pub session: Option<u64>,
    pub context: Option<u64>,
    pub window: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_route: Option<String>,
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
    pub review_provider: Option<String>,
    pub id: u32,
    pub open: bool,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatAction {
    New,
    Open,
    MoveBefore(u32),
    MoveAfter(u32),
    Close,
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSettings {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub effort: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub fast: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
}

impl ChatSettings {
    fn is_empty(&self) -> bool {
        self.provider.is_empty()
            && self.model.is_empty()
            && self.effort.is_empty()
            && !self.fast
            && self.mode.is_empty()
    }

    fn validate(&self) -> io::Result<()> {
        if self.provider.is_empty()
            && self.model.is_empty()
            && self.effort.is_empty()
            && !self.fast
            && matches!(self.mode.as_str(), "ask" | "edit")
        {
            return Ok(());
        }
        if !matches!(self.provider.as_str(), "codex" | "cursor" | "opencode") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose Codex, Cursor or OpenCode.",
            ));
        }
        if !matches!(self.mode.as_str(), "ask" | "edit") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose Ask or Edit.",
            ));
        }
        plain_setting(&self.model, 128, "model")?;
        plain_setting(&self.effort, 64, "effort")?;
        let driver = if self.provider == "codex" {
            Provider::Codex
        } else if self.provider == "opencode" {
            Provider::Opencode
        } else {
            Provider::Cursor
        };
        let settings = crate::agent::provider::Settings {
            model: (!self.model.is_empty()).then(|| self.model.clone()),
            effort: (!self.effort.is_empty()).then(|| self.effort.clone()),
            fast: self.fast,
        };
        crate::agent::provider::Instance::new(driver, None)
            .model(&settings)
            .validate(&settings)
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn plain_setting(value: &str, limit: usize, label: &str) -> io::Result<()> {
    if value.len() > limit || value.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Choose a valid {label}."),
        ));
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Chat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document_review: Option<crate::agent::document_review::Review>,
    id: u32,
    open: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_context: Option<[u8; 32]>,
    #[serde(default)]
    research_history_start: usize,
    #[serde(default, skip_serializing_if = "ChatSettings::is_empty")]
    settings: ChatSettings,
    messages: Vec<Message>,
}

impl Chat {
    fn advance_generation(&mut self) -> io::Result<()> {
        self.revision = self.revision.checked_add(1).ok_or_else(storage_error)?;
        self.research_history_start = self.messages.len();
        Ok(())
    }
}

enum LedgerSlot {
    Omitted,
    Ready(Sessions),
    Corrupt,
}

impl Default for LedgerSlot {
    fn default() -> Self {
        Self::Omitted
    }
}

impl LedgerSlot {
    fn omitted(&self) -> bool {
        matches!(self, Self::Omitted)
    }
}

fn deserialize_ledger<'de, D>(deserializer: D) -> Result<LedgerSlot, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(LedgerSlot::Corrupt);
    };
    match serde_json::from_value::<Sessions>(value) {
        Ok(sessions) if sessions.valid() => Ok(LedgerSlot::Ready(sessions)),
        _ => Ok(LedgerSlot::Corrupt),
    }
}

fn serialize_ledger<S>(slot: &LedgerSlot, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match slot {
        LedgerSlot::Omitted | LedgerSlot::Corrupt => serializer.serialize_none(),
        LedgerSlot::Ready(sessions) => sessions.serialize(serializer),
    }
}

#[derive(Serialize, Deserialize)]
struct Catalog {
    version: u8,
    #[serde(skip)]
    needs_upgrade: bool,
    next: u32,
    active: Option<u32>,
    chats: Vec<Chat>,
    #[serde(
        default,
        rename = "sessions",
        skip_serializing_if = "LedgerSlot::omitted",
        deserialize_with = "deserialize_ledger",
        serialize_with = "serialize_ledger"
    )]
    ledger: LedgerSlot,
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
                title: None,
                document_review: None,
                id: 1,
                open: true,
                revision: 0,
                workspace_context: None,
                research_history_start: 0,
                settings: ChatSettings::default(),
                messages,
            }],
            ledger: LedgerSlot::Omitted,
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
                        .title
                        .clone()
                        .or_else(|| {
                            chat.messages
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
                        })
                        .unwrap_or_else(|| format!("Chat {}", chat.id));
                    ChatSummary {
                        review_provider: chat.document_review.as_ref().map(|r| r.provider.clone()),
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

#[derive(PartialEq)]
enum DispatchKind {
    Normal,
    Ephemeral,
    Transfer,
}

type DecisionRecord = (String, String, String, Vec<String>);

pub(crate) struct TransferSnapshot {
    pub stamp: [u8; 32],
    pub messages: Vec<Message>,
    pub review: Option<crate::agent::document_review::Review>,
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

    pub(crate) fn workspace_id(&self) -> u64 {
        self.workspace_id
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
        let _lease = self.acquire_turn_lease()?;
        let _rollback = self.hold_rollback_for_mutation()?;
        self.with_sessions(|catalog, sessions| {
            let id = self.chat_id;
            let index = catalog
                .chats
                .iter()
                .position(|chat| chat.id == id)
                .ok_or_else(missing_chat)?;
            check_generation(catalog.chats[index].revision, Some(generation))?;
            crate::agent::session_state::clear(&self.path, self.workspace_id, id)?;
            catalog.chats.remove(index);
            if catalog.active == Some(id) {
                catalog.active = catalog.next_open(index);
            }
            seal_chat(sessions, id);
            Ok(catalog.view())
        })
    }

    fn change_at_generation(
        &self,
        id: Option<u32>,
        action: ChatAction,
        generation: Option<u64>,
    ) -> io::Result<ChatList> {
        if matches!(action, ChatAction::New | ChatAction::Delete) && self.rollback_blocked()? {
            return Err(rollback_busy());
        }
        if matches!(action, ChatAction::New) {
            wait_for_catalog_gate();
        }
        let _rollback = if matches!(action, ChatAction::New | ChatAction::Delete) {
            Some(self.hold_rollback_for_mutation()?)
        } else {
            None
        };
        self.update(|catalog| {
            match action {
                ChatAction::New => {
                    if catalog.chats.len() >= CHAT_LIMIT {
                        return Err(io::Error::other("This workspace has 32 saved chats. Delete a chat before creating another."));
                    }
                    let id = catalog.next;
                    catalog.next = id.checked_add(1).ok_or_else(storage_error)?;
                    catalog.chats.push(Chat {
                        title: None,
                        document_review:None,
                        id, open: true, revision: 0, workspace_context: None, research_history_start: 0,
                        settings: ChatSettings::default(), messages: Vec::new(),
                    });
                    catalog.active = Some(id);
                }
                ChatAction::MoveBefore(anchor) | ChatAction::MoveAfter(anchor) => {
                    let id = id.ok_or_else(missing_chat)?;
                    let index = |id| catalog.chats.iter().position(|chat| chat.id == id && chat.open)
                        .ok_or_else(missing_chat);
                    let from = index(id)?;
                    let to = index(anchor)?;
                    if from != to {
                        let tab = catalog.chats.remove(from);
                        let slot = to - usize::from(from < to) + usize::from(matches!(action, ChatAction::MoveAfter(_)));
                        catalog.chats.insert(slot, tab);
                    }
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

    pub(crate) fn review_key(&self, account: &str) -> io::Result<String> {
        if account.is_empty() {
            return Err(storage_error());
        }
        Ok(format!(
            "{}-{}",
            roots_key(&self.roots_key),
            account_key(account)?
        ))
    }

    pub(crate) fn saved_review(
        &self,
        provider: &str,
        subject: &str,
    ) -> io::Result<crate::agent::document_review::Review> {
        let key = self.review_key(subject)?;
        let (_directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        catalog
            .chat_mut(self.chat_id)?
            .document_review
            .take()
            .filter(|r| r.provider == provider && r.account == key)
            .ok_or_else(|| {
                io::Error::other("Open the original chat with the account used for this review.")
            })
    }

    pub(crate) fn document_review(
        &self,
        expected: &crate::agent::document_review::Review,
    ) -> io::Result<crate::agent::document_review::Review> {
        let (_directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        catalog
            .chat_mut(self.chat_id)?
            .document_review
            .take()
            .filter(|r| {
                r.account == expected.account
                    && r.provider == expected.provider
                    && r.path == expected.path
                    && r.revision == expected.revision
                    && r.batches
                        .iter()
                        .map(|b| &b.span)
                        .eq(expected.batches.iter().map(|b| &b.span))
            })
            .ok_or_else(|| {
                io::Error::other(
                    "No matching review for this chat, provider account and saved revision.",
                )
            })
    }

    pub(crate) fn save_document_review(
        &self,
        generation: u64,
        previous: Option<&crate::agent::document_review::Review>,
        review: &crate::agent::document_review::Review,
    ) -> io::Result<()> {
        self.update(|catalog| {
            let chat = catalog.chat_mut(self.chat_id)?;
            check_generation(chat.revision, Some(generation))?;
            if !chat.open || previous.is_some() && previous != chat.document_review.as_ref() {
                return Err(io::Error::other("Review superseded or chat closed."));
            }
            chat.document_review = Some(review.clone());
            Ok(())
        })
    }

    pub fn settings(&self) -> io::Result<ChatSettings> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        Ok(catalog.chat(self.chat_id)?.settings.clone())
    }

    pub fn save_settings(&self, settings: ChatSettings) -> io::Result<()> {
        settings.validate()?;
        self.update(|catalog| {
            catalog.chat_mut(self.chat_id)?.settings = settings;
            Ok(())
        })
    }

    pub fn followup(&self) -> io::Result<(u64, Vec<FollowUp>)> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let chat = catalog.chat(self.chat_id)?;
        Self::collect_followup(chat)
    }

    #[cfg(test)]
    pub(crate) fn workspace_followup(
        &self,
        provider: Provider,
        account: Option<&str>,
    ) -> io::Result<(u64, Vec<FollowUp>)> {
        // Historical fixtures supply the already encoded account string.
        let legacy = serde_json::to_vec(&(self.roots_key, provider, account))?;
        self.bound_followup(
            provider,
            account,
            false,
            Sha256::digest(legacy).into(),
            false,
        )
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn filesystem_followup(&self, account: &str) -> io::Result<(u64, Vec<FollowUp>)> {
        self.provider_filesystem_followup(Provider::Codex, Some(account))
    }

    pub(crate) fn provider_filesystem_followup(
        &self,
        provider: Provider,
        account: Option<&str>,
    ) -> io::Result<(u64, Vec<FollowUp>)> {
        let key = self.filesystem_key(provider, account.unwrap_or(""))?;
        self.bound_followup(provider, account, false, key, true)
    }

    fn filesystem_key(&self, provider: Provider, account: &str) -> io::Result<[u8; 32]> {
        // Preserve the deployed Codex route identity.
        let route = crate::agent::connector::workspace_key(provider)?;
        Ok(Sha256::digest(serde_json::to_vec(&(route, self.roots_key, account))?).into())
    }

    pub(crate) fn scoped_followup(
        &self,
        route: crate::agent::provider::Route<'_>,
    ) -> io::Result<(u64, Vec<FollowUp>)> {
        self.bound_followup(
            route.instance.driver,
            route.instance.subject,
            route.cursor_fallback(),
            self.context_key(route)?,
            false,
        )
    }

    fn context_key(&self, route: crate::agent::provider::Route<'_>) -> io::Result<[u8; 32]> {
        let provider = route.instance.driver;
        let bytes = if route.needs_namespace() {
            serde_json::to_vec(&("offish-route-v2", self.roots_key, route))?
        } else {
            serde_json::to_vec(&(self.roots_key, provider, route.legacy_subject()))?
        };
        Ok(Sha256::digest(bytes).into())
    }

    fn transfer_stamp(&self, chat: &Chat, sessions: &Sessions) -> io::Result<[u8; 32]> {
        let decisions: Vec<_> = sessions
            .reviews
            .iter()
            .filter(|r| r.chat == self.chat_id)
            .collect();
        Ok(Sha256::digest(serde_json::to_vec(&(
            self.workspace_id,
            self.roots_key,
            chat.id,
            chat.revision,
            chat.workspace_context,
            &chat.messages,
            &chat.document_review,
            decisions,
        ))?)
        .into())
    }

    pub(crate) fn transfer_source(&self) -> io::Result<Provider> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let chat = catalog.chat(self.chat_id)?;
        if let Some(message) = chat.messages.last() {
            return Ok(message.provider);
        }
        match chat
            .document_review
            .as_ref()
            .map(|review| review.provider.as_str())
        {
            Some("opencode") => Ok(Provider::Opencode),
            Some("codex") => Ok(Provider::Codex),
            Some("cursor") => Ok(Provider::Cursor),
            _ => Err(missing_chat()),
        }
    }

    pub(crate) fn transfer_snapshot(
        &self,
        route: crate::agent::provider::Route<'_>,
    ) -> io::Result<TransferSnapshot> {
        let key = self.context_key(route)?;
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let sessions = match &catalog.ledger {
            LedgerSlot::Ready(s) => s,
            LedgerSlot::Omitted => &Sessions::empty(),
            LedgerSlot::Corrupt => return Err(storage_error()),
        };
        let chat = catalog.chat(self.chat_id)?;
        if !chat.open {
            return Err(missing_chat());
        }
        let same_scope = match (route.instance.driver, route.instance.subject) {
            (provider, Some(account))
                if crate::agent::connector::declaration(provider)
                    .workspace_key
                    .is_some()
                    && crate::agent::connector::native_runner_available(provider) =>
            {
                chat.workspace_context == Some(key)
                    || chat.workspace_context == Some(self.filesystem_key(provider, account)?)
            }
            (_, Some(_)) => chat.workspace_context == Some(key),
            _ => false,
        };
        let messages = if same_scope {
            chat.messages
                .iter()
                .skip(chat.research_history_start)
                .filter(|m| m.provider == route.instance.driver)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let review = if let Some(subject) = route.instance.subject {
            let key = self.review_key(subject)?;
            chat.document_review
                .as_ref()
                .filter(|r| {
                    r.account == key
                        && r.provider
                            == match route.instance.driver {
                                Provider::Codex => "codex",
                                Provider::Cursor => "cursor",
                                Provider::Opencode => "opencode",
                                _ => "",
                            }
                })
                .cloned()
        } else {
            None
        };
        Ok(TransferSnapshot {
            stamp: self.transfer_stamp(chat, sessions)?,
            messages,
            review,
        })
    }

    /// Check the exact preview snapshot and retire previous bindings atomically.
    pub(crate) fn start_transfer(
        &self,
        stamp: [u8; 32],
        destination: crate::agent::provider::Route<'_>,
    ) -> io::Result<u64> {
        let _turn = self.acquire_turn_lease()?;
        let _rollback = self.hold_rollback_for_mutation()?;
        let key = self.context_key(destination)?;
        self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat_mut(self.chat_id)?;
            if !chat.open || self.transfer_stamp(chat, sessions)? != stamp {
                return Err(io::Error::other(
                    "Chat changed. Preview the transfer again.",
                ));
            }
            chat.advance_generation()?;
            chat.workspace_context = Some(key);
            for message in &mut chat.messages {
                message.shareable = false;
            }
            retire_generation(sessions, self.chat_id, chat.revision);
            Ok(chat.revision)
        })
    }

    fn bound_followup(
        &self,
        provider: Provider,
        account: Option<&str>,
        cursor_fallback: bool,
        context: [u8; 32],
        filesystem: bool,
    ) -> io::Result<(u64, Vec<FollowUp>)> {
        let _rollback = self.hold_rollback_for_mutation()?;
        self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat_mut(self.chat_id)?;
            if chat.workspace_context != Some(context) {
                let _turn = self.acquire_turn_lease()?;
                let legacy_cursor: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
                    self.roots_key,
                    Provider::Cursor,
                    None::<&str>,
                ))?)
                .into();
                if provider == Provider::Cursor
                    && !filesystem
                    && !cursor_fallback
                    && chat.workspace_context == Some(legacy_cursor)
                    && let Some(account) = account
                {
                    let account = account_key(account)?;
                    let roots = roots_key(&self.roots_key);
                    if sessions.bindings.iter().any(|binding| {
                        binding_identity(
                            binding,
                            self.chat_id,
                            chat.revision,
                            provider,
                            &account,
                            &roots,
                        ) && !binding.retired
                            && binding.can_resume
                            && binding.handle.is_some()
                    }) {
                        chat.workspace_context = Some(context);
                        return Ok((chat.revision, Vec::new()));
                    }
                }
                chat.advance_generation()?;
                chat.workspace_context = Some(context);
                for message in &mut chat.messages {
                    message.shareable = false;
                }
                let generation = chat.revision;
                retire_generation(sessions, self.chat_id, generation);
                return Ok((generation, Vec::new()));
            }
            // Cursor reconstructs from an account-bound native session when available.
            // A fresh Cursor session starts without a local transcript from another account.
            if provider == Provider::Cursor
                && (account.is_none() || (!filesystem && !cursor_fallback))
            {
                return Ok((chat.revision, Vec::new()));
            }
            Self::collect_followup(chat)
        })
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

    /// These prompts are used only on the host to resolve a workspace folder.
    pub(crate) fn recent_codex_research_prompts(&self, generation: u64) -> io::Result<Vec<String>> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let chat = catalog.chat(self.chat_id)?;
        check_generation(chat.revision, Some(generation))?;
        Ok(chat
            .messages
            .iter()
            .skip(chat.research_history_start)
            .rev()
            .filter(|message| {
                message.provider == Provider::Codex && matches!(message.outcome, Outcome::Complete)
            })
            .take(FOLLOWUP_LIMIT)
            .map(|message| message.prompt.clone())
            .collect())
    }

    /// Return whether this is the first prompt, under the same lock as the append.
    pub fn append(&self, message: Message, revision: Option<u64>) -> io::Result<bool> {
        self.update(|catalog| {
            let chat = catalog.chat_mut(self.chat_id)?;
            if revision.is_some_and(|expected| expected != chat.revision) {
                return Err(io::Error::other(
                    "This chat’s history changed. Prepare the message again.",
                ));
            }
            let first = chat.messages.is_empty();
            chat.messages.push(message);
            if chat.messages.len() > HISTORY_LIMIT {
                chat.messages.remove(0);
                chat.research_history_start = chat.research_history_start.saturating_sub(1);
            }
            Ok(first)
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
        let _lease = generation.map(|_| self.acquire_turn_lease()).transpose()?;
        let _rollback = self.hold_rollback_for_mutation()?;
        self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat_mut(self.chat_id)?;
            check_generation(chat.revision, generation)?;
            if generation.is_some() {
                crate::agent::session_state::clear(&self.path, self.workspace_id, self.chat_id)?;
            }
            chat.document_review = None;
            chat.messages.clear();
            chat.title = None;
            chat.advance_generation()?;
            seal_chat(sessions, self.chat_id);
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
        let mut catalog = match saved {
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
        let workspace = target
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse().ok())
            .ok_or_else(storage_error)?;
        let directory = target.parent().ok_or_else(storage_error)?;
        if catalog.ledger.omitted() {
            match read_sessions_from(&sessions_path(directory, workspace)) {
                Ok(side) => {
                    if side.has_records() {
                        catalog.needs_upgrade = true;
                    }
                    catalog.ledger = LedgerSlot::Ready(side);
                }
                Err(_) => catalog.ledger = LedgerSlot::Corrupt,
            }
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

    pub(crate) fn dispatch_turn(
        &self,
        provider: Provider,
        account: &str,
        turn: &str,
        generation: Option<u64>,
    ) -> io::Result<TurnLease> {
        self.dispatch(provider, account, turn, generation, DispatchKind::Normal)
    }

    pub(crate) fn dispatch_transfer(
        &self,
        provider: Provider,
        account: &str,
        turn: &str,
        generation: Option<u64>,
    ) -> io::Result<TurnLease> {
        self.dispatch(provider, account, turn, generation, DispatchKind::Transfer)
    }

    pub(crate) fn dispatch_ephemeral_turn(
        &self,
        provider: Provider,
        account: &str,
        turn: &str,
        generation: Option<u64>,
    ) -> io::Result<TurnLease> {
        // Record the turn and hold the chat lease without borrowing its resume handle.
        self.dispatch(provider, account, turn, generation, DispatchKind::Ephemeral)
    }

    fn dispatch(
        &self,
        provider: Provider,
        account: &str,
        turn: &str,
        generation: Option<u64>,
        kind: DispatchKind,
    ) -> io::Result<TurnLease> {
        let ephemeral = kind == DispatchKind::Ephemeral;
        if !valid_turn(turn) {
            return Err(io::Error::other("This turn was already sent."));
        }
        if self.rollback_blocked()? {
            return Err(rollback_busy());
        }
        let lease = self.acquire_turn_lease()?;
        // Hold rollback exclusion through the catalog commit. A check that
        // releases the lock before the write lets another process create or
        // dispatch after rollback has already enumerated chats.
        let _rollback = self.hold_rollback_for_mutation()?;
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        let wrote = self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat(self.chat_id)?;
            let revision = chat.revision;
            // Another process could have sent a turn after consent. Never
            // resume a session that was absent from the preview.
            if kind == DispatchKind::Transfer
                && (chat.research_history_start != chat.messages.len()
                    || sessions.bindings.iter().any(|binding| {
                        binding_identity(
                            binding,
                            self.chat_id,
                            revision,
                            provider,
                            &account,
                            &roots,
                        )
                    }))
            {
                return Err(io::Error::other(
                    "Chat changed. Preview the transfer again.",
                ));
            }
            if generation.is_some_and(|expected| expected != revision) {
                return Err(io::Error::other(
                    "This chat’s history changed. Prepare the message again.",
                ));
            }
            if turn_blocked(sessions, turn) {
                return Err(io::Error::other("This turn was already sent."));
            }
            // The lease is held, so any dispatched intent in this chat belongs to a dead worker.
            interrupt_open_turns(catalog, sessions, self.chat_id)?;
            if !ephemeral {
                retire_mismatched(sessions, self.chat_id, revision, provider, &account, &roots);
                if sessions.bindings.iter().any(|binding| {
                    binding_identity(binding, self.chat_id, revision, provider, &account, &roots)
                        && binding.retired
                }) {
                    return Err(io::Error::other(
                        "This chat’s provider session was retired.",
                    ));
                }
                activate_binding(
                    sessions,
                    self.chat_id,
                    revision,
                    provider,
                    account.clone(),
                    roots.clone(),
                )?;
            }
            if sessions
                .intents
                .iter()
                .filter(|intent| intent.phase == IntentPhase::Dispatched)
                .count()
                >= SESSION_INTENTS
            {
                return Err(storage_error());
            }
            sessions.intents.push(SessionIntent {
                chat: self.chat_id,
                turn: turn.to_owned(),
                generation: revision,
                provider,
                account,
                roots,
                handle: None,
                ephemeral,
                phase: IntentPhase::Dispatched,
            });
            Ok(())
        });
        wrote.map(|()| lease)
    }

    pub(crate) fn note_provider_handle(
        &self,
        provider: Provider,
        account: &str,
        generation: u64,
        turn: &str,
        handle: &str,
    ) -> io::Result<()> {
        if !valid_handle(handle) || !valid_turn(turn) || !self.turn_is_local() {
            return Err(io::Error::other(
                "The provider session did not match this chat.",
            ));
        }
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        self.with_sessions(|catalog, sessions| {
            if catalog.chat(self.chat_id)?.revision != generation {
                return Err(io::Error::other(
                    "The provider session did not match this chat.",
                ));
            }
            let intent = sessions
                .intents
                .iter_mut()
                .find(|intent| {
                    intent.chat == self.chat_id
                        && intent.turn == turn
                        && intent.phase == IntentPhase::Dispatched
                })
                .ok_or_else(|| io::Error::other("The provider session did not match this chat."))?;
            if intent.ephemeral
                || intent.generation != generation
                || intent.provider != provider
                || intent.account != account
            {
                return Err(io::Error::other(
                    "The provider session did not match this chat.",
                ));
            }
            if intent
                .handle
                .as_ref()
                .is_some_and(|current| current != handle)
            {
                return Err(io::Error::other(
                    "The provider session did not match this chat.",
                ));
            }
            intent.handle = Some(handle.to_owned());
            let binding = sessions
                .bindings
                .iter_mut()
                .find(|binding| {
                    binding_identity(
                        binding,
                        self.chat_id,
                        generation,
                        provider,
                        &account,
                        &roots,
                    ) && !binding.retired
                })
                .ok_or_else(|| io::Error::other("The provider session did not match this chat."))?;
            if binding
                .handle
                .as_ref()
                .is_some_and(|current| current != handle)
            {
                return Err(io::Error::other(
                    "The provider session did not match this chat.",
                ));
            }
            binding.handle = Some(handle.to_owned());
            binding.can_resume = true;
            Ok(())
        })
    }

    pub(crate) fn reconcile_interrupted(&self) -> io::Result<()> {
        let lease = match self.acquire_turn_lease() {
            Ok(lease) => lease,
            Err(error) if is_live_turn(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        let result = self.with_sessions(|catalog, sessions| {
            interrupt_open_turns(catalog, sessions, self.chat_id)
        });
        drop(lease);
        result
    }

    /// Drop the resume handle before the provider worker is joined. A crash
    /// after this write cannot `--resume` the turn that was still in flight.
    pub(crate) fn seal_cancelled_turn(&self, provider: Provider, account: &str) -> io::Result<()> {
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        self.with_sessions(|catalog, sessions| {
            interrupt_open_turns(catalog, sessions, self.chat_id)?;
            let generation = catalog.chat(self.chat_id)?.revision;
            if let Some(binding) = sessions.bindings.iter_mut().find(|binding| {
                binding_identity(
                    binding,
                    self.chat_id,
                    generation,
                    provider,
                    &account,
                    &roots,
                ) && !binding.retired
            }) {
                binding.handle = None;
                binding.can_resume = false;
            }
            Ok(())
        })
    }

    pub(crate) fn session_resume(
        &self,
        provider: Provider,
        account: &str,
    ) -> io::Result<SessionResume> {
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let sessions = match &catalog.ledger {
            LedgerSlot::Ready(sessions) => sessions,
            LedgerSlot::Omitted => return Ok(SessionResume::Fresh),
            LedgerSlot::Corrupt => return Err(storage_error()),
        };
        let generation = catalog.chat(self.chat_id)?.revision;
        let matched = sessions.bindings.iter().find(|binding| {
            binding_identity(
                binding,
                self.chat_id,
                generation,
                provider,
                &account,
                &roots,
            )
        });
        Ok(match matched {
            Some(binding) if binding.retired => SessionResume::Retired,
            Some(binding) if binding.can_resume && binding.handle.is_some() => {
                SessionResume::Continue
            }
            _ => SessionResume::Fresh,
        })
    }

    pub(crate) fn dispatched_session_handle(
        &self,
        provider: Provider,
        account: &str,
        turn: &str,
        generation: u64,
    ) -> io::Result<Option<String>> {
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        self.read_sessions_view(|catalog, sessions| {
            if !self.turn_is_local()
                || catalog.chat(self.chat_id)?.revision != generation
                || !sessions.intents.iter().any(|intent| {
                    intent.chat == self.chat_id
                        && intent.turn == turn
                        && intent.phase == IntentPhase::Dispatched
                        && !intent.ephemeral
                        && intent.generation == generation
                        && intent.provider == provider
                        && intent.account == account
                })
            {
                return Err(live_turn());
            }
            Ok(sessions
                .bindings
                .iter()
                .find(|binding| {
                    binding_identity(
                        binding,
                        self.chat_id,
                        generation,
                        provider,
                        &account,
                        &roots,
                    ) && !binding.retired
                        && binding.can_resume
                })
                .and_then(|binding| binding.handle.clone()))
        })
    }

    pub(crate) fn record_review(
        &self,
        _provider: Provider,
        _account: &str,
        id: &str,
        revision: &str,
        state: &str,
        hunks: &[String],
        path: &str,
    ) -> io::Result<()> {
        if !valid_review(id, revision, state) || !valid_hunks(hunks) || path.len() > 512 {
            return Ok(());
        }
        let mut hunks = hunks.to_vec();
        hunks.sort();
        let staged = StagedDecision {
            workspace: self.workspace_id,
            chat: self.chat_id,
            id: id.to_owned(),
            hunks: hunks.clone(),
            revision: revision.to_owned(),
            state: state.to_owned(),
            path: path.to_owned(),
            committed: true,
        };
        // The recovery file is not the catalog write, so a fault there still
        // leaves the decision to be reconciled after restart.
        self.stage_review_recovery(staged)?;
        self.with_sessions(|catalog, sessions| {
            if let Some(report) = catalog
                .chat_mut(self.chat_id)?
                .document_review
                .as_mut()
                .and_then(|r| r.snapshot.as_mut())
            {
                for finding in &mut report.findings {
                    if hunks.contains(&finding.id)
                        && let Some(change) =
                            finding.amendments.iter_mut().find(|a| a.operation == id)
                    {
                        change.state = state.into();
                        change.revision = revision.into();
                    }
                }
            }
            sessions.reviews.retain(|review| {
                !(review.chat == self.chat_id && review.id == id && review.hunks == hunks)
            });
            sessions.reviews.push(ChatReview {
                chat: self.chat_id,
                id: id.to_owned(),
                revision: revision.to_owned(),
                state: state.to_owned(),
                hunks: hunks.clone(),
            });
            Ok(())
        })?;
        self.dismiss_review_recovery(self.chat_id, id, &hunks)
    }

    /// Durable intent written and synced before a file or group can commit.
    pub(crate) fn stage_review_intent(
        &self,
        id: &str,
        revision: &str,
        state: &str,
        hunks: &[String],
        path: &str,
    ) -> io::Result<()> {
        if !valid_review(id, revision, state) || !valid_hunks(hunks) || path.len() > 512 {
            return Err(io::Error::other("The review decision is not valid."));
        }
        let mut hunks = hunks.to_vec();
        hunks.sort();
        self.stage_review_recovery(StagedDecision {
            workspace: self.workspace_id,
            chat: self.chat_id,
            id: id.to_owned(),
            hunks,
            revision: revision.to_owned(),
            state: state.to_owned(),
            path: path.to_owned(),
            committed: false,
        })
    }

    pub(crate) fn working_decisions(&self) -> io::Result<Vec<DecisionRecord>> {
        self.decisions(true)
    }
    pub(crate) fn review_decisions(&self) -> io::Result<Vec<DecisionRecord>> {
        self.decisions(false)
    }

    fn decisions(&self, scoped: bool) -> io::Result<Vec<DecisionRecord>> {
        self.read_sessions_view(|catalog, sessions| {
            let chat = catalog.chat(self.chat_id)?;
            Ok(sessions
                .reviews
                .iter()
                .filter(|review| review.chat == self.chat_id)
                .filter(|review| {
                    !scoped
                        || chat.workspace_context.is_none()
                        || chat
                            .messages
                            .iter()
                            .skip(chat.research_history_start)
                            .any(|m| m.id == review.id)
                })
                .map(|review| {
                    (
                        review.id.clone(),
                        review.revision.clone(),
                        review.state.clone(),
                        review.hunks.clone(),
                    )
                })
                .collect())
        })
    }

    #[cfg(test)]
    pub(crate) fn review_state(&self, id: &str) -> io::Result<Option<String>> {
        Ok(self
            .review_decisions()?
            .into_iter()
            .find(|review| review.0 == id)
            .map(|review| review.2))
    }

    /// Retire provider bindings and keep local chats and documents.
    /// A retired identity is not reactivated; the next send uses the new generation.
    pub fn rollback_sessions(&self) -> io::Result<()> {
        self.with_sessions(|catalog, sessions| {
            for chat in &mut catalog.chats {
                chat.advance_generation()?;
                for message in &mut chat.messages {
                    message.shareable = false;
                }
                let generation = chat.revision;
                retire_generation(sessions, chat.id, generation);
            }
            for intent in &mut sessions.intents {
                intent.phase = IntentPhase::Ambiguous;
                intent.handle = None;
            }
            Ok(())
        })
    }

    pub fn chat_generations(&self) -> io::Result<Vec<(u32, u64)>> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        Ok(catalog
            .chats
            .iter()
            .map(|chat| (chat.id, chat.revision))
            .collect())
    }

    /// Drop a resume handle after the session file was retired but the ledger
    /// write did not finish. The binding stays usable for a new session.
    pub(crate) fn release_cancelled_session(
        &self,
        provider: Provider,
        account: &str,
    ) -> io::Result<()> {
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        self.with_sessions(|catalog, sessions| {
            let generation = catalog.chat(self.chat_id)?.revision;
            if let Some(binding) = sessions.bindings.iter_mut().find(|binding| {
                binding_identity(
                    binding,
                    self.chat_id,
                    generation,
                    provider,
                    &account,
                    &roots,
                ) && !binding.retired
            }) {
                binding.handle = None;
                binding.can_resume = false;
            }
            Ok(())
        })
    }

    pub(crate) fn advance_retired_generation(
        &self,
        provider: Provider,
        account: &str,
    ) -> io::Result<u64> {
        let account = account_key(account)?;
        let roots = roots_key(&self.roots_key);
        self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat_mut(self.chat_id)?;
            let retired = sessions.bindings.iter().any(|binding| {
                binding_identity(
                    binding,
                    self.chat_id,
                    chat.revision,
                    provider,
                    &account,
                    &roots,
                ) && binding.retired
            });
            if retired {
                chat.advance_generation()?;
                let generation = chat.revision;
                retire_generation(sessions, self.chat_id, generation);
            }
            Ok(chat.revision)
        })
    }

    /// Record a terminal turn. A failed resume retires that generation in the same write.
    pub(crate) fn finish_turn(&self, completed: &Message, resume_failed: bool) -> io::Result<bool> {
        self.finish_with_amendments(completed, resume_failed, &[], None)
    }

    pub(crate) fn finish_with_amendments(
        &self,
        completed: &Message,
        resume_failed: bool,
        amendments: &[(String, String)],
        title: Option<&str>,
    ) -> io::Result<bool> {
        if !self.turn_is_local() {
            return Ok(false);
        }
        self.with_sessions(|catalog, sessions| {
            let chat = catalog.chat_mut(self.chat_id)?;
            let Some(saved) = chat
                .messages
                .iter_mut()
                .find(|message| message.id == completed.id)
            else {
                return Ok(false);
            };
            if chat.title.is_none() && matches!(completed.outcome, Outcome::Complete) {
                chat.title = title.map(str::to_owned);
            }
            let shareable = saved.shareable && completed.shareable && !resume_failed;
            saved.clone_from(completed);
            saved.shareable = shareable;
            for (id, base) in amendments {
                let finding = chat
                    .document_review
                    .as_mut()
                    .and_then(|r| r.snapshot.as_mut())
                    .and_then(|s| s.findings.iter_mut().find(|f| &f.id == id))
                    .ok_or_else(|| io::Error::other("Review superseded."))?;
                finding
                    .amendments
                    .push(crate::agent::document_review::Amendment {
                        operation: completed.id.clone(),
                        state: "pending".into(),
                        revision: base.clone(),
                    });
            }
            if resume_failed {
                saved.shareable = false;
                chat.advance_generation()?;
                let generation = chat.revision;
                retire_generation(sessions, self.chat_id, generation);
            }
            if let Some(index) = sessions
                .intents
                .iter()
                .position(|intent| intent.chat == self.chat_id && intent.turn == completed.id)
            {
                sessions.intents.remove(index);
                remember_blocked(sessions, &completed.id);
            }
            Ok(true)
        })
    }

    fn read_sessions_view<T>(
        &self,
        read: impl FnOnce(&Catalog, &Sessions) -> io::Result<T>,
    ) -> io::Result<T> {
        let (_directory, target, _lock) = self.lock()?;
        let catalog = Self::read(&target)?;
        let LedgerSlot::Ready(sessions) = &catalog.ledger else {
            return Err(storage_error());
        };
        read(&catalog, sessions)
    }

    fn turn_is_local(&self) -> bool {
        let path = self.lease_path();
        LIVE_TURNS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .any(|item| item.path == path && item.alive.load(Ordering::Acquire))
    }

    fn lease_path(&self) -> PathBuf {
        self.path.join(format!(
            "provider-lease-{}-{}",
            self.workspace_id, self.chat_id
        ))
    }

    pub fn begin_rollback(&self) -> io::Result<RollbackGuard> {
        let mut gate = rollback_gate();
        if gate.busy(&self.path) {
            return Err(rollback_busy());
        }
        let (file, lock) = match exclusive_file(&self.rollback_path()) {
            Ok(held) => held,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Err(rollback_busy()),
            Err(error) => return Err(error),
        };
        gate.rolling.push(self.path.clone());
        Ok(RollbackGuard {
            path: self.path.clone(),
            file: Some(file),
            _lock: lock,
        })
    }

    pub fn quiesce_turns(&self) -> io::Result<()> {
        for chat in self.list()?.chats {
            match self.clone().for_chat(chat.id).acquire_turn_lease() {
                Ok(lease) => drop(lease),
                Err(error) if is_live_turn(&error) => {
                    return Err(io::Error::other("A provider turn is still running."));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn rollback_path(&self) -> PathBuf {
        self.path
            .join(format!("provider-rollback-{}", self.workspace_id))
    }

    pub(crate) fn rollback_blocked(&self) -> io::Result<bool> {
        let gate = rollback_gate();
        if gate.busy(&self.path) {
            return Ok(true);
        }
        // The gate stays held so a same-process hold cannot open a second
        // descriptor and release this probe's record lock by closing it.
        match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.rollback_path())
        {
            Ok(file) => match platform::try_process_lock(&file) {
                Ok(_lock) => Ok(false),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(true),
                Err(_) => Err(storage_error()),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(storage_error()),
        }
    }

    pub(crate) fn acquire_turn_lease(&self) -> io::Result<TurnLease> {
        let path = self.lease_path();
        let mut live = LIVE_TURNS.lock().unwrap_or_else(|error| error.into_inner());
        live.retain(|item| item.alive.load(Ordering::Acquire));
        if live
            .iter()
            .any(|item| item.path == path && item.alive.load(Ordering::Acquire))
        {
            return Err(live_turn());
        }
        // Claim the file before publishing it. A second descriptor in this
        // process would replace the record lock and release it on close.
        let (file, lock) = match exclusive_file(&path) {
            Ok(held) => held,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Err(live_turn()),
            Err(error) => return Err(error),
        };
        let alive = std::sync::Arc::new(AtomicBool::new(true));
        live.push(LiveTurn {
            path,
            alive: std::sync::Arc::clone(&alive),
        });
        Ok(TurnLease {
            alive,
            file: Some(file),
            _lock: lock,
        })
    }

    fn hold_rollback_for_mutation(&self) -> io::Result<RollbackHold> {
        let mut gate = rollback_gate();
        if gate.busy(&self.path) {
            return Err(rollback_busy());
        }
        let (file, lock) = match exclusive_file(&self.rollback_path()) {
            Ok(held) => held,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Err(rollback_busy()),
            Err(error) => return Err(error),
        };
        gate.holds.push(self.path.clone());
        Ok(RollbackHold {
            path: self.path.clone(),
            file: Some(file),
            _lock: lock,
        })
    }

    fn with_sessions<T>(
        &self,
        update: impl FnOnce(&mut Catalog, &mut Sessions) -> io::Result<T>,
    ) -> io::Result<T> {
        let (directory, target, _lock) = self.lock()?;
        let mut catalog = Self::read(&target)?;
        let mut sessions = match std::mem::replace(&mut catalog.ledger, LedgerSlot::Omitted) {
            LedgerSlot::Ready(sessions) => sessions,
            LedgerSlot::Omitted => Sessions::empty(),
            LedgerSlot::Corrupt => return Err(storage_error()),
        };
        let result = update(&mut catalog, &mut sessions)?;
        compact(&catalog, &mut sessions);
        catalog.ledger = LedgerSlot::Ready(sessions);
        Self::write(&directory, &target, &catalog)?;
        Ok(result)
    }

    pub(crate) fn pending_reviews(&self) -> io::Result<Vec<StagedDecision>> {
        let (directory, _, _lock) = self.lock()?;
        read_recovery(&directory, self.workspace_id)
    }

    fn stage_review_recovery(&self, decision: StagedDecision) -> io::Result<()> {
        let (directory, _, _lock) = self.lock()?;
        let mut decisions = read_recovery(&directory, self.workspace_id)?;
        decisions.retain(|item| !same_decision(item, &decision));
        decisions.push(decision);
        write_recovery(&directory, self.workspace_id, &decisions)
    }

    fn dismiss_review_recovery(&self, chat: u32, id: &str, hunks: &[String]) -> io::Result<()> {
        let (directory, _, _lock) = self.lock()?;
        let mut decisions = read_recovery(&directory, self.workspace_id)?;
        let before = decisions.len();
        decisions.retain(|item| {
            !(item.workspace == self.workspace_id
                && item.chat == chat
                && item.id == id
                && item.hunks == hunks)
        });
        if decisions.len() == before {
            return Ok(());
        }
        write_recovery(&directory, self.workspace_id, &decisions)
    }

    fn write(directory: &File, target: &Path, catalog: &Catalog) -> io::Result<()> {
        let bytes = serde_json::to_vec(catalog).map_err(|_| storage_error())?;
        if bytes.len() as u64 > HISTORY_BYTES {
            return Err(storage_error());
        }
        let (mut file, stage) = stage_file(directory).map_err(|_| storage_error())?;
        file.write_all(&bytes).map_err(|_| storage_error())?;
        file.sync_all().map_err(|_| storage_error())?;
        persistence_gate()?;
        stage.replace(target).map_err(|_| storage_error())?;
        platform::sync_dir(directory).map_err(|_| storage_error())?;
        if let Some(workspace) = target
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<u64>().ok())
        {
            let side = sessions_path(&descriptor(directory), workspace);
            if side.is_file() {
                fs::remove_file(side).map_err(|_| storage_error())?;
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sessions {
    version: u8,
    bindings: Vec<SessionBinding>,
    intents: Vec<SessionIntent>,
    #[serde(default)]
    settled: Vec<String>,
    #[serde(default)]
    blocked: Vec<String>,
    #[serde(default)]
    reviews: Vec<ChatReview>,
}

impl Sessions {
    fn empty() -> Self {
        Self {
            version: 1,
            bindings: Vec::new(),
            intents: Vec::new(),
            settled: Vec::new(),
            blocked: Vec::new(),
            reviews: Vec::new(),
        }
    }

    fn has_records(&self) -> bool {
        !self.bindings.is_empty()
            || !self.intents.is_empty()
            || !self.settled.is_empty()
            || !self.blocked.is_empty()
            || !self.reviews.is_empty()
    }

    fn valid(&self) -> bool {
        self.version == 1
            && self.bindings.len() <= SESSION_BINDINGS
            && self.intents.len() <= SESSION_INTENTS
            && self.settled.len() <= SESSION_SETTLED
            && self.blocked.len() <= BLOCKED_TURNS
            && self.reviews.len() <= CHAT_LIMIT * REVIEW_DECISIONS
            && self.reviews.iter().all(ChatReview::valid)
            && self.blocked.iter().all(|turn| valid_turn(turn))
            && self.bindings.iter().all(SessionBinding::valid)
            && self.intents.iter().all(SessionIntent::valid)
            && self.settled.iter().all(|turn| valid_turn(turn))
            && self.intents.iter().all(|intent| {
                self.settled.iter().all(|turn| turn != &intent.turn)
                    && self
                        .intents
                        .iter()
                        .filter(|other| other.turn == intent.turn)
                        .count()
                        == 1
            })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionBinding {
    chat: u32,
    generation: u64,
    provider: Provider,
    account: String,
    roots: String,
    #[serde(default)]
    handle: Option<String>,
    retired: bool,
    can_start: bool,
    can_resume: bool,
    #[serde(default)]
    reviews: Vec<SessionReview>,
}

impl SessionBinding {
    fn valid(&self) -> bool {
        self.chat != 0
            && valid_key(&self.account)
            && valid_key(&self.roots)
            && self
                .handle
                .as_ref()
                .is_none_or(|handle| valid_handle(handle))
            && self.reviews.len() <= REVIEW_DECISIONS
            && self.reviews.iter().all(SessionReview::valid)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionReview {
    id: String,
    revision: String,
    state: String,
}

impl SessionReview {
    fn valid(&self) -> bool {
        valid_review(&self.id, &self.revision, &self.state)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatReview {
    chat: u32,
    id: String,
    revision: String,
    state: String,
    #[serde(default)]
    hunks: Vec<String>,
}

impl ChatReview {
    fn valid(&self) -> bool {
        self.chat != 0
            && valid_review(&self.id, &self.revision, &self.state)
            && valid_hunks(&self.hunks)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionIntent {
    chat: u32,
    turn: String,
    generation: u64,
    provider: Provider,
    account: String,
    roots: String,
    #[serde(default)]
    handle: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ephemeral: bool,
    phase: IntentPhase,
}

impl SessionIntent {
    fn valid(&self) -> bool {
        self.chat != 0
            && valid_turn(&self.turn)
            && valid_key(&self.account)
            && valid_key(&self.roots)
            && (!self.ephemeral || self.handle.is_none())
            && self
                .handle
                .as_ref()
                .is_none_or(|handle| valid_handle(handle))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum IntentPhase {
    Dispatched,
    Ambiguous,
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

fn sessions_path(directory: &Path, workspace: u64) -> PathBuf {
    directory.join(format!("provider-sessions-{workspace}.json"))
}

fn read_sessions_from(path: &Path) -> io::Result<Sessions> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Sessions::empty()),
        Err(_) => return Err(storage_error()),
        Ok(meta) if !meta.is_file() || meta.len() > SESSION_BYTES => return Err(storage_error()),
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|_| storage_error())?;
    let sessions: Sessions = serde_json::from_slice(&bytes).map_err(|_| storage_error())?;
    if sessions.valid() {
        Ok(sessions)
    } else {
        Err(storage_error())
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(HEX[(byte >> 4) as usize]));
        encoded.push(char::from(HEX[(byte & 0xf) as usize]));
    }
    encoded
}

fn account_key(account: &str) -> io::Result<String> {
    if account.len() > 256 || account.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(io::Error::other(
            "The provider session did not match this chat.",
        ));
    }
    Ok(hex_bytes(&Sha256::digest(account.as_bytes())))
}

fn roots_key(roots: &[u8; 32]) -> String {
    hex_bytes(roots)
}

fn valid_key(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_turn(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn valid_handle(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn valid_hunks(hunks: &[String]) -> bool {
    hunks.len() <= 32 && hunks.iter().all(|hunk| valid_turn(hunk))
}

fn valid_review(id: &str, revision: &str, state: &str) -> bool {
    valid_turn(id)
        && !revision.is_empty()
        && revision.len() <= 128
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':'))
        && matches!(state, "accepted" | "rejected" | "conflict")
}

fn binding_identity(
    binding: &SessionBinding,
    chat: u32,
    generation: u64,
    provider: Provider,
    account: &str,
    roots: &str,
) -> bool {
    binding.chat == chat
        && binding.generation == generation
        && binding.provider == provider
        && binding.account == account
        && binding.roots == roots
}

fn interrupt_open_turns(
    catalog: &mut Catalog,
    sessions: &mut Sessions,
    chat: u32,
) -> io::Result<()> {
    let mut interrupted = Vec::new();
    for intent in &mut sessions.intents {
        if intent.chat == chat && intent.phase == IntentPhase::Dispatched {
            intent.phase = IntentPhase::Ambiguous;
            intent.handle = None;
            if !intent.ephemeral {
                interrupted.push((intent.provider, intent.account.clone(), intent.generation));
            }
        }
    }
    for binding in &mut sessions.bindings {
        if binding.chat != chat || binding.retired {
            continue;
        }
        if interrupted.iter().any(|(provider, account, generation)| {
            binding.provider == *provider
                && binding.account == *account
                && binding.generation == *generation
        }) {
            binding.handle = None;
            binding.can_resume = false;
        }
    }
    let turns: Vec<String> = sessions
        .intents
        .iter()
        .filter(|intent| intent.chat == chat)
        .map(|intent| intent.turn.clone())
        .collect();
    let chat = catalog.chat_mut(chat)?;
    for turn in turns {
        if let Some(message) = chat.messages.iter_mut().find(|message| message.id == turn)
            && !matches!(message.outcome, Outcome::Complete)
        {
            message.outcome = Outcome::Interrupted;
            message.shareable = false;
        }
    }
    Ok(())
}

fn retire_generation(sessions: &mut Sessions, chat: u32, generation: u64) {
    for binding in &mut sessions.bindings {
        if binding.chat == chat && binding.generation != generation {
            binding.retired = true;
            binding.handle = None;
            binding.can_resume = false;
        }
    }
    for intent in &mut sessions.intents {
        if intent.chat == chat && intent.generation != generation {
            intent.phase = IntentPhase::Ambiguous;
            intent.handle = None;
        }
    }
}

fn retire_mismatched(
    sessions: &mut Sessions,
    chat: u32,
    generation: u64,
    provider: Provider,
    account: &str,
    roots: &str,
) {
    for binding in &mut sessions.bindings {
        if binding.chat == chat
            && !binding_identity(binding, chat, generation, provider, account, roots)
        {
            binding.retired = true;
            binding.handle = None;
            binding.can_resume = false;
        }
    }
}

fn activate_binding(
    sessions: &mut Sessions,
    chat: u32,
    generation: u64,
    provider: Provider,
    account: String,
    roots: String,
) -> io::Result<()> {
    if let Some(binding) = sessions
        .bindings
        .iter_mut()
        .find(|binding| binding_identity(binding, chat, generation, provider, &account, &roots))
    {
        if binding.retired {
            return Err(io::Error::other(
                "This chat’s provider session was retired.",
            ));
        }
        return Ok(());
    }
    if sessions.bindings.len() >= SESSION_BINDINGS {
        return Err(storage_error());
    }
    sessions.bindings.push(SessionBinding {
        chat,
        generation,
        provider,
        account,
        roots,
        handle: None,
        retired: false,
        can_start: true,
        can_resume: false,
        reviews: Vec::new(),
    });
    Ok(())
}

fn remember_blocked(sessions: &mut Sessions, turn: &str) {
    if !valid_turn(turn)
        || sessions.blocked.iter().any(|id| id == turn)
        || sessions.settled.iter().any(|id| id == turn)
    {
        return;
    }
    sessions.blocked.push(turn.to_owned());
    if sessions.blocked.len() > BLOCKED_TURNS {
        let extra = sessions.blocked.len() - BLOCKED_TURNS;
        sessions.blocked.drain(0..extra);
    }
}

fn turn_blocked(sessions: &Sessions, turn: &str) -> bool {
    sessions.settled.iter().any(|id| id == turn)
        || sessions.blocked.iter().any(|id| id == turn)
        || sessions.intents.iter().any(|intent| intent.turn == turn)
}

fn seal_chat(sessions: &mut Sessions, chat: u32) {
    for binding in &mut sessions.bindings {
        if binding.chat == chat {
            binding.retired = true;
            binding.handle = None;
            binding.can_resume = false;
        }
    }
    let turns: Vec<String> = sessions
        .intents
        .iter()
        .filter(|intent| intent.chat == chat)
        .map(|intent| intent.turn.clone())
        .collect();
    sessions.intents.retain(|intent| intent.chat != chat);
    for turn in turns {
        remember_blocked(sessions, &turn);
    }
}

fn compact(catalog: &Catalog, sessions: &mut Sessions) {
    let pending = std::mem::take(&mut sessions.intents);
    for intent in pending {
        if intent.phase == IntentPhase::Dispatched {
            sessions.intents.push(intent);
        } else {
            remember_blocked(sessions, &intent.turn);
        }
    }
    sessions.bindings.retain(|binding| {
        if !binding.retired {
            return true;
        }
        catalog
            .chats
            .iter()
            .find(|chat| chat.id == binding.chat)
            .is_some_and(|chat| binding.generation >= chat.revision)
    });
    while sessions.bindings.len() > SESSION_BINDINGS {
        let Some(index) = sessions.bindings.iter().position(|binding| binding.retired) else {
            break;
        };
        sessions.bindings.remove(index);
    }
    let mut counts = std::collections::HashMap::<u32, usize>::new();
    let mut kept = Vec::new();
    for review in sessions.reviews.iter().rev() {
        let count = counts.entry(review.chat).or_insert(0);
        if *count < REVIEW_DECISIONS {
            *count += 1;
            kept.push(review.clone());
        }
    }
    kept.reverse();
    sessions.reviews = kept;
}

fn rollback_gate() -> std::sync::MutexGuard<'static, RollbackGate> {
    ROLLBACK.lock().unwrap_or_else(|error| error.into_inner())
}

fn wait_for_catalog_gate() {
    #[cfg(test)]
    {
        if let Ok(path) = std::env::var("OFFISH_CREATE_GATE") {
            let paused = PathBuf::from(format!("{path}.paused"));
            let go = PathBuf::from(format!("{path}.go"));
            let _ = fs::write(&paused, b"1");
            let start = std::time::Instant::now();
            while !go.exists() && start.elapsed() < std::time::Duration::from_secs(5) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let gate = CATALOG_PAUSE.with(|slot| slot.borrow().clone());
        if let Some(gate) = gate {
            gate.reached.store(true, Ordering::Release);
            let mut open = gate.open.lock().unwrap_or_else(|error| error.into_inner());
            while !*open {
                open = gate
                    .cv
                    .wait(open)
                    .unwrap_or_else(|error| error.into_inner());
            }
        }
    }
}

fn live_turn() -> io::Error {
    io::Error::other("Finish or cancel the active turn first.")
}

fn rollback_busy() -> io::Error {
    io::Error::other("Provider sessions are being rolled back.")
}

fn exclusive_file(path: &Path) -> io::Result<(File, platform::Lock)> {
    if let Some(parent) = path.parent() {
        platform::create_private_dir(parent, true).map_err(|_| storage_error())?;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|_| storage_error())?;
    let lock = platform::try_process_lock(&file)?;
    Ok((file, lock))
}

fn is_live_turn(error: &io::Error) -> bool {
    error.to_string() == "Finish or cancel the active turn first."
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StagedDecision {
    #[serde(default)]
    pub workspace: u64,
    pub chat: u32,
    pub id: String,
    pub hunks: Vec<String>,
    pub revision: String,
    pub state: String,
    pub path: String,
    #[serde(default)]
    pub committed: bool,
}

fn same_decision(left: &StagedDecision, right: &StagedDecision) -> bool {
    left.workspace == right.workspace
        && left.chat == right.chat
        && left.id == right.id
        && left.hunks == right.hunks
}

fn recovery_name(workspace: u64) -> String {
    format!("review-recovery-{workspace}.json")
}

fn read_recovery(directory: &File, workspace: u64) -> io::Result<Vec<StagedDecision>> {
    adopt_legacy_recovery(directory, workspace)?;
    read_named(directory, &recovery_name(workspace))
}

fn read_named(directory: &File, name: &str) -> io::Result<Vec<StagedDecision>> {
    let path = descriptor(directory).join(name);
    let mut file = match open(&path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(storage_error()),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|_| storage_error())?;
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&bytes).map_err(|_| storage_error())
}

/// Move the shared recovery file only when one catalog proves which workspace
/// owns it. Several catalogs leave the file in place and unread.
fn adopt_legacy_recovery(directory: &File, workspace: u64) -> io::Result<()> {
    let legacy = descriptor(directory).join("review-recovery.json");
    if !legacy.is_file() {
        return Ok(());
    }
    let catalogs = numeric_catalogs(directory)?;
    if catalogs.len() != 1 || catalogs[0] != workspace {
        return Ok(());
    }
    let mut decisions = read_named(directory, "review-recovery.json")?;
    if decisions.is_empty() {
        fs::remove_file(&legacy).map_err(|_| storage_error())?;
        platform::sync_dir(directory).map_err(|_| storage_error())?;
        return Ok(());
    }
    if decisions
        .iter()
        .any(|item| item.workspace != 0 && item.workspace != workspace)
    {
        return Ok(());
    }
    let mut current = read_named(directory, &recovery_name(workspace))?;
    for decision in &mut decisions {
        if decision.workspace == 0 {
            decision.workspace = workspace;
        }
    }
    for decision in decisions {
        if decision.workspace == workspace
            && !current.iter().any(|item| same_decision(item, &decision))
        {
            current.push(decision);
        }
    }
    write_recovery(directory, workspace, &current)?;
    if legacy.is_file() {
        fs::remove_file(&legacy).map_err(|_| storage_error())?;
        platform::sync_dir(directory).map_err(|_| storage_error())?;
    }
    Ok(())
}

fn numeric_catalogs(directory: &File) -> io::Result<Vec<u64>> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(descriptor(directory)).map_err(|_| storage_error())? {
        let entry = entry.map_err(|_| storage_error())?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        let Ok(id) = stem.parse::<u64>() else {
            continue;
        };
        if stem == id.to_string() {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn write_recovery(
    directory: &File,
    workspace: u64,
    decisions: &[StagedDecision],
) -> io::Result<()> {
    #[cfg(test)]
    if RECOVERY_FAULT.with(|flag| flag.replace(false)) {
        return Err(io::Error::other(
            "The review recovery record could not be saved.",
        ));
    }
    let target = descriptor(directory).join(recovery_name(workspace));
    if decisions.is_empty() {
        if target.is_file() {
            fs::remove_file(&target).map_err(|_| storage_error())?;
            platform::sync_dir(directory).map_err(|_| storage_error())?;
        }
        return Ok(());
    }
    let bytes = serde_json::to_vec(decisions).map_err(|_| storage_error())?;
    if bytes.len() > 64 * 1024 {
        return Err(storage_error());
    }
    let (mut file, stage) = stage_file(directory).map_err(|_| storage_error())?;
    file.write_all(&bytes).map_err(|_| storage_error())?;
    file.sync_all().map_err(|_| storage_error())?;
    #[cfg(test)]
    {
        if std::env::var("OFFISH_RECOVERY_EXIT").ok().as_deref() == Some("1") {
            unsafe { libc::_exit(7) }
        }
        if RECOVERY_PUBLISH_FAULT.with(|flag| flag.replace(false)) {
            return Err(io::Error::other(
                "The review recovery record could not be saved.",
            ));
        }
    }
    stage.replace(&target).map_err(|_| storage_error())?;
    platform::sync_dir(directory).map_err(|_| storage_error())
}

#[cfg(test)]
std::thread_local! {
    static RECOVERY_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RECOVERY_PUBLISH_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn fail_next_recovery_write() {
    RECOVERY_FAULT.with(|flag| flag.set(true));
}

#[cfg(test)]
pub(crate) fn fail_before_recovery_publish() {
    RECOVERY_PUBLISH_FAULT.with(|flag| flag.set(true));
}

fn persistence_gate() -> io::Result<()> {
    #[cfg(test)]
    {
        let owned = FAULT_OWNER.with(|flag| flag.get());
        let _guard = if owned {
            None
        } else {
            Some(FAULT_LOCK.lock().unwrap_or_else(|error| error.into_inner()))
        };
        let left = WRITE_FAULT.load(Ordering::Relaxed);
        if left > 0 {
            if left == 1 {
                WRITE_FAULT.store(0, Ordering::Relaxed);
                return Err(io::Error::other(
                    "The conversation record could not be saved.",
                ));
            }
            WRITE_FAULT.store(left - 1, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[cfg(test)]
static WRITE_FAULT: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
static FAULT_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
std::thread_local! {
    static FAULT_OWNER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct FaultWindow(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl Drop for FaultWindow {
    fn drop(&mut self) {
        WRITE_FAULT.store(0, Ordering::Relaxed);
        FAULT_OWNER.with(|flag| flag.set(false));
    }
}

#[cfg(test)]
pub(crate) fn begin_write_faults() -> FaultWindow {
    let guard = FAULT_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    FAULT_OWNER.with(|flag| flag.set(true));
    FaultWindow(guard)
}

#[cfg(test)]
pub(crate) fn arm_write_fault(skip: usize) {
    WRITE_FAULT.store(skip.saturating_add(1), Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) struct CatalogPause {
    pub open: Mutex<bool>,
    pub cv: std::sync::Condvar,
    pub reached: AtomicBool,
}

#[cfg(test)]
thread_local! {
    static CATALOG_PAUSE: std::cell::RefCell<Option<std::sync::Arc<CatalogPause>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn pause_before_new_chat(gate: std::sync::Arc<CatalogPause>) {
    CATALOG_PAUSE.with(|slot| *slot.borrow_mut() = Some(gate));
}

struct LiveTurn {
    path: PathBuf,
    alive: std::sync::Arc<AtomicBool>,
}

static LIVE_TURNS: Mutex<Vec<LiveTurn>> = Mutex::new(Vec::new());

struct RollbackGate {
    rolling: Vec<PathBuf>,
    holds: Vec<PathBuf>,
}

impl RollbackGate {
    fn busy(&self, path: &Path) -> bool {
        self.rolling.iter().any(|rolling| rolling == path)
            || self.holds.iter().any(|held| held == path)
    }
}

static ROLLBACK: Mutex<RollbackGate> = Mutex::new(RollbackGate {
    rolling: Vec::new(),
    holds: Vec::new(),
});

pub(crate) struct TurnLease {
    alive: std::sync::Arc<AtomicBool>,
    file: Option<File>,
    _lock: platform::Lock,
}

impl Drop for TurnLease {
    fn drop(&mut self) {
        // Close the descriptor before forgetting the claim. A concurrent
        // acquire then either still sees the lock or takes a free file, and
        // the claim cannot outlive the descriptor that owned it.
        let mut live = LIVE_TURNS.lock().unwrap_or_else(|error| error.into_inner());
        drop(self.file.take());
        self.alive.store(false, Ordering::Release);
        live.retain(|item| item.alive.load(Ordering::Acquire));
    }
}

struct RollbackHold {
    path: PathBuf,
    file: Option<File>,
    _lock: platform::Lock,
}

impl Drop for RollbackHold {
    fn drop(&mut self) {
        let mut gate = rollback_gate();
        // Release the record lock before the claim. A waiter blocked on the
        // gate then locks a free file instead of closing over this one.
        drop(self.file.take());
        gate.holds.retain(|path| path != &self.path);
    }
}

/// Same-process exclusion plus the rollback record lock. The lock is what
/// another process observes, and it ends when this process closes the file.
pub struct RollbackGuard {
    path: PathBuf,
    file: Option<File>,
    _lock: platform::Lock,
}

impl RollbackGuard {
    pub fn holds(&self, history: &HistoryStore) -> bool {
        self.path == history.path
    }
}

impl Drop for RollbackGuard {
    fn drop(&mut self) {
        let mut gate = rollback_gate();
        drop(self.file.take());
        gate.rolling.retain(|path| path != &self.path);
    }
}
