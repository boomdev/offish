//! Host-mediated conversation turns with bounded workspace access.
#[cfg(target_os = "linux")]
pub mod acp;
pub mod document_review;
pub mod provider;
pub mod transfer;

use crate::{
    markdown::{PROFILE_VERSION, SourceEdit, SourceEdits, SourceMap, front_matter_range},
    workspace::{
        context::{
            ContextReader, Snippet,
            history::{
                FollowUp, HistoryStore, Message, Outcome, Provider, RollbackGuard, SessionResume,
                TokenUsage,
            },
        },
        review::{Hunk, Proposal, SourceReference, changesets},
    },
    workspaces::ActiveWorkspace,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

pub mod codex;
mod creation;
pub mod cursor;
mod native;
pub(crate) mod session_state;
pub use native::{
    Access as FixtureAccess, AccessStatus as FixtureAccessStatus, Scope as FixtureScope,
};

pub fn native_fixture_access(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
) -> Option<FixtureAccessStatus> {
    native::access_status(workspace, history)
}

pub fn revoke_fixture_access(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    scope: FixtureScope,
) -> io::Result<()> {
    native::revoke_access(workspace, history, scope)
}

pub fn forget_fixture_chat(workspace: &ActiveWorkspace, history: &HistoryStore) -> io::Result<()> {
    native::forget_chat(workspace, history)
}

/// Retire provider bindings without deleting local chats or documents.
pub fn record_review_decision(
    history: &HistoryStore,
    id: &str,
    revision: &str,
    state: &str,
    hunks: &[String],
    path: &str,
) -> io::Result<()> {
    history.record_review(Provider::Offline, "", id, revision, state, hunks, path)
}

pub fn note_review_decision(
    history: &HistoryStore,
    id: &str,
    revision: &str,
    state: &str,
    hunks: &[String],
    path: &str,
) -> io::Result<()> {
    if !history.load()?.iter().any(|message| message.id == id) {
        return Err(io::Error::other("The review does not belong to this chat."));
    }
    history.stage_review_intent(id, revision, state, hunks, path)?;
    record_review_decision(history, id, revision, state, hunks, path)
}

/// Reconcile decisions whose files were saved but whose ledger write did not
/// finish. This records the existing outcome; it does not apply the edit again.
pub fn recover_review_decisions(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
) -> io::Result<()> {
    let pending = history.pending_reviews()?;
    for decision in pending
        .into_iter()
        .filter(|item| item.workspace == history.workspace_id() && item.chat == history.chat_id())
    {
        let revision = match decision.state.as_str() {
            "rejected" | "conflict" => Some(decision.revision.clone()),
            "accepted" if decision.path.is_empty() => match workspace.available_roots().next() {
                Some((_, root)) => match root.recovery_path() {
                    Some(recovery) => {
                        let committed = changesets::Store::open(recovery, workspace)?
                            .committed_chat(&decision.id)?;
                        (committed == Some(history.chat_id())).then(|| decision.revision.clone())
                    }
                    None => None,
                },
                None => None,
            },
            "accepted" => {
                let Ok((_, root, relative)) = workspace.route(&decision.path) else {
                    continue;
                };
                root.committed_selection(relative, &decision.id, &decision.hunks)?
            }
            _ => None,
        };
        let Some(revision) = revision else {
            continue;
        };
        history.record_review(
            Provider::Offline,
            "",
            &decision.id,
            &revision,
            &decision.state,
            &decision.hunks,
            &decision.path,
        )?;
    }
    Ok(())
}

/// Stage recoverable ownership, then apply one hunk. A crash before the file
/// commit leaves an intent that is not reported as accepted. A crash after the
/// commit is recorded from the checkpoint, including when a later hunk is head.
pub fn accept_chat_hunk(
    history: &HistoryStore,
    root: &crate::workspace::Workspace,
    proposal: &Proposal,
    hunk_id: &str,
    path: &str,
) -> io::Result<crate::workspace::review::Acceptance> {
    let selected = [hunk_id.to_owned()];
    history.stage_review_intent(
        &proposal.operation_id,
        &proposal.base_revision,
        "accepted",
        &selected,
        path,
    )?;
    if let Some(recovered) = root.recover_selected_hunks(proposal, &selected)? {
        if let crate::workspace::review::Acceptance::Accepted { revision, .. } = &recovered {
            history
                .record_review(
                    Provider::Offline,
                    "",
                    &proposal.operation_id,
                    revision,
                    "accepted",
                    &selected,
                    path,
                )
                .map_err(saved_but_unrecorded)?;
        }
        return Ok(recovered);
    }
    let result = root.accept_proposal(proposal, &selected)?;
    match &result {
        crate::workspace::review::Acceptance::Accepted { revision, .. } => {
            history
                .record_review(
                    Provider::Offline,
                    "",
                    &proposal.operation_id,
                    revision,
                    "accepted",
                    &selected,
                    path,
                )
                .map_err(saved_but_unrecorded)?;
        }
        crate::workspace::review::Acceptance::Conflict { .. } => {
            history.record_review(
                Provider::Offline,
                "",
                &proposal.operation_id,
                &proposal.base_revision,
                "conflict",
                &selected,
                path,
            )?;
        }
    }
    Ok(result)
}

fn saved_but_unrecorded(error: io::Error) -> io::Error {
    io::Error::other(format!(
        "The edit was saved, but the review decision was not recorded. Retry to record it. {error}"
    ))
}

pub fn rollback_provider_sessions(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
) -> io::Result<()> {
    let guard = history.begin_rollback()?;
    complete_provider_rollback(workspace, history, &guard)
}

pub fn complete_provider_rollback(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    guard: &RollbackGuard,
) -> io::Result<()> {
    if !guard.holds(history) {
        return Err(io::Error::other("Provider sessions are being rolled back."));
    }
    history.quiesce_turns()?;
    let generations = history.chat_generations()?;
    for (chat, generation) in &generations {
        let place = cursor::Place {
            root: history.directory().to_owned(),
            workspace: workspace.record.id,
            chat: *chat,
            generation: *generation,
        };
        cursor::tombstone(&place)?;
        cursor::remove_chat_bindings_through(&place)?;
        session_state::clear(history.directory(), workspace.record.id, *chat)?;
        if native_fixture_enabled() {
            let scoped = HistoryStore::new(history.directory(), workspace)?.for_chat(*chat);
            forget_fixture_chat(workspace, &scoped)?;
        }
    }
    history.rollback_sessions()
}

pub fn resolve_fixture_review(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    path: &str,
    proposal: &Proposal,
    hunk_id: Option<String>,
) -> io::Result<Option<crate::workspace::review::Acceptance>> {
    native::review_decision(workspace, history, path, proposal, hunk_id)
}

pub fn startup_driver() -> Option<i32> {
    native::startup_driver()
}

pub fn native_fixture_ready(
    workspace: &crate::workspaces::ActiveWorkspace,
    history: &crate::workspace::context::history::HistoryStore,
) -> bool {
    native::ready(workspace, history)
}

pub fn native_fixture_enabled() -> bool {
    native::fixture_switch()
}
pub use creation::{Created, Receipt as CreationReceipt};
#[cfg(test)]
mod tests;

const PROMPT_BYTES: usize = 2048;
const DOCUMENT_BYTES: usize = 48 * 1024;
const REPLACEMENT_BYTES: usize = 64 * 1024;
// Failsafe for stalled or looping providers. Never charge reads or tokens against a quota.
const WORKSPACE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
const INLINE_SELECTIONS: usize = 8;
const EXPANDED_PROMPT_BYTES: usize = 32 * 1024;
const EDIT_MODE_GUIDANCE: &str =
    "You’re in Ask mode. Switch to Edit mode and send the request again to propose this change.";
static TURN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default)]
    provider: Provider,
    prompt: String,
    selection: Option<Selection>,
    folder: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    settings: provider::Settings,
    mentions: Vec<Mention>,
    #[serde(default)]
    inline: Vec<InlineAttachment>,
    #[serde(default)]
    review: Vec<document_review::discussion::Comment>,
    #[serde(default)]
    research: Option<ResearchChoice>,
    #[serde(default)]
    pdf_correction: Option<PdfCorrectionRequest>,
}

impl Request {
    fn configure_workspace(&mut self) {
        let provider = self.provider;
        self.settings.workspace_tools = cfg!(target_os = "linux")
            && matches!(provider, Provider::Codex | Provider::Cursor)
            && self.pdf_correction.is_none()
            && self.review.is_empty();
        if self.pdf_correction.is_some() {
            self.research = None;
        } else if matches!(
            provider,
            Provider::Codex | Provider::Cursor | Provider::Opencode
        ) {
            self.research = Some(ResearchChoice {
                scope: "workspace".into(),
                folder: None,
                find_target: self.mode == Mode::Edit && self.selection.is_none(),
            });
        } else {
            self.research = None;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfCorrectionRequest {
    pub path: String,
    pub base: String,
    pub page: u32,
    pub source_path: String,
    pub source_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResearchChoice {
    scope: String,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    find_target: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    path: String,
    /// Saved revision known to the client. Absent means resolve it during preparation.
    #[serde(default)]
    base: Option<String>,
    from: Option<usize>,
    to: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mention {
    path: String,
    directory: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum InlineAttachment {
    ActiveDocument {
        path: String,
        base: String,
    },
    File {
        at: usize,
        path: String,
        directory: bool,
    },
    Selection {
        at: usize,
        path: String,
        base: String,
        from: usize,
        to: usize,
    },
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Ask,
    #[default]
    Edit,
}

#[derive(Clone, Serialize)]
pub struct Prepared {
    provider: Provider,
    id: String,
    prompt: String,
    #[serde(skip)]
    stored_prompt: String,
    #[serde(skip)]
    discussion: Option<document_review::discussion::Context>,
    #[serde(skip)]
    history_revision: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    followup: Vec<FollowUp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor_route: Option<cursor::Route>,
    #[serde(skip)]
    cursor_approval: Option<cursor::Approval>,
    #[serde(skip)]
    codex_session_account: Option<String>,
    #[serde(skip)]
    workspace_account: Option<String>,
    #[serde(skip)]
    opencode_subject: Option<String>,
    selection: Option<Captured>,
    creation_folder: Option<creation::Folder>,
    mode: Mode,
    settings: provider::Settings,
    files: Vec<Snippet>,
    #[serde(skip)]
    document_count: usize,
    #[serde(skip)]
    explicit_documents: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    folders: Vec<FolderReference>,
    #[serde(skip)]
    transfer: bool,
    #[serde(skip)]
    inline_revisions: Vec<(String, String)>,
    limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    research: Option<ResearchView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fixture_access: Option<FixtureAccessStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf_source: Option<SourceReference>,
}

#[derive(Clone, Serialize)]
struct FolderReference {
    path: String,
    label: String,
}

#[derive(Clone, Serialize)]
struct ResearchView {
    summary: String,
    find_target: bool,
}

#[derive(Clone, Serialize)]
struct Captured {
    path: String,
    base: String,
    from: usize,
    to: usize,
    text: String,
    whole: bool,
    #[serde(skip)]
    crlf: bool,
}

#[derive(Clone, Serialize)]
struct ReviewDecision {
    id: String,
    revision: String,
    state: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hunks: Vec<String>,
}

#[derive(Clone, Serialize)]
struct WorkingNote {
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    decisions: Vec<ReviewDecision>,
}

#[derive(Clone)]
pub(super) struct PdfPageTurn {
    pub(super) source_label: String,
    pub(super) page: u32,
    pub(super) page_count: u32,
    pub(super) warning: Option<String>,
    #[cfg(target_os = "linux")]
    pub(super) pdf_bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct PdfReviewImage {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
struct StagedPdfReview {
    path: String,
    base_revision: String,
    reference: SourceReference,
    image: Option<PdfReviewImage>,
}

struct ProviderContext<'a> {
    prompt: &'a str,
    followup: &'a [FollowUp],
    selection: Option<&'a Captured>,
    creation_folder: Option<&'a creation::Folder>,
    working: Option<&'a WorkingNote>,
    mode: Mode,
    settings: &'a provider::Settings,
    files: &'a [Snippet],
    codex_documents: Vec<(String, String)>,
    cursor_documents: Vec<(String, String)>,
    folders: &'a [FolderReference],
    research: Option<std::sync::Arc<std::sync::Mutex<crate::workspace::research::Grant>>>,
    native: Option<native::Turn>,
    /// Cursor binding for this chat generation and account. Absent for other providers.
    cursor: Option<cursor::Approval>,
    codex_session: Option<codex::ProductionSession>,
    research_followup: Vec<String>,
    pdf_page: Option<PdfPageTurn>,
}

trait Adapter {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send>;
    fn cursor_worker(&self) -> Option<cursor::Control> {
        None
    }
}

/// The provider thread holds `WorkerDone` until it returns. Waiting is how a
/// cancelled turn keeps its lease until that thread has actually exited.
#[derive(Clone)]
pub(crate) struct Worker {
    done: Arc<(Mutex<bool>, Condvar)>,
}

pub(crate) struct WorkerDone(Arc<(Mutex<bool>, Condvar)>);

impl Worker {
    pub(crate) fn pair() -> (Self, WorkerDone) {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        (
            Self {
                done: Arc::clone(&done),
            },
            WorkerDone(done),
        )
    }

    pub(crate) fn wait(self) {
        let (lock, condition) = &*self.done;
        let mut done = lock.lock().unwrap_or_else(|error| error.into_inner());
        while !*done {
            done = condition
                .wait(done)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
}

impl Drop for WorkerDone {
    fn drop(&mut self) {
        let (lock, condition) = &*self.0;
        let mut done = lock.lock().unwrap_or_else(|error| error.into_inner());
        *done = true;
        condition.notify_all();
    }
}

thread_local! {
    static PUBLISHED_WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

pub(crate) fn publish_worker(worker: Worker) {
    PUBLISHED_WORKER.with(|slot| *slot.borrow_mut() = Some(worker));
}

fn take_published_worker() -> Option<Worker> {
    PUBLISHED_WORKER.with(|slot| slot.borrow_mut().take())
}

enum Event {
    Usage(TokenUsage),
    Activity(String),
    Pending,
    Complete,
    Text(String),
    Answer(String),
    #[cfg(target_os = "linux")]
    PdfPageImage {
        bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
    #[cfg(target_os = "linux")]
    Workspace(Box<codex::pilot::ResultSet>),
    Candidate(SourceEdit),
    Create(creation::Candidate),
    Group(Vec<GroupCandidate>),
    Bound(String),
    Failed(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupCandidate {
    capture_id: Option<String>,
    replacement: Option<String>,
    create: Option<creation::Candidate>,
}

impl GroupCandidate {
    fn contains(&self, needle: &str) -> bool {
        self.capture_id
            .as_ref()
            .is_some_and(|id| id.contains(needle))
            || self
                .replacement
                .as_ref()
                .is_some_and(|text| text.contains(needle))
            || self
                .create
                .as_ref()
                .is_some_and(|file| file.path.contains(needle) || file.text.contains(needle))
    }
}

struct Fixture;

impl Adapter for Fixture {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let researching = context.research.is_some();
        let finding = context
            .research
            .as_ref()
            .is_some_and(|grant| grant.lock().ok().is_some_and(|grant| grant.find_target));
        if researching && (context.mode == Mode::Ask || finding && context.selection.is_none()) {
            return Box::new(
                [
                    Event::Text(
                        "The offline test provider does not search the workspace or choose a file."
                            .into(),
                    ),
                    Event::Complete,
                ]
                .into_iter(),
            );
        }
        if context.mode == Mode::Ask && context.prompt == "What did I say in my previous message?" {
            let answer = context.followup.last().map_or_else(
                || "There is no approved earlier message in this chat.".into(),
                |turn| format!("Your previous message was: {}", turn.prompt),
            );
            return Box::new([Event::Text(answer), Event::Complete].into_iter());
        }
        if let Some(path) = context
            .prompt
            .strip_prefix("Create Markdown file ")
            .filter(|_| context.selection.is_none())
        {
            if context.mode == Mode::Ask || context.creation_folder.is_none() {
                return Box::new(
                    [Event::Text(EDIT_MODE_GUIDANCE.into()), Event::Complete].into_iter(),
                );
            }
            return Box::new([
                Event::Text("The offline provider proposed a new Markdown file.".into()),
                Event::Create(creation::Candidate {
                    path: path.into(),
                    text: "Morning finds a quiet sky.\nSmall birds send the sunlight by.\nWe carry spring wherever we go.\n".into(),
                }),
            ].into_iter());
        }
        let reference_count = context
            .files
            .iter()
            .filter(|file| !file.text.is_empty())
            .count();
        let Some(selection) = context.selection.filter(|_| context.mode == Mode::Edit) else {
            let answer = if let Some(document) = context.selection {
                format!(
                    "The approved passage contains {} words. I received {reference_count} text references.",
                    document.text.split_whitespace().count()
                )
            } else {
                format!("I received {reference_count} text references.")
            };
            return Box::new([Event::Text(answer), Event::Complete].into_iter());
        };
        let replacement = match selection.text.as_str() {
            "Keep the first release on the current schedule."
            | "Review the first release schedule after the pilot."
                if context
                    .files
                    .iter()
                    .any(|file| file.text.contains("The pilot date moves to 14 December.")) =>
            {
                "Plan for the pilot on 14 December.".into()
            }
            "Keep the first release on the current schedule." => {
                "Review the first release schedule after the pilot.".into()
            }
            selection if context.prompt.to_ascii_lowercase().contains("uppercase") => {
                selection.to_uppercase()
            }
            selection => format!("Revised for the pilot: {selection}"),
        };
        let events = [
            Event::Text("The offline provider prepared a revision for your selection. ".into()),
            Event::Text(format!(
                "Received {reference_count} nonempty text references. "
            )),
            Event::Text("Checking the edit against the saved document.".into()),
            Event::Candidate(SourceEdit {
                from: selection.from,
                to: selection.to,
                expected: selection.text.clone(),
                replacement,
            }),
        ];
        Box::new(events.into_iter())
    }
}

struct Running {
    discussion: Option<document_review::discussion::Context>,
    // Only the live turn keeps its document references usable.
    _document_access: Option<Arc<()>>,
    selection: Option<Captured>,
    creation_folder: Option<creation::Folder>,
    pdf_source: Option<SourceReference>,
    pdf_image: Option<PdfReviewImage>,
    mode: Mode,
    message: Message,
    research: Option<std::sync::Arc<std::sync::Mutex<crate::workspace::research::Grant>>>,
    native: Option<native::Turn>,
    stream: Box<dyn Iterator<Item = Event> + Send>,
    held: Option<Event>,
    cursor: Option<cursor::Control>,
    worker: Option<Worker>,
    session_account: String,
    session_generation: Option<u64>,
    cursor_place: Option<cursor::Place>,
    codex_state: Option<PathBuf>,
    session_lease: Option<crate::workspace::context::history::TurnLease>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Staged {
    Edit {
        path: String,
        proposal: Proposal,
        #[serde(skip_serializing_if = "Option::is_none")]
        fixture_chat: Option<u32>,
    },
    Create {
        id: String,
        path: String,
        text: String,
    },
    Group {
        group: changesets::Group,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Update {
    Waiting,
    Delta {
        #[serde(skip_serializing_if = "Option::is_none")]
        activity: Option<String>,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<TokenUsage>,
    },
    Done {
        message: Message,
        staged: Option<Staged>,
    },
    Failed {
        message: Message,
        error: String,
    },
    Revoked,
}

#[derive(Default)]
pub struct Conversation {
    transfer_offer: Option<transfer::Offer>,
    // Exercise the same path with an offline recording adapter.
    #[cfg(test)]
    test_document_retrieval: bool,
    phase: Phase,
    #[cfg(target_os = "linux")]
    workspace_reviews: HashMap<String, codex::pilot::ReviewGuard>,
    creation: Option<creation::Pending>,
    changeset: Option<changesets::Group>,
    receipt: Option<creation::Receipt>,
    grant: Option<std::sync::Arc<std::sync::Mutex<crate::workspace::research::Grant>>>,
    pdf_reviews: HashMap<String, StagedPdfReview>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    AwaitingApproval(Prepared),
    Streaming(Box<Running>),
}

/// Clear, Delete, or rollback for one Cursor generation. The tombstone is
/// durable before the worker is cancelled. The turn lease stays with the
/// drain until `finish` has seen the worker exit.
pub struct CursorDrain {
    stop: ProviderStop,
    place: cursor::Place,
}

struct ProviderStop {
    message: Option<Message>,
    cursor: Option<cursor::Control>,
    worker: Option<Worker>,
    lease: Option<crate::workspace::context::history::TurnLease>,
    native: Option<native::Turn>,
    cursor_place: Option<cursor::Place>,
    codex_state: Option<PathBuf>,
}

impl ProviderStop {
    fn empty() -> Self {
        Self {
            message: None,
            cursor: None,
            worker: None,
            lease: None,
            native: None,
            cursor_place: None,
            codex_state: None,
        }
    }

    fn wait(mut self) {
        self.drain();
    }

    fn drain(&mut self) {
        if let Some(cursor) = self.cursor.take() {
            cursor.cancel_and_wait();
        }
        if let Some(worker) = self.worker.take() {
            worker.wait();
        }
        if let Some(place) = self.cursor_place.take() {
            let _ = cursor::retire_cancelled(&place);
        }
        if let Some(path) = self.codex_state.take() {
            let _ = session_state::remove(&path);
        }
        drop(self.lease.take());
    }
}

impl Drop for ProviderStop {
    fn drop(&mut self) {
        self.drain();
    }
}

impl CursorDrain {
    pub fn start(
        conversation: Option<&mut Conversation>,
        place: cursor::Place,
    ) -> io::Result<Self> {
        cursor::tombstone(&place)?;
        let stop = conversation
            .map(Conversation::detach_provider)
            .unwrap_or_else(ProviderStop::empty);
        Ok(Self { stop, place })
    }

    pub fn finish(self) -> io::Result<()> {
        self.stop.wait();
        cursor::remove_chat_bindings_through(&self.place)
    }
}

pub enum CancelStart {
    Ready(Option<Message>),
    Draining(TurnDrain),
}

pub struct TurnDrain {
    message: Option<Message>,
    cursor: Option<cursor::Control>,
    worker: Option<Worker>,
    lease: Option<crate::workspace::context::history::TurnLease>,
    native: Option<native::Turn>,
    cursor_place: Option<cursor::Place>,
    codex_state: Option<PathBuf>,
}

impl TurnDrain {
    pub fn finish(mut self, history: &HistoryStore) -> io::Result<Option<Message>> {
        // Mark the native session before waiting so a provider thread that
        // releases during the wait cannot keep the cancelled prompt resumable.
        if let Some(turn) = self.native.as_ref() {
            let _ = native::abandon_cancelled(turn);
        }
        if let Some(cursor) = self.cursor.take() {
            cursor.cancel_and_wait();
        }
        if let Some(worker) = self.worker.take() {
            worker.wait();
        }
        // Retire the Cursor session file before the ledger write. A ledger
        // failure must not leave `--resume` pointed at the cancelled prompt.
        let cursor_session = self.cursor_place.is_some();
        if let Some(place) = self.cursor_place.clone() {
            cursor::retire_cancelled(&place)?;
            self.cursor_place = None;
        }
        let mut message = self
            .message
            .take()
            .ok_or_else(|| io::Error::other("Finish or cancel the active turn first."))?;
        message.outcome = Outcome::Cancelled;
        message.shareable = false;
        // A provider may already have incorporated the cancelled prompt.
        // Retire that generation instead of resuming a session that hides it
        // or replaying the prompt into a later turn.
        let uncertain = self.native.is_some() || cursor_session || self.codex_state.is_some();
        if let Some(path) = self.codex_state.take() {
            session_state::remove(&path)?;
        }
        let saved = history.finish_turn(&message, uncertain)?;
        drop(self.lease.take());
        Ok(saved.then_some(message))
    }
}

impl Drop for TurnDrain {
    fn drop(&mut self) {
        if let Some(turn) = self.native.take() {
            let _ = native::abandon_cancelled(&turn);
        }
        if let Some(cursor) = self.cursor.take() {
            cursor.cancel_and_wait();
        }
        if let Some(worker) = self.worker.take() {
            worker.wait();
        }
        if let Some(place) = self.cursor_place.take() {
            let _ = cursor::retire_for_cleanup(&place);
        }
        if let Some(path) = self.codex_state.take() {
            let _ = session_state::remove(&path);
        }
        drop(self.lease.take());
    }
}

fn cursor_place(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    generation: u64,
) -> cursor::Place {
    cursor::Place {
        root: history.directory().to_owned(),
        workspace: workspace.record.id,
        chat: history.chat_id(),
        generation,
    }
}

// Match provider failure diagnostics only, never prompts or successful answers.
fn context_limit_diagnostic(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    [
        "context_length_exceeded",
        "context_window_exceeded",
        "context length exceeded",
        "exceeds the context limit",
        "contextwindowexceeded",
        "context window exceeded",
        "exceeds the context window",
        "exceeds the model's context window",
        "maximum context length",
        "prompt is too long",
        "prompt too long",
    ]
    .iter()
    .any(|marker| detail.contains(marker))
}

fn context_limit_error(provider: &str) -> io::Error {
    io::Error::other(format!(
        "{provider} reached its context limit. Start a new chat or attach a shorter passage."
    ))
}

impl Conversation {
    pub fn send_workspace_turn(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        mut request: Request,
        history: &HistoryStore,
        accounts: &codex::auth::AccountStore,
        cursor_accounts: &cursor::auth::AccountStore,
    ) -> io::Result<Message> {
        if matches!(self.phase, Phase::Streaming(_)) {
            return Err(io::Error::other("Finish or cancel the active turn first."));
        }
        if request.provider == Provider::Codex && native::fixture_switch() {
            return Err(io::Error::other(
                "Use the native fixture controls for this synthetic chat.",
            ));
        }
        let provider = request.provider;
        if provider == Provider::Opencode {
            #[cfg(not(target_os = "linux"))]
            return Err(io::Error::other("OpenCode currently requires Linux."));
            #[cfg(target_os = "linux")]
            acp::validate_model(request.settings.model.as_deref())?;
        }
        let bound = (provider == Provider::Codex)
            .then(|| accounts.bind_turn())
            .transpose()?;
        let alternate_subject = if provider == Provider::Opencode {
            #[cfg(target_os = "linux")]
            {
                Some(acp::subject()?)
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        } else if provider == Provider::Cursor {
            cursor::verified_account(cursor_accounts)?
        } else {
            None
        };
        request.configure_workspace();
        let prepared = self.prepare_in_chat_with_policy(
            workspace,
            private,
            request,
            history,
            Some(cursor_accounts),
            true,
            bound
                .as_ref()
                .map(|(_, subject)| subject.as_str())
                .or(alternate_subject.as_deref()),
        )?;
        self.approve_with_fixture_access(
            &prepared.id,
            workspace,
            private,
            history,
            bound.as_ref().map(|(accounts, _)| accounts),
            Some(cursor_accounts),
            None,
        )
    }

    pub fn prepare(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        request: Request,
    ) -> io::Result<Prepared> {
        if request.provider == Provider::Cursor {
            return Err(io::Error::other("Prepare Cursor context in a saved chat."));
        }
        self.prepare_with_history(workspace, private, request, None, false)
    }

    pub fn prepare_in_chat(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        request: Request,
        history: &HistoryStore,
    ) -> io::Result<Prepared> {
        self.prepare_in_chat_with_cursor(workspace, private, request, history, None)
    }

    pub fn prepare_in_chat_with_cursor(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        request: Request,
        history: &HistoryStore,
        cursor_accounts: Option<&cursor::auth::AccountStore>,
    ) -> io::Result<Prepared> {
        self.prepare_in_chat_with_policy(
            workspace,
            private,
            request,
            history,
            cursor_accounts,
            false,
            None,
        )
    }

    fn prepare_in_chat_with_policy(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        mut request: Request,
        history: &HistoryStore,
        cursor_accounts: Option<&cursor::auth::AccountStore>,
        workspace_access: bool,
        account: Option<&str>,
    ) -> io::Result<Prepared> {
        if request.provider == Provider::Opencode && (!workspace_access || account.is_none()) {
            return Err(io::Error::other("OpenCode requires a workspace chat."));
        }
        recover_review_decisions(workspace, history)?;
        if history.rollback_blocked()? {
            return Err(io::Error::other("Provider sessions are being rolled back."));
        }
        history.reconcile_interrupted()?;
        let identity = provider::Instance::new(request.provider, account);
        let model = identity.model(&request.settings);
        model.validate(&request.settings)?;
        let discussion = if request.review.is_empty() {
            None
        } else {
            if !workspace_access {
                return Err(io::Error::other(
                    "Discuss findings in the original workspace chat.",
                ));
            }
            Some(document_review::discussion::prepare(
                &mut request,
                account,
                workspace,
                private,
                history,
            )?)
        };
        let route = identity.route(workspace_access);
        let filesystem = request.settings.workspace_tools;
        let codex_session_account = if filesystem {
            None
        } else {
            route.codex_binding()
        };
        let cursor_disabled = route.cursor_fallback();
        let (mut generation, mut followup) = if filesystem {
            history.provider_filesystem_followup(request.provider, account)?
        } else if workspace_access {
            history.scoped_followup(route)?
        } else {
            history.followup()?
        };
        let cursor = if request.provider == Provider::Cursor {
            let store = cursor_accounts
                .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
            let mut approval = cursor::Approval::prepare_for_route(
                cursor_place(workspace, history, generation),
                store,
                !filesystem,
            )?;
            if workspace_access && approval.verified_subject() != account {
                return Err(io::Error::other(
                    "The Cursor account changed. Send the message again.",
                ));
            }

            if filesystem || cursor_disabled {
                approval = approval.without_persistence();
            } else {
                if cursor::cancellation_pending(approval.place()) {
                    history.release_cancelled_session(Provider::Cursor, approval.account())?;
                }
                let resume = history.session_resume(Provider::Cursor, approval.account())?;
                if resume == SessionResume::Retired {
                    generation =
                        history.advance_retired_generation(Provider::Cursor, approval.account())?;
                    if !workspace_access {
                        followup = history.followup()?.1;
                    }
                    approval = cursor::Approval::prepare(
                        cursor_place(workspace, history, generation),
                        store,
                    )?;
                    if history.session_resume(Provider::Cursor, approval.account())?
                        != SessionResume::Continue
                        || cursor::cancellation_pending(approval.place())
                    {
                        approval.suppress_resume();
                    }
                } else if resume != SessionResume::Continue
                    || cursor::cancellation_pending(approval.place())
                {
                    approval.suppress_resume();
                }
            }
            if approval.route() == cursor::Route::Resume {
                followup.clear();
            }
            Some(approval)
        } else {
            None
        };
        let mut prepared = self.prepare_with_history(
            workspace,
            private,
            request,
            Some((generation, followup)),
            workspace_access,
        )?;
        if prepared.document_count != 0
            && let Some(account) = codex_session_account.as_deref()
            && let Err(error) = history
                .session_resume(Provider::Codex, account)
                .and_then(|route| {
                    if route == SessionResume::Continue {
                        session_state::require_document_tool(
                            history.directory(),
                            workspace.record.id,
                            history.chat_id(),
                            generation,
                        )?;
                    }
                    Ok(())
                })
        {
            self.clear_turn();
            return Err(error);
        }
        if let Some((context, file)) = discussion {
            prepared
                .inline_revisions
                .push((context.path.clone(), context.revision.clone()));
            prepared.files.push(file);
            prepared.followup.clear();
            prepared.stored_prompt.push_str(" [Saved review]");
            if context.targets.len() > 1 {
                prepared.prompt.push_str(&format!("\nFor these {} amendments, encode the replacement field as a JSON array of strings serialized into one string. Supply exactly one new clause per finding.finding.quote in review.json selected order, including the first selection. No surrounding text.",context.targets.len()));
            }
            prepared.discussion = Some(context);
        }
        prepared.codex_session_account = codex_session_account;
        if filesystem {
            prepared.workspace_account = account.map(str::to_owned);
        }
        if prepared.provider == Provider::Opencode {
            prepared.opencode_subject = account.map(str::to_owned);
        }
        self.phase = Phase::AwaitingApproval(prepared.clone());
        if let Some(approval) = cursor {
            prepared.cursor_route = Some(approval.route());
            if approval.route() == cursor::Route::Fresh && !prepared.followup.is_empty() {
                prepared.continuity = Some("new_session".into());
            }
            prepared.cursor_approval = Some(approval);
            self.phase = Phase::AwaitingApproval(prepared.clone());
        }
        if prepared.provider == Provider::Codex && native::fixture_switch() {
            if prepared.selection.is_some() {
                prepared.fixture_access = native::access_status(workspace, history);
            }
            prepared.followup.clear();
            self.phase = Phase::AwaitingApproval(prepared.clone());
        }
        Ok(prepared)
    }

    fn prepare_with_history(
        &mut self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        request: Request,
        history: Option<(u64, Vec<FollowUp>)>,
        workspace_access: bool,
    ) -> io::Result<Prepared> {
        if matches!(self.phase, Phase::Streaming(_)) {
            return Err(io::Error::other("Finish or cancel the active turn first."));
        }
        self.phase = Phase::Idle;
        if !request.review.is_empty() {
            return Err(io::Error::other("Review context requires a saved chat."));
        }
        provider::Instance::new(request.provider, None)
            .model(&request.settings)
            .validate(&request.settings)?;
        if (request.prompt.trim().is_empty() && request.inline.is_empty())
            || request.prompt.len() > PROMPT_BYTES
            || request.prompt.contains('\0')
        {
            return Err(io::Error::other("Enter a message of up to 2 KiB."));
        }
        let active_base = request
            .inline
            .iter()
            .find_map(|attachment| match attachment {
                InlineAttachment::ActiveDocument { base, .. } => Some(base.clone()),
                _ => None,
            });
        if active_base.is_some()
            && (request.mode != Mode::Ask
                || request.prompt.trim().is_empty()
                || request.inline.len() != 1
                || !request.mentions.is_empty()
                || request.selection.is_some()
                || request.pdf_correction.is_some())
        {
            return Err(io::Error::other(
                "Use the active document alone with an Ask question.",
            ));
        }
        let inline_selections = request
            .inline
            .iter()
            .filter(|item| matches!(item, InlineAttachment::Selection { .. }))
            .count();
        if inline_selections > INLINE_SELECTIONS {
            return Err(io::Error::other(
                "Use at most eight selected passages per message.",
            ));
        }
        let mut reader = ContextReader::new(private);
        let (selection, pdf_source) = if let Some(pdf_request) = request.pdf_correction {
            #[cfg(not(target_os = "linux"))]
            {
                let _ = pdf_request;
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Reviewed PDF page correction is currently enabled on Omarchy (Linux) only.",
                ));
            }
            #[cfg(target_os = "linux")]
            {
                if request.provider != Provider::Codex {
                    return Err(io::Error::other(
                        "Reviewed PDF page correction is available only with Codex.",
                    ));
                }
                if request.mode != Mode::Edit {
                    return Err(io::Error::other(
                        "Reviewed PDF page correction requires Edit mode.",
                    ));
                }
                if request.selection.is_some()
                    || request.folder.is_some()
                    || !request.mentions.is_empty()
                    || !request.inline.is_empty()
                    || request.research.is_some()
                {
                    return Err(io::Error::other(
                        "Reviewed PDF page correction targets one saved PDF derivative page without extra attachments or workspace search.",
                    ));
                }
                let resolved = crate::pdf::resolve_pdf_page(
                    workspace,
                    private,
                    &pdf_request.path,
                    Some(&pdf_request.base),
                    pdf_request.page,
                )?;
                if resolved.reference.source_path != pdf_request.source_path
                    || resolved.reference.source_sha256 != pdf_request.source_sha256
                {
                    return Err(io::Error::other(
                        "The preserved PDF changed since the page preview. Reopen the preview before sending.",
                    ));
                }
                let body = resolved.body_text;
                if body.len() > DOCUMENT_BYTES {
                    return Err(io::Error::other(
                        "The selected PDF page body exceeds the 48 KiB single-page edit limit.",
                    ));
                }
                let crlf = resolved.crlf;
                let from = resolved.reference.body_from;
                let to = resolved.reference.body_to;
                let base = resolved.base_revision;
                (
                    Some(Captured {
                        path: pdf_request.path,
                        base,
                        from,
                        to,
                        text: body,
                        whole: false,
                        crlf,
                    }),
                    Some(resolved.reference),
                )
            }
        } else {
            (
                request
                    .selection
                    .map(|selection| {
                        capture(
                            workspace,
                            &mut reader,
                            selection,
                            request.mode,
                            request.settings.workspace_tools,
                        )
                    })
                    .transpose()?,
                None,
            )
        };
        let mut mentions = request.mentions;
        let mut inline_revisions = Vec::new();
        let (prompt, stored_prompt) = expand_prompt(
            workspace,
            private,
            &request.prompt,
            request.inline,
            &mut inline_revisions,
            &mut mentions,
        )?;
        let finding = request
            .research
            .as_ref()
            .is_some_and(|choice| choice.find_target);
        if finding && request.mode != Mode::Edit {
            return Err(io::Error::other(
                "Finding a saved file is available in Edit mode.",
            ));
        }
        if finding && (selection.is_some() || (request.folder.is_some() && !workspace_access)) {
            return Err(io::Error::other(
                "Choose an existing file, a new file, or research that finds one file.",
            ));
        }
        if request.mode == Mode::Edit && selection.is_some() && request.folder.is_some() {
            return Err(io::Error::other(
                "Choose either an existing file or a folder for a new file.",
            ));
        }
        let creation_folder = if request.mode == Mode::Edit
            && selection.is_none()
            && (!finding || workspace_access)
        {
            creation::Folder::for_request(workspace, request.folder.as_deref())
        } else {
            None
        };
        if request.mode == Mode::Edit
            && selection.is_none()
            && creation_folder.is_none()
            && !finding
        {
            return Err(io::Error::other(
                "Open a workspace folder to request a change.",
            ));
        }
        let mut grant = request
            .research
            .as_ref()
            .map(|choice| {
                let mut grant = crate::workspace::research::Grant::prepare(
                    workspace,
                    private,
                    &choice.scope,
                    choice.folder.as_deref(),
                    choice.find_target,
                )?;
                grant.explicit_capture = workspace_access;
                Ok::<_, io::Error>(grant)
            })
            .transpose()?;
        let supports_documents = matches!(
            request.provider,
            Provider::Codex | Provider::Cursor | Provider::Opencode
        );
        #[cfg(test)]
        let supports_documents = supports_documents || self.test_document_retrieval;
        reader.allow_text_references = supports_documents && workspace_access && grant.is_some();
        if active_base.is_some() && !reader.allow_text_references {
            return Err(io::Error::other(
                "Active documents require a workspace Ask provider.",
            ));
        }
        // Normal turns pass folder routes for research instead of collecting their children.
        let mut folders = Vec::new();
        for mention in mentions
            .iter()
            .filter(|mention| !mention.directory)
            .chain(mentions.iter().filter(|mention| mention.directory))
        {
            let (index, root, relative) = workspace.route(&mention.path)?;
            if workspace_access && mention.directory {
                reader.check_folder(root, relative)?;
                folders.push(FolderReference {
                    path: mention.path.clone(),
                    label: workspace.reference_label(&mention.path)?,
                });
            } else {
                reader.mention(
                    root,
                    index,
                    relative,
                    mention.directory,
                    active_base.as_deref(),
                )?;
            }
        }
        let document_count = reader.references.len();
        if let Some(grant) = &mut grant {
            for source in reader.references {
                grant.bind_document(workspace, source)?;
            }
        }
        let grant = grant.map(|grant| std::sync::Arc::new(std::sync::Mutex::new(grant)));
        for file in &mut reader.files {
            file.label = Some(workspace.reference_label(&file.path)?);
        }
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let serial = TURN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let (history_revision, followup) = history.map_or_else(
            || (None, Vec::new()),
            |(revision, turns)| {
                (
                    Some(revision),
                    if pdf_source.is_some() {
                        Vec::new()
                    } else {
                        turns
                    },
                )
            },
        );
        let filesystem = request.settings.workspace_tools;
        let prefix = if filesystem { "ws-" } else { "" };
        let prepared = Prepared {
            provider: request.provider,
            mode: request.mode,
            settings: request.settings,
            id: format!("{prefix}{}-{time}-{serial}", std::process::id()),
            prompt,
            stored_prompt,
            discussion:None,
            history_revision,
            followup,
            continuity: None,
            cursor_route: None,
            cursor_approval: None,
            codex_session_account: None,
            workspace_account:None,
            opencode_subject:None,
            selection,
            files: reader.files,
            document_count,
            explicit_documents: workspace_access
                && !filesystem
                && (request.provider == Provider::Codex
                    || (request.provider == Provider::Cursor
                        && (request.mode == Mode::Ask || creation_folder.is_some())
                        && cursor::inline_enabled()))
                && active_base.is_none(),
            creation_folder,
            folders,
            transfer: false,
            inline_revisions,
            fixture_access: None,
            pdf_source,
            limited: reader.limited,
            research: grant.as_ref().map(|grant| {
                let grant = grant.lock().expect("research grant");
                let summary = match request.provider {
                    Provider::Codex => grant.summary("OpenAI using your ChatGPT plan"),
                    Provider::Cursor if filesystem => format!(
                        "Cursor can search and read eligible saved Markdown and text in a private copy of {}. Changes require review in Offish. Destination: Cursor using your Cursor account.",
                        grant.label
                    ),
                    Provider::Cursor => {
                        let choice = if grant.find_target {
                            " Cursor may choose one saved Markdown file inside this scope."
                        } else {
                            ""
                        };
                        format!(
                            "Cursor may receive explicitly attached files and excerpts it chooses from {} for this turn.{choice} Destination: Cursor using your Cursor account.",
                            grant.label
                        )
                    }
                    Provider::Opencode => grant.summary("OpenCode Zen"),
                    Provider::Offline => format!(
                        "The offline test provider does not search the workspace or receive excerpts. Scope: {}.",
                        grant.label
                    ),
                };
                ResearchView {
                    summary,
                    find_target: grant.find_target,
                }
            }),
        };
        self.grant = grant;
        self.creation = None;
        self.changeset = None;
        self.phase = Phase::AwaitingApproval(prepared.clone());
        Ok(prepared)
    }

    pub fn approve(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
    ) -> io::Result<Message> {
        self.approve_with_account(id, workspace, private, history, None)
    }

    pub fn approve_with_account(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
        accounts: Option<&codex::auth::AccountStore>,
    ) -> io::Result<Message> {
        self.approve_with_fixture_access(id, workspace, private, history, accounts, None, None)
    }

    pub fn approve_with_fixture_access(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
        accounts: Option<&codex::auth::AccountStore>,
        cursor_accounts: Option<&cursor::auth::AccountStore>,
        access: Option<FixtureAccess>,
    ) -> io::Result<Message> {
        let Phase::AwaitingApproval(prepared) = &self.phase else {
            return Err(io::Error::other("The context approval has expired."));
        };
        if prepared.id != id {
            return Err(io::Error::other("The context approval has expired."));
        }
        match prepared.provider {
            Provider::Offline if access.is_none() => {
                self.approve_with(id, workspace, private, history, &Fixture)
            }
            Provider::Offline => Err(io::Error::other("Fixture access requires Codex.")),
            Provider::Opencode => {
                #[cfg(target_os = "linux")]
                {
                    if access.is_some() || native::fixture_switch() {
                        return Err(io::Error::other("OpenCode is unavailable in fixture mode."));
                    }
                    let subject = prepared
                        .opencode_subject
                        .as_deref()
                        .ok_or_else(|| io::Error::other("Sign in to OpenCode first."))?;
                    let adapter = acp::OpenCode::live(subject);
                    self.approve_with(id, workspace, private, history, &adapter)
                }
                #[cfg(not(target_os = "linux"))]
                Err(io::Error::other("OpenCode requires Linux."))
            }
            Provider::Codex => {
                let store =
                    accounts.ok_or_else(|| io::Error::other("ChatGPT sign-in is unavailable."))?;
                self.approve_with_access(
                    id,
                    workspace,
                    private,
                    history,
                    &codex::Codex(store.clone()),
                    access,
                )
            }
            Provider::Cursor => {
                let store = cursor_accounts
                    .ok_or_else(|| io::Error::other("Cursor sign-in is unavailable."))?;
                let approved = prepared
                    .cursor_approval
                    .as_ref()
                    .ok_or_else(|| io::Error::other("Review the Cursor session before sending."))?;
                let validation = history.generation().and_then(|generation| {
                    let place = cursor_place(workspace, history, generation);
                    let resume = history.session_resume(Provider::Cursor, approved.account())?
                        == SessionResume::Continue
                        && !cursor::cancellation_pending(&place);
                    approved.revalidate(place, store, resume)
                });
                if let Err(error) = validation {
                    self.clear_turn();
                    return Err(error);
                }
                self.approve_with_access(
                    id,
                    workspace,
                    private,
                    history,
                    &cursor::Cursor::new(store.clone()),
                    access,
                )
            }
        }
    }

    fn approve_with(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
        adapter: &dyn Adapter,
    ) -> io::Result<Message> {
        self.approve_with_access(id, workspace, private, history, adapter, None)
    }

    fn approve_with_access(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
        adapter: &dyn Adapter,
        access: Option<FixtureAccess>,
    ) -> io::Result<Message> {
        if !matches!(&self.phase, Phase::AwaitingApproval(prepared) if prepared.id == id) {
            return Err(io::Error::other("The context approval has expired."));
        }
        let Phase::AwaitingApproval(prepared) = std::mem::take(&mut self.phase) else {
            unreachable!()
        };
        let mut pdf_page_turn = None;
        let mut document_access = None;
        let mut inline_documents = Vec::new();
        if let Err(error) = (|| {
            if let Some(pdf_source) = &prepared.pdf_source {
                let selection = prepared
                    .selection
                    .as_ref()
                    .ok_or_else(|| io::Error::other("The PDF page selection is missing."))?;
                let resolved = crate::pdf::resolve_pdf_page(
                    workspace,
                    private,
                    &selection.path,
                    Some(&selection.base),
                    pdf_source.page,
                )?;
                if resolved.reference != *pdf_source {
                    return Err(io::Error::other(
                        "The preserved PDF source or page boundaries changed before sending. Try again.",
                    ));
                }
                pdf_page_turn = Some(PdfPageTurn {
                    source_label: resolved.reference.source_label,
                    page: resolved.reference.page,
                    page_count: resolved.report_page_count,
                    warning: resolved.page_warning,
                    #[cfg(target_os = "linux")]
                    pdf_bytes: resolved.pdf_bytes,
                });
            } else if let Some(selection) = &prepared.selection {
                selection.current_source(workspace, private)?;
            }
            let mut reader = ContextReader::new(private);
            for (path, revision) in &prepared.inline_revisions {
                let (_, root, relative) = workspace.route(path)?;
                checked_source(&mut reader, root, relative, Some(revision))?;
            }
            if let Some(grant) = &self.grant {
                let mut grant = grant
                    .lock()
                    .map_err(|_| io::Error::other("The research grant has expired."))?;
                grant.revalidate(workspace)?;
                if !grant.documents.is_empty() {
                    document_access = Some(grant.activate_documents());
                }
                let mut inline_room = match prepared.provider {
                    Provider::Cursor
                        if !prepared.settings.workspace_tools
                            && prepared.cursor_route != Some(cursor::Route::Resume) =>
                    {
                        cursor::PROMPT_LIMIT
                    }
                    Provider::Codex if !prepared.settings.workspace_tools => {
                        codex::MAX_ATTACHMENT_BYTES
                    }
                    _ => 0,
                };
                for reference in &grant.documents {
                    let source = &reference.source;
                    let (_, root, relative) = workspace.route(&source.path)?;
                    let saved = reader.reference_document(root, relative)?;
                    let text = saved
                        .text
                        .ok_or_else(|| io::Error::other("Choose a saved UTF-8 text document."))?;
                    if saved.revision != source.revision || text.len() as u64 != source.bytes {
                        return Err(io::Error::other(
                            "The document changed. Prepare the context again.",
                        ));
                    }
                    if prepared.explicit_documents
                        && !prepared.transfer
                        && text.len() <= inline_room
                    {
                        inline_room -= text.len();
                        inline_documents.push((reference.id.clone(), text));
                    }
                }
            }
            Ok(())
        })() {
            self.grant = None;
            return Err(error);
        }
        let native = if prepared.pdf_source.is_some() {
            None
        } else {
            native::begin(
                workspace,
                history,
                prepared.provider,
                prepared.mode,
                self.grant.is_some(),
                prepared.history_revision.is_some(),
                &prepared.id,
                prepared.selection.as_ref(),
                !prepared.files.is_empty()
                    || prepared.document_count != 0
                    || !prepared.inline_revisions.is_empty()
                    || prepared.creation_folder.is_some(),
                access,
            )?
        };
        let message = Message {
            usage: None,
            provider: prepared.provider,
            id: prepared.id,
            prompt: prepared.stored_prompt,
            answer: String::new(),
            references: prepared.files.len() + prepared.document_count,
            shareable: native.is_none()
                && (!prepared.settings.workspace_tools || prepared.workspace_account.is_some())
                && prepared.codex_session_account.is_none()
                && prepared.pdf_source.is_none(),
            outcome: Outcome::Interrupted,
            sources: Vec::new(),
        };
        let session_account = prepared
            .cursor_approval
            .as_ref()
            .map(cursor::Approval::account)
            .or(prepared.codex_session_account.as_deref())
            .or(prepared.workspace_account.as_deref())
            .unwrap_or("")
            .to_owned();
        let dispatch = if prepared.pdf_source.is_some() || prepared.settings.workspace_tools {
            history.dispatch_ephemeral_turn(
                prepared.provider,
                &session_account,
                &message.id,
                prepared.history_revision,
            )
        } else if prepared.transfer {
            history.dispatch_transfer(
                prepared.provider,
                &session_account,
                &message.id,
                prepared.history_revision,
            )
        } else {
            history.dispatch_turn(
                prepared.provider,
                &session_account,
                &message.id,
                prepared.history_revision,
            )
        };
        let session_lease = match dispatch {
            Ok(lease) => lease,
            Err(error) => {
                if let Some(turn) = &native {
                    let _ = native::release(turn, None);
                }
                self.grant = None;
                return Err(error);
            }
        };
        if let Some(context) = &prepared.discussion {
            context.revalidate(history)?;
        }
        if !prepared.settings.workspace_tools
            && let Some(approval) = &prepared.cursor_approval
            && let Some(generation) = prepared.history_revision
        {
            let handle = history.dispatched_session_handle(
                Provider::Cursor,
                &session_account,
                &message.id,
                generation,
            )?;
            if !approval.matches_handle(handle.as_deref()) {
                return Err(io::Error::other(
                    "The saved Cursor session does not match this chat. Send again to start fresh.",
                ));
            }
        }
        // A competing process may have established a binding since preparation.
        // Confirm the actual resume target under the turn lease before sending.
        if prepared.document_count != 0
            && let Some(account) = prepared.codex_session_account.as_deref()
            && let Some(generation) = prepared.history_revision
            && history
                .dispatched_session_handle(Provider::Codex, account, &message.id, generation)?
                .is_some()
        {
            session_state::require_document_tool(
                history.directory(),
                workspace.record.id,
                history.chat_id(),
                generation,
            )?;
        }
        if let Err(error) = history.append(message.clone(), prepared.history_revision) {
            drop(session_lease);
            if let Some(turn) = &native {
                let _ = native::release(turn, None);
            }
            self.grant = None;
            return Err(error);
        }
        let mut research_followup = Vec::new();
        let codex_session = if prepared.pdf_source.is_some() || prepared.settings.workspace_tools {
            None
        } else if let Some(account) = prepared.codex_session_account.as_deref() {
            let generation = prepared
                .history_revision
                .ok_or_else(|| io::Error::other("Codex sessions require a saved chat."))?;
            let handle = history.dispatched_session_handle(
                Provider::Codex,
                account,
                &message.id,
                generation,
            )?;
            if handle.is_some()
                && prepared.mode == Mode::Ask
                && codex::is_workspace_recheck(&prepared.prompt)
            {
                research_followup = history.recent_codex_research_prompts(generation)?;
            }
            let state_dir = session_state::prepare(
                history.directory(),
                workspace.record.id,
                history.chat_id(),
                generation,
                handle.is_some(),
            )?;
            Some(codex::ProductionSession { state_dir, handle })
        } else {
            session_state::clear(history.directory(), workspace.record.id, history.chat_id())?;
            None
        };
        let codex_state = codex_session
            .as_ref()
            .map(|session| session.state_dir.clone());
        let decisions = history.working_decisions()?;
        let working = if prepared.pdf_source.is_some()
            || (decisions.is_empty() && prepared.selection.is_none())
        {
            None
        } else {
            Some(WorkingNote {
                revision: prepared
                    .selection
                    .as_ref()
                    .map(|selection| selection.base.clone()),
                decisions: decisions
                    .into_iter()
                    .map(|(id, revision, state, hunks)| ReviewDecision {
                        id,
                        revision,
                        state,
                        hunks,
                    })
                    .collect(),
            })
        };
        let cursor_place = prepared
            .cursor_approval
            .as_ref()
            .filter(|approval| approval.persisting())
            .map(|approval| approval.place().clone());
        let (codex_documents, cursor_documents) = if prepared.provider == Provider::Cursor {
            (Vec::new(), inline_documents)
        } else {
            (inline_documents, Vec::new())
        };
        let stream = adapter.start(ProviderContext {
            prompt: &prepared.prompt,
            followup: &prepared.followup,
            selection: prepared.selection.as_ref(),
            creation_folder: prepared.creation_folder.as_ref(),
            working: working.as_ref(),
            mode: prepared.mode,
            settings: &prepared.settings,
            files: &prepared.files,
            codex_documents,
            cursor_documents,
            folders: &prepared.folders,
            research: self.grant.clone(),
            native: native.clone(),
            cursor: prepared.cursor_approval,
            codex_session,
            research_followup,
            pdf_page: pdf_page_turn,
        });
        let cursor_worker = adapter.cursor_worker();
        let worker = take_published_worker();
        self.phase = Phase::Streaming(Box::new(Running {
            _document_access: document_access,
            discussion: prepared.discussion,
            selection: prepared.selection,
            creation_folder: prepared.creation_folder,
            pdf_source: prepared.pdf_source,
            pdf_image: None,
            mode: prepared.mode,
            message: message.clone(),
            research: self.grant.clone(),
            native,
            stream,
            held: None,
            cursor: cursor_worker,
            worker,
            session_account,
            session_generation: prepared.history_revision,
            cursor_place,
            codex_state,
            session_lease: Some(session_lease),
        }));
        Ok(message)
    }

    pub fn poll(
        &mut self,
        id: &str,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        history: &HistoryStore,
    ) -> io::Result<Update> {
        let Phase::Streaming(turn) = &mut self.phase else {
            return Ok(Update::Revoked);
        };
        if turn.message.id != id {
            return Ok(Update::Revoked);
        }
        if let Some(native) = &turn.native {
            if let Err(error) = native::check_access(native) {
                return self.fail(history, error.to_string());
            }
        }
        let mut preview = String::new();
        let mut usage_changed = false;
        let mut exhausted = false;
        let terminal = loop {
            let event = if let Some(event) = turn.held.take() {
                event
            } else {
                match turn.stream.next() {
                    Some(event) => event,
                    None => {
                        exhausted = true;
                        break None;
                    }
                }
            };
            match event {
                Event::Pending => break None,
                Event::Usage(usage) => {
                    if turn.message.usage != Some(usage) && usage != TokenUsage::default() {
                        turn.message.usage = Some(usage);
                        usage_changed = true;
                    }
                    continue;
                }
                Event::Bound(handle) => {
                    if turn.native.as_ref().is_some_and(|native| {
                        native
                            .handle
                            .as_ref()
                            .is_some_and(|expected| expected != &handle)
                    }) {
                        return self.fail(
                            history,
                            "The provider session did not match this chat.".into(),
                        );
                    }
                    if let Some(generation) = turn.session_generation
                        && let Err(error) = history.note_provider_handle(
                            turn.message.provider,
                            &turn.session_account,
                            generation,
                            &turn.message.id,
                            &handle,
                        )
                    {
                        return self.fail(history, error.to_string());
                    }
                    continue;
                }
                #[cfg(target_os = "linux")]
                Event::PdfPageImage {
                    bytes,
                    width,
                    height,
                } => {
                    turn.pdf_image = Some(PdfReviewImage {
                        bytes,
                        width,
                        height,
                    });
                    continue;
                }
                Event::Activity(activity) if preview.is_empty() => {
                    return Ok(Update::Delta {
                        text: String::new(),
                        usage: turn.message.usage,
                        activity: Some(activity),
                    });
                }
                Event::Text(text) => {
                    let room = 4096usize.saturating_sub(preview.len());
                    if room == 0 {
                        turn.held = Some(Event::Text(text));
                        break None;
                    }
                    if text.len() <= room {
                        preview.push_str(&text);
                    } else {
                        let mut end = room;
                        while end > 0 && !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        preview.push_str(&text[..end]);
                        turn.held = Some(Event::Text(text[end..].to_owned()));
                        break None;
                    }
                }
                Event::Answer(text) => {
                    if preview.is_empty() {
                        turn.message.answer = text;
                    } else {
                        turn.held = Some(Event::Answer(text));
                        break None;
                    }
                }
                other => {
                    if preview.is_empty() {
                        break Some(other);
                    }
                    turn.held = Some(other);
                    break None;
                }
            }
        };
        if !preview.is_empty() {
            if turn.message.answer.len().saturating_add(preview.len()) <= 4096 {
                turn.message.answer.push_str(&preview);
                return Ok(Update::Delta {
                    activity: None,
                    text: preview,
                    usage: turn.message.usage,
                });
            }
            return self.finish(history, None, false);
        }
        if terminal.is_none() && !exhausted && usage_changed {
            return Ok(Update::Delta {
                activity: None,
                text: String::new(),
                usage: turn.message.usage,
            });
        }
        if terminal.is_none() && !exhausted {
            return Ok(Update::Waiting);
        }
        let event = terminal;
        if let Some(Event::Failed(error)) = event {
            return self.fail(history, error);
        }
        let mut answered = matches!(event, Some(Event::Complete))
            && (turn.mode == Mode::Ask || turn.pdf_source.is_some());
        let approved_file = turn.selection.is_some();
        let approved_folder = turn.creation_folder.is_some();
        let pdf_source = turn.pdf_source.clone();
        let pdf_image = turn.pdf_image.clone();
        let mut staged = match event {
            #[cfg(target_os = "linux")]
            Some(Event::Workspace(result)) => {
                use codex::pilot::review::Preview;
                let pending = match codex::pilot::review::stage(workspace, private, turn, *result) {
                    Ok(value) => value,
                    Err(error) => return self.fail(history, error.to_string()),
                };
                let Some((preview, guard)) = pending else {
                    return self.finish(history, None, true);
                };
                let mut creation = None;
                let mut group = None;
                let staged = match preview {
                    Preview::Edit(path, proposal) => Staged::Edit {
                        path,
                        proposal,
                        fixture_chat: None,
                    },
                    Preview::Create(new) => {
                        let staged = Staged::Create {
                            id: new.id.clone(),
                            path: new.path.clone(),
                            text: new.text.clone(),
                        };
                        creation = Some(new);
                        staged
                    }
                    Preview::Group(files) => {
                        group = Some(files.clone());
                        Staged::Group { group: files }
                    }
                };
                let update = self.finish(history, Some(staged), false)?;
                if matches!(update, Update::Done { .. }) {
                    self.creation = creation;
                    self.changeset = group;
                    self.workspace_reviews.insert(id.to_owned(), guard);
                }
                return Ok(update);
            }
            Some(Event::Group(candidates)) if turn.mode == Mode::Edit && pdf_source.is_none() => {
                match stage_changeset(turn, candidates, workspace, private, id) {
                    Ok(group) => {
                        let update = self.finish(
                            history,
                            Some(Staged::Group {
                                group: group.clone(),
                            }),
                            false,
                        )?;
                        if matches!(update, Update::Done { .. }) {
                            self.changeset = Some(group);
                        }
                        return Ok(update);
                    }
                    Err(error) => return self.fail(history, error.to_string()),
                }
            }
            Some(Event::Candidate(edit)) if turn.mode == Mode::Edit => {
                if let Some(context) = &turn.discussion {
                    match context.stage(id, edit, workspace, private) {
                        Ok(staged) => Some(staged),
                        Err(error) => return self.fail(history, error.to_string()),
                    }
                } else if let Some(reference) = pdf_source.as_ref() {
                    let Some(selection) = turn.selection.as_ref() else {
                        return self.fail(
                            history,
                            "The provider proposed a PDF correction without an approved page."
                                .into(),
                        );
                    };
                    match selection.stage_pdf_page(id, edit, reference, workspace, private) {
                        Ok(Some(staged)) => Some(staged),
                        Ok(None) => {
                            answered = true;
                            None
                        }
                        Err(error) => return self.fail(history, error.to_string()),
                    }
                } else {
                    if turn.selection.is_none() {
                        if let Some(capture) = turn
                            .research
                            .as_ref()
                            .and_then(|grant| grant.lock().ok())
                            .and_then(|grant| grant.capture.clone())
                        {
                            turn.selection = Some(Captured {
                                path: capture.path,
                                base: capture.revision,
                                from: capture.from,
                                to: capture.to,
                                whole: true,
                                crlf: capture.crlf,
                                text: capture.text,
                            });
                        }
                    }
                    if turn.selection.is_none() {
                        return self.fail(
                            history,
                            "The provider proposed an edit without an approved document.".into(),
                        );
                    }
                    turn.selection
                        .as_ref()
                        .and_then(|selection| selection.stage(id, edit, workspace, private).ok())
                }
            }
            Some(Event::Create(_)) if turn.mode == Mode::Edit && approved_file => {
                return self.fail(
                    history,
                    "The provider proposed a new file after an existing-file approval.".into(),
                );
            }
            Some(Event::Create(candidate)) if turn.mode == Mode::Edit => {
                if !approved_folder {
                    return self.fail(
                        history,
                        "The provider proposed a new file without an approved destination.".into(),
                    );
                }
                let result = turn
                    .creation_folder
                    .as_ref()
                    .ok_or_else(|| io::Error::other("Choose a workspace folder for the new file."))
                    .and_then(|folder| {
                        let mut pending =
                            creation::Pending::stage(workspace, private, folder, id, candidate)?;
                        if let Some(grant) = &turn.research {
                            let grant = grant
                                .lock()
                                .map_err(|_| io::Error::other("The research grant has expired."))?;
                            pending.bind_sources(workspace, private, &grant)?;
                        }
                        Ok(pending)
                    });
                match result {
                    Ok(pending) => {
                        let staged = Staged::Create {
                            id: pending.id.clone(),
                            path: pending.path.clone(),
                            text: pending.text.clone(),
                        };
                        let update = self.finish(history, Some(staged), false)?;
                        if matches!(update, Update::Done { .. }) {
                            self.creation = Some(pending);
                        }
                        return Ok(update);
                    }
                    Err(error) => return self.fail(history, error.to_string()),
                }
            }
            _ => None,
        };
        if let (
            Some(native),
            Some(Staged::Edit {
                proposal,
                fixture_chat,
                ..
            }),
        ) = (&turn.native, &mut staged)
        {
            if let Err(error) = native::stage_review(native, proposal) {
                return self.fail(history, error.to_string());
            }
            *fixture_chat = Some(native.chat_id);
        }
        let record_pdf = match (&staged, &pdf_source) {
            (Some(Staged::Edit { path, proposal, .. }), Some(reference)) => Some((
                proposal.operation_id.clone(),
                StagedPdfReview {
                    path: path.clone(),
                    base_revision: proposal.base_revision.clone(),
                    reference: reference.clone(),
                    image: pdf_image,
                },
            )),
            _ => None,
        };
        let update = self.finish(history, staged, answered)?;
        if matches!(update, Update::Done { .. })
            && let Some((operation_id, review)) = record_pdf
        {
            if self.pdf_reviews.len() >= 16 {
                self.pdf_reviews.clear();
            }
            self.pdf_reviews.insert(operation_id, review);
        }
        Ok(update)
    }

    fn finish(
        &mut self,
        history: &HistoryStore,
        staged: Option<Staged>,
        answered: bool,
    ) -> io::Result<Update> {
        let Phase::Streaming(mut turn) = std::mem::take(&mut self.phase) else {
            unreachable!()
        };
        turn.message.outcome = if staged.is_some() || answered {
            Outcome::Complete
        } else {
            Outcome::Stale
        };
        if let Some(mut grant) = turn.research.as_ref().and_then(|grant| grant.lock().ok()) {
            turn.message.answer = grant.resolve_citations(&turn.message.answer);
            turn.message.sources = grant.sources.clone();
        }
        self.grant = None;
        let place = turn.cursor_place.clone();
        release_provider(&mut turn);
        let retire = (turn.codex_state.is_some() || turn.cursor_place.is_some())
            && !matches!(turn.message.outcome, Outcome::Complete);
        if let Some(place) = place {
            if retire {
                let _ = cursor::retire_cancelled(&place);
            } else {
                let _ = cursor::commit_resumable(&place);
            }
        }
        if retire && let Some(path) = turn.codex_state.take() {
            session_state::remove(&path)?;
        }
        let mut amendments = Vec::new();
        if matches!(&staged, Some(Staged::Edit { .. }))
            && let Some(context) = &turn.discussion
        {
            amendments.extend(
                context
                    .targets
                    .iter()
                    .map(|(id, target)| (id.clone(), target.base.clone())),
            );
        }
        if !history.finish_with_amendments(&turn.message, retire, &amendments)? {
            return Ok(Update::Revoked);
        }
        Ok(Update::Done {
            message: turn.message,
            staged,
        })
    }

    fn fail(&mut self, history: &HistoryStore, error: String) -> io::Result<Update> {
        let Phase::Streaming(mut turn) = std::mem::take(&mut self.phase) else {
            unreachable!()
        };
        turn.message.outcome = Outcome::Failed;
        self.grant = None;
        let resume_failed = turn.cursor_place.is_some() || turn.codex_state.is_some();
        release_provider(&mut turn);
        if let Some(place) = turn.cursor_place.take() {
            let _ = cursor::retire_cancelled(&place);
        }
        if let Some(path) = turn.codex_state.take() {
            session_state::remove(&path)?;
        }
        if !history.finish_turn(&turn.message, resume_failed)? {
            return Ok(Update::Revoked);
        }
        Ok(Update::Failed {
            message: turn.message,
            error,
        })
    }

    pub fn begin_cancel(&mut self, id: &str, history: &HistoryStore) -> io::Result<CancelStart> {
        if self
            .creation
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            self.creation = None;
        }
        if self.changeset.as_ref().is_some_and(|group| group.id == id) {
            self.changeset = None;
        }
        self.pdf_reviews.remove(id);
        if matches!(&self.phase, Phase::AwaitingApproval(prepared) if prepared.id == id) {
            self.phase = Phase::Idle;
            self.grant = None;
            return Ok(CancelStart::Ready(None));
        }
        if !matches!(&self.phase, Phase::Streaming(turn) if turn.message.id == id) {
            return Ok(CancelStart::Ready(
                history.load()?.into_iter().find(|message| message.id == id),
            ));
        }
        if let Phase::Streaming(turn) = &self.phase
            && let Some(place) = turn.cursor_place.clone()
        {
            // The ledger seal is the backstop when the marker cannot be
            // created. Either one is enough to stop a later `--resume`.
            let sealed = history.seal_cancelled_turn(Provider::Cursor, &turn.session_account);
            let marked = cursor::mark_uncertain(&place);
            if let Err(error) = sealed
                && marked.is_err()
            {
                return Err(error);
            }
        }
        if let Phase::Streaming(turn) = &self.phase
            && turn.codex_state.is_some()
        {
            history.seal_cancelled_turn(Provider::Codex, &turn.session_account)?;
        }
        let mut stop = self.detach_provider();
        let Some(message) = stop.message.take() else {
            return Ok(CancelStart::Ready(None));
        };
        Ok(CancelStart::Draining(TurnDrain {
            message: Some(message),
            cursor: stop.cursor.take(),
            worker: stop.worker.take(),
            lease: stop.lease.take(),
            native: stop.native.take(),
            cursor_place: stop.cursor_place.take(),
            codex_state: stop.codex_state.take(),
        }))
    }

    pub fn cancel(&mut self, id: &str, history: &HistoryStore) -> io::Result<Option<Message>> {
        match self.begin_cancel(id, history)? {
            CancelStart::Ready(message) => Ok(message),
            CancelStart::Draining(drain) => drain.finish(history),
        }
    }

    pub fn revoke(&mut self) {
        let stop = self.detach_provider();
        if stop.lease.is_some() {
            std::thread::spawn(move || drop(stop));
        }
        *self = Self::default();
    }

    pub fn revoke_fixture_turn(&mut self, history: &HistoryStore) -> io::Result<()> {
        let id = match &self.phase {
            Phase::AwaitingApproval(prepared) if prepared.provider == Provider::Codex => {
                prepared.id.clone()
            }
            Phase::Streaming(turn) if turn.native.is_some() => turn.message.id.clone(),
            _ => return Ok(()),
        };
        self.cancel(&id, history)?;
        Ok(())
    }

    pub fn clear_turn(&mut self) {
        self.phase = Phase::Idle;
        self.creation = None;
        self.changeset = None;
        self.grant = None;
        self.pdf_reviews.clear();
        #[cfg(target_os = "linux")]
        {
            self.workspace_reviews.clear();
        }
    }

    #[cfg(target_os = "linux")]
    pub fn verify_workspace_review(
        &self,
        workspace: &ActiveWorkspace,
        id: &str,
        proposal: Option<(&str, &Proposal)>,
    ) -> io::Result<()> {
        if !id.starts_with("ws-") {
            return Ok(());
        }
        self.workspace_reviews
            .get(id)
            .ok_or_else(|| {
                io::Error::other("The private review has expired. Request a new change.")
            })?
            .verify(workspace, proposal)
    }

    pub fn clear_workspace_review(&mut self, _id: &str) {
        #[cfg(target_os = "linux")]
        self.workspace_reviews.remove(_id);
    }

    pub fn verify_pdf_acceptance(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        path: &str,
        proposal: &Proposal,
    ) -> io::Result<Option<crate::pdf::ProvenanceCheck>> {
        if let Some(recorded) = self.pdf_reviews.get(&proposal.operation_id) {
            if recorded.path != path || recorded.base_revision != proposal.base_revision {
                return Err(io::Error::other(
                    "PDF correction provenance does not match this file or revision. Request a new correction.",
                ));
            }
            return crate::pdf::verify_proposal_provenance(
                workspace,
                private,
                path,
                proposal,
                &recorded.reference,
            )
            .map(Some);
        }
        if proposal.source_reference.is_some() {
            return Err(io::Error::other(
                "PDF correction provenance has expired or was not issued by this chat. Request a new correction.",
            ));
        }
        Ok(None)
    }

    pub fn clear_pdf_review(&mut self, operation_id: &str) {
        self.pdf_reviews.remove(operation_id);
    }

    pub fn staged_pdf_review(
        &self,
        operation_id: &str,
    ) -> Option<(String, String, SourceReference, Option<PdfReviewImage>)> {
        let review = self.pdf_reviews.get(operation_id)?;
        Some((
            review.path.clone(),
            review.base_revision.clone(),
            review.reference.clone(),
            review.image.clone(),
        ))
    }

    /// Tombstone this chat’s Cursor binding and detach its worker. The caller
    /// finishes the drain outside the application lock, then deletes the files.
    pub fn begin_cursor_drain(&mut self, place: cursor::Place) -> io::Result<CursorDrain> {
        CursorDrain::start(Some(self), place)
    }

    fn detach_provider(&mut self) -> ProviderStop {
        let phase = std::mem::take(&mut self.phase);
        let Phase::Streaming(turn) = phase else {
            self.phase = phase;
            return ProviderStop::empty();
        };
        self.grant = None;
        let mut turn = *turn;
        let native = turn.native.take();
        let stream = std::mem::replace(&mut turn.stream, Box::new(std::iter::empty()));
        drop(stream);
        ProviderStop {
            message: Some(turn.message),
            cursor: turn.cursor.take(),
            worker: turn.worker.take(),
            lease: turn.session_lease.take(),
            native,
            cursor_place: turn.cursor_place.take(),
            codex_state: turn.codex_state.take(),
        }
    }

    pub fn resolve_creation(
        &mut self,
        id: &str,
        accept: bool,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<Option<Created>> {
        let pending = self
            .creation
            .as_ref()
            .filter(|pending| pending.id == id)
            .ok_or_else(|| io::Error::other("This file proposal has expired."))?;
        if !accept {
            self.creation = None;
            self.clear_workspace_review(id);
            return Ok(None);
        }
        #[cfg(target_os = "linux")]
        self.verify_workspace_review(workspace, id, None)?;
        let (created, receipt) = pending.accept(workspace, private)?;
        self.creation = None;
        self.clear_workspace_review(id);
        self.receipt = Some(receipt);
        Ok(Some(created))
    }

    pub fn owns_creation(&self, id: &str) -> bool {
        self.creation
            .as_ref()
            .is_some_and(|pending| pending.id == id)
    }

    pub fn owns_changeset(&self, id: &str) -> bool {
        self.changeset.as_ref().is_some_and(|group| group.id == id)
    }

    pub fn resolve_changeset(
        &mut self,
        id: &str,
        accept: bool,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        recovery: &std::path::Path,
        history: &HistoryStore,
    ) -> io::Result<Option<changesets::Status>> {
        let group = self
            .changeset
            .as_ref()
            .filter(|group| group.id == id)
            .ok_or_else(|| io::Error::other("This changeset proposal has expired."))?;
        if !history.load()?.iter().any(|message| message.id == id) {
            return Err(io::Error::other("The review does not belong to this chat."));
        }
        #[cfg(target_os = "linux")]
        if accept {
            self.verify_workspace_review(workspace, id, None)?;
        }
        let group = group.clone();
        let state = if accept { "accepted" } else { "rejected" };
        history.stage_review_intent(id, "group", state, &[], "")?;
        let status = if accept {
            let store = changesets::Store::open(recovery, workspace)?;
            match store.accept(workspace, private, &group, history.chat_id()) {
                Ok(result) => Some(result),
                Err(error) => {
                    if store
                        .status()
                        .ok()
                        .flatten()
                        .is_some_and(|status| status.id == id)
                    {
                        self.changeset = None;
                    }
                    return Err(error);
                }
            }
        } else {
            None
        };
        history.record_review(Provider::Offline, "", id, "group", state, &[], "")?;
        self.changeset = None;
        self.clear_workspace_review(id);
        Ok(status)
    }

    #[cfg(test)]
    pub fn stage_changeset_for_test(&mut self, group: changesets::Group) {
        self.changeset = Some(group);
    }

    pub fn take_creation_receipt(&mut self) -> Option<CreationReceipt> {
        self.receipt.take()
    }

    pub fn undo_creation(
        &mut self,
        path: &str,
        workspace: &ActiveWorkspace,
    ) -> io::Result<Created> {
        let receipt = self
            .receipt
            .as_ref()
            .ok_or_else(|| io::Error::other("The creation undo action has expired."))?;
        let result = receipt.undo(workspace, path)?;
        self.receipt = None;
        Ok(result)
    }
}

fn release_provider(turn: &mut Running) {
    let stream = std::mem::replace(&mut turn.stream, Box::new(std::iter::empty()));
    drop(stream);
    if let Some(cursor) = turn.cursor.take() {
        cursor.cancel_and_wait();
    }
    if let Some(worker) = turn.worker.take() {
        worker.wait();
    }
}

fn stage_changeset(
    turn: &Running,
    candidates: Vec<GroupCandidate>,
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    id: &str,
) -> io::Result<changesets::Group> {
    let invalid = || {
        io::Error::other(
            "A changeset needs two to four distinct saved Markdown targets or creations.",
        )
    };
    if turn.selection.is_some()
        || turn.native.is_some()
        || !(2..=changesets::MAX_FILES).contains(&candidates.len())
    {
        return Err(invalid());
    }
    let grant = turn
        .research
        .as_ref()
        .and_then(|grant| grant.lock().ok())
        .filter(|grant| grant.explicit_capture)
        .ok_or_else(invalid)?;
    let mut files = Vec::new();
    for candidate in candidates {
        let change = match (
            candidate.capture_id,
            candidate.replacement,
            candidate.create,
        ) {
            (Some(capture_id), Some(replacement), None) => {
                let capture = grant
                    .group_captures
                    .iter()
                    .find(|capture| capture.id == capture_id)
                    .ok_or_else(invalid)?;
                let current = Captured {
                    path: capture.path.clone(),
                    base: capture.revision.clone(),
                    from: capture.from,
                    to: capture.to,
                    text: capture.text.clone(),
                    whole: true,
                    crlf: capture.crlf,
                };
                let (source, edit) = current.validate_edit(
                    SourceEdit {
                        from: capture.from,
                        to: capture.to,
                        expected: capture.text.clone(),
                        replacement: codex::normalize_endings(&replacement, capture.crlf),
                    },
                    workspace,
                    private,
                )?;
                let after = SourceEdits {
                    profile: PROFILE_VERSION,
                    edits: vec![edit],
                }
                .apply(&source, changesets::MAX_TEXT)?;
                if after == source {
                    return Err(invalid());
                }
                changesets::Change {
                    path: capture.path.clone(),
                    before: Some(source),
                    after,
                    base: Some(capture.revision.clone()),
                    parent: None,
                }
            }
            (None, None, Some(create)) => {
                let folder = turn.creation_folder.as_ref().ok_or_else(invalid)?;
                let pending = creation::Pending::stage(workspace, private, folder, id, create)?;
                grant.check_routed_path(&pending.path)?;
                changesets::Change {
                    path: pending.path,
                    before: None,
                    after: pending.text,
                    base: None,
                    parent: Some(pending.parent),
                }
            }
            _ => return Err(invalid()),
        };
        if files
            .iter()
            .any(|file: &changesets::Change| file.path == change.path)
        {
            return Err(invalid());
        }
        files.push(change);
    }
    Ok(changesets::Group {
        id: id.into(),
        files,
    })
}

impl Captured {
    fn current_source(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<String> {
        let (_, root, relative) = workspace.route(&self.path)?;
        Ok(checked_source(
            &mut ContextReader::new(private),
            root,
            relative,
            Some(&self.base),
        )?
        .0)
    }

    fn validate_edit(
        &self,
        mut edit: SourceEdit,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<(String, SourceEdit)> {
        if edit.from != self.from
            || edit.to != self.to
            || edit.expected != self.text
            || edit.replacement.len() > REPLACEMENT_BYTES
            || edit.expected == edit.replacement
        {
            return Err(io::Error::other(
                "The edit falls outside the approved selection.",
            ));
        }
        let source = self.current_source(workspace, private)?;
        if self.whole
            && edit.from == source.len()
            && !source.ends_with('\n')
            && front_matter_range(&source).is_some_and(|metadata| metadata.end == edit.from)
            && !edit.replacement.starts_with(['\r', '\n'])
        {
            edit.replacement
                .insert_str(0, if self.crlf { "\r\n" } else { "\n" });
        }
        Ok((source, edit))
    }

    fn stage(
        &self,
        id: &str,
        edit: SourceEdit,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<Staged> {
        let (source, edit) = self.validate_edit(edit, workspace, private)?;
        let (_, _, relative) = workspace.route(&self.path)?;
        let edit = if self.whole { trim_edit(edit) } else { edit };
        let batch = SourceEdits {
            profile: PROFILE_VERSION,
            edits: vec![edit],
        };
        batch.apply(&source, 16 * 1024 * 1024)?;
        let [edit] = batch.edits.try_into().expect("one selection edit");
        Ok(Staged::Edit {
            path: self.path.clone(),
            fixture_chat: None,
            proposal: Proposal {
                operation_id: id.into(),
                path: relative.into(),
                base_revision: self.base.clone(),
                profile: PROFILE_VERSION,
                hunks: vec![Hunk {
                    id: if self.whole { "document" } else { "selection" }.into(),
                    edit,
                }],
                source_reference: None,
            },
        })
    }

    fn stage_pdf_page(
        &self,
        id: &str,
        edit: SourceEdit,
        expected_reference: &SourceReference,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<Option<Staged>> {
        if edit.from != self.from
            || edit.to != self.to
            || edit.expected != self.text
            || edit.replacement.len() > REPLACEMENT_BYTES
        {
            return Err(io::Error::other(
                "The proposed PDF page replacement falls outside the approved page body.",
            ));
        }
        let resolved = crate::pdf::resolve_pdf_page(
            workspace,
            private,
            &self.path,
            Some(&self.base),
            expected_reference.page,
        )?;
        if resolved.reference != *expected_reference {
            return Err(io::Error::other(
                "The preserved PDF source or page boundaries changed before review. Request a new correction.",
            ));
        }
        let Some(validated) =
            crate::pdf::validate_page_replacement(&resolved, &edit.replacement, REPLACEMENT_BYTES)?
        else {
            return Ok(None);
        };
        let trimmed = trim_edit(validated);
        crate::pdf::verify_edit_within_page(&resolved, &trimmed)?;
        let (_, _, relative) = workspace.route(&self.path)?;
        let batch = SourceEdits {
            profile: PROFILE_VERSION,
            edits: vec![trimmed],
        };
        batch.apply(&resolved.source_markdown, 16 * 1024 * 1024)?;
        let [edit] = batch.edits.try_into().expect("one pdf page edit");
        Ok(Some(Staged::Edit {
            path: self.path.clone(),
            fixture_chat: None,
            proposal: Proposal {
                operation_id: id.into(),
                path: relative.into(),
                base_revision: self.base.clone(),
                profile: PROFILE_VERSION,
                hunks: vec![Hunk {
                    id: format!("pdf-page-{}", expected_reference.page),
                    edit,
                }],
                source_reference: Some(expected_reference.clone()),
            },
        }))
    }
}

fn expand_prompt(
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    prompt: &str,
    attachments: Vec<InlineAttachment>,
    revisions: &mut Vec<(String, String)>,
    mentions: &mut Vec<Mention>,
) -> io::Result<(String, String)> {
    let mut expanded = String::new();
    let mut stored = String::new();
    let mut cursor = 0;
    let mut selection_reader = ContextReader::new(private);
    for attachment in attachments {
        let at = match &attachment {
            InlineAttachment::ActiveDocument { .. } => 0,
            InlineAttachment::File { at, .. } | InlineAttachment::Selection { at, .. } => *at,
        };
        let segment = prompt.get(cursor..at).ok_or_else(|| {
            io::Error::other("An attachment has an invalid position in the message.")
        })?;
        expanded.push_str(segment);
        stored.push_str(segment);
        cursor = at;
        match attachment {
            InlineAttachment::ActiveDocument { path, base } => {
                let citation = format!("[{}] ", workspace.reference_label(&path)?);
                expanded.push_str(&citation);
                stored.push_str(&citation);
                revisions.push((path.clone(), base));
                mentions.push(Mention {
                    path,
                    directory: false,
                });
            }
            InlineAttachment::File {
                path, directory, ..
            } => {
                let label = workspace.reference_label(&path)?;
                let suffix = if directory { "/" } else { "" };
                let citation = format!("[{label}{suffix}]");
                expanded.push_str(&citation);
                stored.push_str(&citation);
                mentions.push(Mention { path, directory });
            }
            InlineAttachment::Selection {
                path,
                base,
                from,
                to,
                ..
            } => {
                let (_, root, relative) = workspace.route(&path)?;
                let (source, revision) =
                    checked_source(&mut selection_reader, root, relative, Some(&base))?;
                let range = SourceMap::new(&source)?.byte_range(from..to)?;
                if range.is_empty() {
                    return Err(io::Error::other("Choose a nonempty passage to attach."));
                }
                let line = source.as_bytes()[..range.start]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count()
                    + 1;
                let label = workspace.reference_label(&path)?;
                expanded.push_str(&format!("\"{}\" [{label} l{line}]", &source[range]));
                stored.push_str(&format!("[{label} l{line}]"));
                // Retain the revision for approval without attaching the surrounding file.
                if !revisions.iter().any(|(existing, _)| existing == &path) {
                    revisions.push((path, revision));
                }
            }
        }
    }
    expanded.push_str(&prompt[cursor..]);
    stored.push_str(&prompt[cursor..]);
    let expanded = expanded.trim();
    if serde_json::to_string(expanded)?.len() > EXPANDED_PROMPT_BYTES {
        return Err(io::Error::other(
            "This message and its inline excerpts exceed 32 KiB. Remove or shorten attachments.",
        ));
    }
    Ok((expanded.into(), stored.trim().into()))
}

fn capture(
    workspace: &ActiveWorkspace,
    reader: &mut ContextReader,
    selection: Selection,
    mode: Mode,
    filesystem: bool,
) -> io::Result<Captured> {
    let Selection {
        path,
        base,
        from,
        to,
    } = selection;
    if (from.is_some() || to.is_some()) && base.is_none() {
        return Err(io::Error::other(
            "A selected passage must name the saved revision it came from.",
        ));
    }
    let (_, root, relative) = workspace.route(&path)?;
    let (source, revision) = checked_source(reader, root, relative, base.as_deref())?;
    let whole = from.is_none() && to.is_none();
    let metadata_end = front_matter_range(&source)
        .map(|range| range.end)
        .unwrap_or_else(|| if source.starts_with('\u{feff}') { 3 } else { 0 });
    let range = match (from, to) {
        (Some(from), Some(to)) if from < to => SourceMap::new(&source)?.byte_range(from..to)?,
        (None, None) if mode == Mode::Ask => 0..source.len(),
        (None, None) => {
            SourceMap::new(&source)?;
            metadata_end..source.len()
        }
        _ => return Err(io::Error::other("The selected passage is invalid.")),
    };
    if range.len() > DOCUMENT_BYTES && !filesystem {
        return Err(io::Error::other(
            "This context exceeds 48 KiB. Select a smaller passage.",
        ));
    }
    if mode == Mode::Edit && range.start < metadata_end {
        return Err(io::Error::other(
            "Choose document text after the front matter to edit.",
        ));
    }
    let text = source[range.clone()].to_owned();
    Ok(Captured {
        path,
        base: revision,
        from: range.start,
        to: range.end,
        text,
        whole,
        crlf: source.contains("\r\n"),
    })
}

// Compact a full-body replacement into one exact source hunk. A CRLF
// contributes one source boundary even when only one byte differs.
fn trim_edit(mut edit: SourceEdit) -> SourceEdit {
    let before = edit.expected.as_bytes();
    let after = edit.replacement.as_bytes();
    let boundary = |text: &str, index: usize| {
        text.is_char_boundary(index)
            && !(index > 0
                && text.as_bytes().get(index) == Some(&b'\n')
                && text.as_bytes()[index - 1] == b'\r')
    };
    let mut prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    while !boundary(&edit.expected, prefix) || !boundary(&edit.replacement, prefix) {
        prefix -= 1;
    }
    let mut suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !boundary(&edit.expected, before.len() - suffix)
        || !boundary(&edit.replacement, after.len() - suffix)
    {
        suffix -= 1;
    }
    edit.from += prefix;
    edit.to -= suffix;
    edit.expected = edit.expected[prefix..before.len() - suffix].into();
    edit.replacement = edit.replacement[prefix..after.len() - suffix].into();
    edit
}

fn checked_source(
    reader: &mut ContextReader,
    root: &crate::workspace::Workspace,
    relative: &str,
    base: Option<&str>,
) -> io::Result<(String, String)> {
    let document = reader.selection_document(root, relative)?;
    if let Some(expected) = base {
        if document.revision != expected {
            return Err(io::Error::other(
                "The document changed on disk. Prepare the context again.",
            ));
        }
    }
    let revision = document.revision;
    let text = document
        .text
        .ok_or_else(|| io::Error::other("Choose a saved UTF-8 Markdown document."))?;
    Ok((text, revision))
}
