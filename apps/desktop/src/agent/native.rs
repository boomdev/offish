//! Fixture-only native session bindings. Offish stores the opaque handle.
//! The Codex adapter owns the provider protocol.

use super::{Captured, Mode, Provider};
use crate::{
    platform::{self, MetadataExt, OpenOptionsExt},
    workspace::context::history::HistoryStore,
    workspaces::{ActiveWorkspace, SavedWorkspace},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const RECORD_BYTES: u64 = 64 * 1024;
const BINDING_LIMIT: usize = 32;
const ACCOUNT: &str = "prototype";
static STAGE: AtomicU64 = AtomicU64::new(0);

mod editing;
pub(super) use editing::Projection;
pub use editing::{Access, AccessStatus, Scope};

#[cfg(test)]
std::thread_local! {
    static FIXTURE_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Debug)]
pub(super) struct Turn {
    pub root: PathBuf,
    pub workspace_root: PathBuf,
    pub workspace_id: u64,
    pub chat_id: u32,
    pub generation: u64,
    pub handle: Option<String>,
    pub state_dir: PathBuf,
    pub profile: PathBuf,
    pub owner: String,
    pub canary: String,
    pub replay_marker: String,
    pub recall_prompt: String,
    pub evidence: PathBuf,
    pub persistent: bool,
    pub policy_epoch: u64,
    pub working: Option<Projection>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    bindings: Vec<Binding>,
    #[serde(default, skip_serializing_if = "editing::State::is_empty")]
    editing: editing::State,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    workspace_id: u64,
    chat_id: u32,
    provider: String,
    account: String,
    generation: u64,
    handle: Option<String>,
    retired: bool,
    in_flight: bool,
    #[serde(default)]
    uncertain: bool,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_watermark: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    version: u8,
    identity: String,
    workspace_id: u64,
    workspace: PathBuf,
    app_data: PathBuf,
    transport: String,
    canary: String,
    replay_marker: String,
    workspace_sentinel: String,
    start_prompt: String,
    follow_prompt: String,
    recall_prompt: String,
    other_prompt: String,
    #[serde(default)]
    editing_document: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Evidence {
    canary_reached: bool,
    replay_marker_reached: bool,
    history_field: bool,
    workspace_sentinel_reached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    working_state: Option<serde_json::Value>,
}

struct Fixture {
    descriptor: Descriptor,
    root: PathBuf,
}

impl Fixture {
    #[cfg(any(test, debug_assertions))]
    fn editing_key(&self) -> io::Result<String> {
        let metadata = platform::lstat_path(&self.descriptor.workspace)?;
        let document = self
            .descriptor
            .editing_document
            .as_deref()
            .ok_or_else(unverified_fixture)?;
        Ok(format!(
            "{}:{}:{}:{}:{document}",
            self.descriptor.identity,
            self.descriptor.workspace_id,
            metadata.dev(),
            metadata.ino()
        ))
    }
}

#[cfg(test)]
pub(super) fn begin_turn(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    provider: Provider,
    mode: Mode,
    researching: bool,
    chat_bound: bool,
    turn_id: &str,
) -> io::Result<Option<Turn>> {
    begin(
        workspace,
        history,
        provider,
        mode,
        researching,
        chat_bound,
        turn_id,
        None,
        false,
        None,
    )
}

pub(super) fn begin(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    provider: Provider,
    mode: Mode,
    researching: bool,
    chat_bound: bool,
    turn_id: &str,
    selected: Option<&Captured>,
    extra_context: bool,
    access: Option<Access>,
) -> io::Result<Option<Turn>> {
    if access.is_some() && (provider != Provider::Codex || !fixture_switch()) {
        return Err(unverified_fixture());
    }
    if provider != Provider::Codex || !fixture_switch() {
        return Ok(None);
    }
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = (
            workspace,
            history,
            mode,
            researching,
            chat_bound,
            turn_id,
            selected,
            extra_context,
        );
        Err(unverified_fixture())
    }
    #[cfg(any(test, debug_assertions))]
    {
        if researching || !chat_bound || extra_context || (mode == Mode::Edit && selected.is_none())
        {
            return Err(io::Error::other(
                "The native session fixture requires a fixture chat and an approved synthetic document for edits.",
            ));
        }
        if turn_id.is_empty() || turn_id.len() > 128 {
            return Err(invalid_binding());
        }
        let profile = history
            .directory()
            .parent()
            .ok_or_else(unverified_fixture)?;
        let fixture = load_fixture(profile, workspace)?;
        if fixture.descriptor.editing_document.is_some() {
            let key = fixture.editing_key()?;
            update_record(&fixture.root, |record| record.editing.bind(&key))?;
        }
        let workspace_id = workspace.record.id;
        let chat = history.chat_id();
        let working = match (selected, access) {
            (None, None) => None,
            (Some(selected), Some(access)) => {
                let relative = editing::document(&fixture, workspace, selected)?;
                let (_, root, _) = workspace.route(&selected.path)?;
                let checkpoints = root.review_history(&relative)?.checkpoints;
                Some(update_record(&fixture.root, |record| {
                    if !access.retain && record.editing.downgrades(chat, access.scope) {
                        retire_access(record, workspace_id, chat, access.scope)?;
                    }
                    let after = find(record, workspace_id, chat)
                        .and_then(|binding| binding.event_watermark)
                        .unwrap_or_default();
                    record
                        .editing
                        .project(chat, selected, access, &checkpoints, after)
                })?)
            }
            _ => return Err(unverified_fixture()),
        };
        let retired = fixture.descriptor.editing_document.is_some()
            && inspect_record(&fixture.root, |record| {
                Ok(find(record, workspace_id, chat).is_some_and(|binding| binding.retired))
            })?;
        if retired
            && working
                .as_ref()
                .is_some_and(|projection| projection.retained)
        {
            return Err(io::Error::other(
                "This native context was retired. Choose turn-only retention to continue.",
            ));
        }
        let persistent = !retired
            && working
                .as_ref()
                .is_none_or(|projection| projection.retained);
        let policy_epoch = if let Some(working) = &working {
            working.epoch
        } else {
            inspect_record(&fixture.root, |record| Ok(record.editing.epoch()))?
        };
        acquire(
            &fixture,
            workspace_id,
            chat,
            turn_id,
            working,
            persistent,
            policy_epoch,
        )
    }
}

fn retire_access(record: &mut Record, workspace: u64, chat: u32, scope: Scope) -> io::Result<()> {
    record.editing.revoke(chat, scope)?;
    for binding in &mut record.bindings {
        if binding.workspace_id == workspace
            && (scope == Scope::Workspace || binding.chat_id == chat)
        {
            binding.retired = true;
        }
    }
    Ok(())
}

#[cfg(any(test, debug_assertions))]
fn editing_fixture(workspace: &ActiveWorkspace, history: &HistoryStore) -> io::Result<Fixture> {
    if !fixture_switch() {
        return Err(unverified_fixture());
    }
    let profile = history
        .directory()
        .parent()
        .ok_or_else(unverified_fixture)?;
    let fixture = load_fixture(profile, workspace)?;
    if fixture.descriptor.editing_document.is_none() {
        return Err(unverified_fixture());
    }
    Ok(fixture)
}

pub(super) fn access_status(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
) -> Option<AccessStatus> {
    #[cfg(any(test, debug_assertions))]
    if let Ok(fixture) = editing_fixture(workspace, history) {
        return inspect_record(&fixture.root, |record| {
            record.editing.verify(&fixture.editing_key()?)?;
            Ok(record.editing.scope(history.chat_id()))
        })
        .ok();
    }
    let _ = (workspace, history);
    None
}

pub(super) fn revoke_access(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    scope: Scope,
) -> io::Result<()> {
    #[cfg(any(test, debug_assertions))]
    {
        let fixture = editing_fixture(workspace, history)?;
        update_record(&fixture.root, |record| {
            record.editing.bind(&fixture.editing_key()?)?;
            retire_access(record, workspace.record.id, history.chat_id(), scope)
        })
    }
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = (workspace, history, scope);
        Err(unverified_fixture())
    }
}

pub(super) fn forget_chat(workspace: &ActiveWorkspace, history: &HistoryStore) -> io::Result<()> {
    #[cfg(any(test, debug_assertions))]
    if let Ok(fixture) = editing_fixture(workspace, history) {
        history.load()?;
        let chat = history.chat_id();
        return update_record(&fixture.root, |record| {
            record.editing.bind(&fixture.editing_key()?)?;
            retire_access(record, workspace.record.id, chat, Scope::Session)?;
            record.editing.forget(chat);
            Ok(())
        });
    }
    let _ = (workspace, history);
    Ok(())
}

pub(super) fn review_decision(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    path: &str,
    proposal: &crate::workspace::review::Proposal,
    hunk_id: Option<String>,
    dependencies: Option<&[crate::sheet::LinkStamp]>,
) -> io::Result<Option<crate::workspace::review::Acceptance>> {
    use crate::workspace::review::Acceptance;
    let (_, root, relative) = workspace.route(path)?;
    if relative != proposal.path {
        return Err(io::Error::other("The proposal targets another document."));
    }
    let apply = || {
        hunk_id
            .as_ref()
            .map(|id| match dependencies {
                Some(dependencies) => root.accept_proposal_with_dependencies(
                    proposal,
                    std::slice::from_ref(id),
                    dependencies,
                ),
                None => root.accept_proposal(proposal, std::slice::from_ref(id)),
            })
            .transpose()
    };
    #[cfg(any(test, debug_assertions))]
    if fixture_switch() {
        let profile = history
            .directory()
            .parent()
            .ok_or_else(unverified_fixture)?;
        let fixture = load_fixture(profile, workspace)?;
        if let Some(expected) = fixture.descriptor.editing_document.as_deref() {
            if expected != relative || path != format!("root-0/{expected}") {
                return Err(unverified_fixture());
            }
            history.load()?;
            let result = update_record(&fixture.root, |record| {
                record.editing.verify(&fixture.editing_key()?)?;
                let checkpoints = root.review_history(relative)?.checkpoints;
                let index = record
                    .editing
                    .decision(history.chat_id(), proposal, &checkpoints)?;
                let sequence = record.editing.next_event()?;
                let result = apply()?;
                if matches!(result, Some(Acceptance::Accepted { .. })) {
                    record.editing.accept(index, sequence);
                } else if hunk_id.is_none() {
                    record.editing.reject(index, sequence);
                }
                Ok(result)
            })?;
            let state = match &result {
                Some(Acceptance::Accepted { .. }) => "accepted",
                Some(Acceptance::Conflict { .. }) => "conflict",
                _ if hunk_id.is_none() => "rejected",
                _ => "",
            };
            if !state.is_empty() {
                let hunks = hunk_id.into_iter().collect::<Vec<_>>();
                history.record_review(
                    Provider::Codex,
                    ACCOUNT,
                    &proposal.operation_id,
                    &proposal.base_revision,
                    state,
                    &hunks,
                    relative,
                )?;
            }
            return Ok(result);
        }
    }
    let _ = history;
    apply()
}

pub(super) fn stage_review(
    turn: &Turn,
    proposal: &crate::workspace::review::Proposal,
) -> io::Result<()> {
    update_record(&turn.root, |record| record.editing.stage(turn, proposal))
}

pub(super) fn check_access(turn: &Turn) -> io::Result<()> {
    inspect_record(&turn.root, |record| {
        if record.editing.epoch() != turn.policy_epoch {
            return Err(io::Error::other(
                "Document access changed. Prepare the turn again.",
            ));
        }
        Ok(())
    })
}

pub(super) fn abandon_cancelled(turn: &Turn) -> io::Result<()> {
    if !turn.persistent {
        return Ok(());
    }
    update_record(&turn.root, |record| {
        let Some(binding) = find_mut(record, turn.workspace_id, turn.chat_id) else {
            return Ok(());
        };
        if binding.generation != turn.generation || binding.retired {
            return Ok(());
        }
        binding.uncertain = true;
        if !binding.in_flight {
            clear_uncertain(binding);
        }
        Ok(())
    })
}

fn clear_uncertain(binding: &mut Binding) {
    binding.handle = None;
    binding.owner = None;
    binding.in_flight = false;
    binding.uncertain = false;
    binding.generation = binding.generation.saturating_add(1);
}

pub(super) fn release(turn: &Turn, bound: Option<&str>) -> io::Result<()> {
    if !turn.persistent {
        return Ok(());
    }
    if let Some(handle) = bound {
        if !valid_handle(handle) {
            return Err(invalid_binding());
        }
    }
    update_record(&turn.root, |record| {
        let Some(binding) = find_mut(record, turn.workspace_id, turn.chat_id) else {
            return Err(missing_binding());
        };
        if binding.owner.as_deref() != Some(turn.owner.as_str()) {
            return Ok(());
        }
        if binding.generation != turn.generation || binding.retired {
            return Err(rejected_binding());
        }
        if binding.uncertain {
            clear_uncertain(binding);
            return Ok(());
        }
        if let Some(handle) = bound {
            if binding
                .handle
                .as_deref()
                .is_some_and(|current| current != handle)
            {
                return Err(mismatched_session());
            }
            binding.handle = Some(handle.to_owned());
            if let Some(delivered) = turn
                .working
                .as_ref()
                .and_then(Projection::delivered_through)
            {
                binding.event_watermark =
                    Some(binding.event_watermark.unwrap_or_default().max(delivered));
            }
        }
        binding.in_flight = false;
        binding.owner = None;
        Ok(())
    })
}

pub(super) fn ready(workspace: &ActiveWorkspace, history: &HistoryStore) -> bool {
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = (workspace, history);
        false
    }
    #[cfg(any(test, debug_assertions))]
    {
        if !fixture_switch() {
            return false;
        }
        let Some(profile) = history.directory().parent() else {
            return false;
        };
        load_fixture(profile, workspace).is_ok()
    }
}

pub(super) fn startup_driver() -> Option<i32> {
    let role = std::env::var("OFFISH_NATIVE_SESSION_DRIVER").ok()?;
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = role;
        eprintln!("Native session fixture mode is unavailable in this build.");
        return Some(1);
    }
    #[cfg(any(test, debug_assertions))]
    {
        match run_driver(&role) {
            Ok(report) => {
                println!("{report}");
                Some(0)
            }
            Err(error) => {
                eprintln!("{error}");
                Some(1)
            }
        }
    }
}

#[cfg(any(test, debug_assertions))]
pub(super) fn run_driver(role: &str) -> io::Result<String> {
    let profile = std::env::var_os("OFFISH_NATIVE_SESSION_PROFILE")
        .map(PathBuf::from)
        .ok_or_else(unverified_fixture)?;
    let requested = read_descriptor(&prototype_root(&profile).join("receipt.json"))?;
    let workspace_root =
        crate::platform::canonicalize(&requested.workspace).map_err(|_| arbitrary_workspace())?;
    let app_data =
        crate::platform::canonicalize(&requested.app_data).map_err(|_| unverified_fixture())?;
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: requested.workspace_id,
            roots: vec![workspace_root],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &app_data.join("recovery"),
    );
    let history = HistoryStore::new(&app_data.join("chat"), &workspace)?;
    let (history, prompt) = match role {
        "start" => (history, requested.start_prompt.clone()),
        "follow" => (history, requested.follow_prompt.clone()),
        "recall" => (history, requested.recall_prompt.clone()),
        "other" => {
            let list = history.change(None, crate::workspace::context::history::ChatAction::New)?;
            let chat = list.active.ok_or_else(invalid_binding)?;
            (
                HistoryStore::new(&app_data.join("chat"), &workspace)?.for_chat(chat),
                requested.other_prompt.clone(),
            )
        }
        "edit-reject" | "edit-accept" | "edit-read" | "edit-ephemeral" | "edit-revoke"
        | "edit-compact" => (
            history,
            "Inspect the current synthetic document and review decisions.".into(),
        ),
        _ => {
            return Err(io::Error::other(
                "The native session fixture role is invalid.",
            ));
        }
    };
    if role == "edit-compact" {
        editing_fixture(&workspace, &history)?;
        let turn = begin(
            &workspace,
            &history,
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "fixture-compaction",
            None,
            false,
            None,
        )?
        .ok_or_else(unverified_fixture)?;
        super::codex::compact_fixture(&turn)?;
        return Ok("Native fixture compacted within its ordinary request budget.".into());
    }
    let edit_role = role.starts_with("edit-");
    let editing = matches!(role, "edit-reject" | "edit-accept");
    let selection = if edit_role {
        let document = requested
            .editing_document
            .as_deref()
            .ok_or_else(unverified_fixture)?;
        Some(super::Selection {
            path: format!("root-0/{document}"),
            base: None,
            from: None,
            to: None,
        })
    } else {
        None
    };
    if role == "edit-revoke" {
        revoke_access(&workspace, &history, Scope::Session)?;
        return Ok("Fixture document access revoked.".into());
    }
    let access = match role {
        "edit-reject" => Some(Access {
            scope: Scope::Session,
            retain: true,
        }),
        "edit-accept" | "edit-read" => Some(Access {
            scope: Scope::Reuse,
            retain: false,
        }),
        "edit-ephemeral" => Some(Access {
            scope: Scope::Turn,
            retain: false,
        }),
        _ => None,
    };
    let mut conversation = super::Conversation::default();
    let prepared = conversation.prepare_in_chat(
        &workspace,
        &[app_data.clone()],
        super::Request {
            provider: Provider::Codex,
            prompt,
            selection,
            folder: None,
            mode: if editing { Mode::Edit } else { Mode::Ask },
            settings: super::provider::Settings::default(),
            mentions: Vec::new(),
            inline: Vec::new(),
            review: Vec::new(),
            research: None,
            pdf_correction: None,
            ordinary_workspace: false,
            resolved_route: None,
        },
        &history,
    )?;
    let accounts = super::codex::auth::AccountStore::new(app_data.join("siwc"));
    let message = conversation.approve_with_fixture_access(
        &prepared.id,
        &workspace,
        &[app_data.clone()],
        &history,
        Some(&accounts),
        None,
        access,
    )?;
    let (message, staged) = loop {
        match conversation.poll(&message.id, &workspace, &[app_data.clone()], &history)? {
            super::Update::Waiting | super::Update::Delta { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            super::Update::Done {
                message, staged, ..
            } => break (message, staged),
            super::Update::Failed { error, .. } => return Err(io::Error::other(error)),
            super::Update::Revoked => {
                return Err(io::Error::other("The native session turn was revoked."));
            }
        }
    };
    if editing {
        let Some(super::Staged::Edit { path, proposal, .. }) = staged else {
            return Err(io::Error::other(
                "The editing fixture did not produce a proposal.",
            ));
        };
        let accepting = role == "edit-accept";
        let result = review_decision(
            &workspace,
            &history,
            &path,
            &proposal,
            accepting.then(|| "document".into()),
            None,
        )?;
        if accepting
            && !matches!(
                result,
                Some(crate::workspace::review::Acceptance::Accepted { .. })
            )
        {
            return Err(io::Error::other(
                "The editing fixture proposal was not applied.",
            ));
        }
    }
    let thread = active_handle(&app_data, &workspace, history.chat_id())?;
    let evidence = read_evidence(&prototype_root(&app_data).join("evidence.json"))?;
    let report = serde_json::to_string(&serde_json::json!({
        "role": role,
        "thread": thread,
        "answer": message.answer,
        "canary_reached": evidence.canary_reached,
        "replay_marker_reached": evidence.replay_marker_reached,
        "history_field": evidence.history_field,
        "workspace_sentinel_reached": evidence.workspace_sentinel_reached,
        "working_state": evidence.working_state,
    }))?;
    fs::write(
        prototype_root(&app_data).join(format!("report-{role}.json")),
        &report,
    )?;
    Ok(report)
}

#[cfg(not(any(test, debug_assertions)))]
pub(super) fn run_driver(role: &str) -> io::Result<String> {
    let _ = role;
    Err(io::Error::other(
        "Native session fixture mode is unavailable in this build.",
    ))
}

pub(super) fn active_handle(
    profile: &Path,
    workspace: &ActiveWorkspace,
    chat_id: u32,
) -> io::Result<Option<String>> {
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = (profile, workspace, chat_id);
        return Ok(None);
    }
    #[cfg(any(test, debug_assertions))]
    {
        let fixture = load_fixture(profile, workspace)?;
        let record = read_record(&fixture.root.join("bindings.json"))?;
        Ok(find(&record, workspace.record.id, chat_id)
            .filter(|binding| !binding.retired)
            .and_then(|binding| binding.handle.clone()))
    }
}

#[cfg(any(test, debug_assertions))]
fn acquire(
    fixture: &Fixture,
    workspace_id: u64,
    chat_id: u32,
    turn_id: &str,
    working: Option<Projection>,
    persistent: bool,
    policy_epoch: u64,
) -> io::Result<Option<Turn>> {
    let root = fixture.root.clone();
    let state_dir = state_dir(&root, workspace_id, chat_id);
    let (generation, handle) = if persistent {
        let binding =
            update_record(&root, |record| {
                if record.editing.epoch() != policy_epoch {
                    return Err(invalid_binding());
                }
                if let Some(working) = &working {
                    record.editing.check(working)?;
                }
                if record.bindings.len() > BINDING_LIMIT {
                    return Err(invalid_binding());
                }
                if record.bindings.iter().any(|binding| {
                    binding.chat_id == chat_id && binding.workspace_id != workspace_id
                }) {
                    return Err(rejected_binding());
                }
                let existing = find_mut(record, workspace_id, chat_id);
                if let Some(binding) = existing {
                    if binding.retired {
                        return Err(retired_binding());
                    }
                    if binding.in_flight {
                        return Err(interrupted_turn());
                    }
                    if binding.generation == 0
                        || binding.provider != "codex"
                        || binding.account != ACCOUNT
                        || binding.workspace_id != workspace_id
                        || binding.chat_id != chat_id
                    {
                        return Err(invalid_binding());
                    }
                    if binding.handle.is_some() && !state_dir.is_dir() {
                        return Err(missing_binding());
                    }
                    binding.in_flight = true;
                    binding.owner = Some(turn_id.to_owned());
                    return Ok(binding.clone());
                }
                if record.bindings.len() == BINDING_LIMIT {
                    return Err(invalid_binding());
                }
                let binding = Binding {
                    workspace_id,
                    chat_id,
                    provider: "codex".into(),
                    account: ACCOUNT.into(),
                    generation: 1,
                    handle: None,
                    retired: false,
                    in_flight: true,
                    uncertain: false,
                    owner: Some(turn_id.to_owned()),
                    event_watermark: None,
                };
                record.bindings.push(binding.clone());
                Ok(binding)
            })?;
        (binding.generation, binding.handle)
    } else {
        (0, None)
    };
    if persistent && handle.is_none() {
        platform::create_private_dir(&state_dir, true)?;
    }
    let profile = root.parent().ok_or_else(unverified_fixture)?.to_path_buf();
    let owned = Turn {
        evidence: root.join("evidence.json"),
        root,
        workspace_root: fixture.descriptor.workspace.clone(),
        workspace_id,
        chat_id,
        generation,
        handle,
        state_dir,
        profile,
        owner: turn_id.to_owned(),
        canary: fixture.descriptor.canary.clone(),
        replay_marker: fixture.descriptor.replay_marker.clone(),
        recall_prompt: fixture.descriptor.recall_prompt.clone(),
        persistent,
        policy_epoch,
        working,
    };
    if persistent {
        contained_state(&owned)?;
    }
    Ok(Some(owned))
}

pub(super) fn record_evidence(
    turn: &Turn,
    body: &str,
    working_state: Option<serde_json::Value>,
) -> io::Result<()> {
    let evidence = Evidence {
        canary_reached: body.contains(&turn.canary),
        replay_marker_reached: body.contains(&turn.replay_marker),
        history_field: body.contains("\"conversation_history\""),
        workspace_sentinel_reached: false,
        working_state,
    };
    let reached = read_descriptor(&turn.root.join("receipt.json"))
        .ok()
        .is_some_and(|descriptor| body.contains(&descriptor.workspace_sentinel));
    let evidence = Evidence {
        workspace_sentinel_reached: reached,
        ..evidence
    };
    let bytes = serde_json::to_vec(&evidence).map_err(|_| invalid_binding())?;
    // Access polling sweeps abandoned staging files under this same lock.
    // Hold it through publication so a live report cannot be swept.
    let (directory, _lock) = lock_root(&turn.root)?;
    let (mut file, stage) = stage_file(&directory)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    stage.replace(&turn.evidence)?;
    platform::sync_dir(&directory)?;
    Ok(())
}

#[cfg(any(test, debug_assertions))]
fn load_fixture(profile: &Path, workspace: &ActiveWorkspace) -> io::Result<Fixture> {
    let profile = strict_path(profile)?;
    let workspace_root = single_root(workspace)?;
    if profile.starts_with(&workspace_root) || workspace_root.starts_with(&profile) {
        return Err(arbitrary_workspace());
    }
    let root = prototype_root(&profile);
    let descriptor = read_descriptor(&root.join("receipt.json"))?;
    let stamp = read_stamp(&workspace_root.join(".offish-session-fixture"))?;
    let valid_version = match (descriptor.version, descriptor.editing_document.as_deref()) {
        (1, None) => true,
        (2, Some(path)) => {
            editing::valid_document(path) && workspace.record.id == descriptor.workspace_id
        }
        _ => false,
    };
    if !valid_version || descriptor.transport != "simulated" {
        return Err(if descriptor.transport == "simulated" {
            unverified_fixture()
        } else {
            io::Error::other(
                "Native session fixture mode requires the simulated provider transport.",
            )
        });
    }
    if !distinct_markers(&descriptor)
        || stamp.version != 1
        || !stamp.synthetic
        || stamp.identity != descriptor.identity
    {
        return Err(unverified_fixture());
    }
    let expected_root = strict_path(&descriptor.workspace)?;
    let declared_profile = strict_path(&descriptor.app_data)?;
    if workspace_root != expected_root
        || declared_profile != profile
        || root.starts_with(&workspace_root)
    {
        return Err(arbitrary_workspace());
    }
    Ok(Fixture { descriptor, root })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    version: u8,
    identity: String,
    synthetic: bool,
}

#[cfg(any(test, debug_assertions))]
fn distinct_markers(descriptor: &Descriptor) -> bool {
    let markers = [
        descriptor.canary.as_str(),
        descriptor.replay_marker.as_str(),
        descriptor.workspace_sentinel.as_str(),
        descriptor.identity.as_str(),
    ];
    let unique = markers
        .iter()
        .collect::<std::collections::HashSet<_>>()
        .len()
        == markers.len();
    unique
        && markers.iter().all(|marker| valid_token(marker, 16, 64))
        && descriptor.start_prompt.contains(&descriptor.canary)
        && !descriptor.follow_prompt.contains(&descriptor.canary)
        && !descriptor.recall_prompt.contains(&descriptor.canary)
        && !descriptor.other_prompt.contains(&descriptor.canary)
        && [
            &descriptor.follow_prompt,
            &descriptor.recall_prompt,
            &descriptor.other_prompt,
            &descriptor.start_prompt,
        ]
        .iter()
        .all(|prompt| {
            !prompt.contains(&descriptor.replay_marker)
                && !prompt.contains(&descriptor.workspace_sentinel)
                && prompt.len() <= 2048
                && !prompt.contains('\0')
        })
}

fn valid_token(value: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_handle(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn prototype_root(app_data: &Path) -> PathBuf {
    app_data.join("native-session-prototype")
}

fn state_dir(root: &Path, workspace_id: u64, chat_id: u32) -> PathBuf {
    root.join("state")
        .join(format!("{workspace_id}-{chat_id}-codex-{ACCOUNT}"))
}

fn single_root(workspace: &ActiveWorkspace) -> io::Result<PathBuf> {
    let mut roots = workspace.record.roots.iter();
    let Some(root) = roots.next() else {
        return Err(arbitrary_workspace());
    };
    if roots.next().is_some() {
        return Err(arbitrary_workspace());
    }
    crate::platform::canonicalize(root).map_err(|_| arbitrary_workspace())
}

pub(super) fn fixture_switch() -> bool {
    #[cfg(test)]
    if let Some(enabled) = FIXTURE_OVERRIDE.with(|flag| flag.get()) {
        return enabled;
    }
    std::env::var("OFFISH_NATIVE_SESSION_FIXTURE")
        .ok()
        .as_deref()
        == Some("1")
}

pub(super) fn contained_state(turn: &Turn) -> io::Result<PathBuf> {
    let expected = strict_directory(&state_dir(&turn.root, turn.workspace_id, turn.chat_id))?;
    let actual = strict_directory(&turn.state_dir)?;
    if actual != expected {
        return Err(arbitrary_workspace());
    }
    let workspace = strict_directory(&turn.workspace_root)?;
    let history = turn.profile.join("chat");
    let accounts = turn.profile.join("siwc");
    if actual.starts_with(&workspace)
        || workspace.starts_with(&actual)
        || actual.starts_with(&history)
        || history.starts_with(&actual)
        || actual.starts_with(&accounts)
        || accounts.starts_with(&actual)
        || actual.starts_with(&turn.root.join("receipt.json"))
    {
        return Err(arbitrary_workspace());
    }
    if !platform::lstat_path(&actual)?.is_dir() || !platform::private_path(&actual)? {
        return Err(missing_binding());
    }
    Ok(actual)
}

fn strict_path(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(unverified_fixture());
    }
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            std::path::Component::RootDir => resolved.push(component.as_os_str()),
            std::path::Component::Normal(name) => {
                resolved.push(name);
                let metadata = fs::symlink_metadata(&resolved).map_err(|_| unverified_fixture())?;
                if metadata.file_type().is_symlink() {
                    return Err(arbitrary_workspace());
                }
            }
            _ => return Err(unverified_fixture()),
        }
    }
    Ok(resolved)
}

fn strict_directory(path: &Path) -> io::Result<PathBuf> {
    let resolved = strict_path(path)?;
    if !fs::symlink_metadata(&resolved)?.is_dir() {
        return Err(missing_binding());
    }
    Ok(resolved)
}

fn find<'a>(record: &'a Record, workspace_id: u64, chat_id: u32) -> Option<&'a Binding> {
    let matches: Vec<_> = record
        .bindings
        .iter()
        .filter(|binding| binding.workspace_id == workspace_id && binding.chat_id == chat_id)
        .collect();
    (matches.len() == 1).then(|| matches[0])
}

fn find_mut<'a>(
    record: &'a mut Record,
    workspace_id: u64,
    chat_id: u32,
) -> Option<&'a mut Binding> {
    let count = record
        .bindings
        .iter()
        .filter(|binding| binding.workspace_id == workspace_id && binding.chat_id == chat_id)
        .count();
    if count != 1 {
        return None;
    }
    record
        .bindings
        .iter_mut()
        .find(|binding| binding.workspace_id == workspace_id && binding.chat_id == chat_id)
}

fn update_record<T>(
    root: &Path,
    update: impl FnOnce(&mut Record) -> io::Result<T>,
) -> io::Result<T> {
    let (directory, _lock) = lock_root(root)?;
    let target = platform::descriptor(&directory).join("bindings.json");
    let mut record = read_record(&target)?;
    let result = update(&mut record)?;
    write_record(&directory, &target, &record)?;
    Ok(result)
}

fn inspect_record<T>(root: &Path, inspect: impl FnOnce(&Record) -> io::Result<T>) -> io::Result<T> {
    let (directory, _lock) = lock_root(root)?;
    let target = platform::descriptor(&directory).join("bindings.json");
    inspect(&read_record(&target)?)
}

fn lock_root(root: &Path) -> io::Result<(File, platform::Lock)> {
    platform::create_private_dir(root, true)?;
    let directory = open_dir(root)?;
    if !platform::private(&directory)? {
        return Err(invalid_binding());
    }
    let lock = platform::lock(&directory).map_err(|_| invalid_binding())?;
    if let Ok(entries) = fs::read_dir(platform::descriptor(&directory)) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".offish-save-")
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok((directory, lock))
}

/// A regular private file with one link and at most `limit` bytes.
fn owned_file(file: &File, limit: u64) -> io::Result<bool> {
    let metadata = platform::stat(file)?;
    Ok(metadata.is_file()
        && metadata.len() <= limit
        && metadata.nlink() == 1
        && platform::private(file)?)
}

fn read_record(target: &Path) -> io::Result<Record> {
    let file = match open_file(target) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Record {
                version: 1,
                bindings: Vec::new(),
                editing: editing::State::default(),
            });
        }
        Err(_) => return Err(invalid_binding()),
    };
    if !owned_file(&file, RECORD_BYTES).map_err(|_| invalid_binding())? {
        return Err(invalid_binding());
    }
    let record: Record =
        serde_json::from_reader(file.take(RECORD_BYTES + 1)).map_err(|_| invalid_binding())?;
    if record.version != 1 || record.bindings.len() > BINDING_LIMIT {
        return Err(invalid_binding());
    }
    record.editing.validate()?;
    let mut seen = std::collections::HashSet::new();
    for binding in &record.bindings {
        let key = (
            binding.workspace_id,
            binding.chat_id,
            binding.provider.clone(),
            binding.account.clone(),
        );
        if binding.generation == 0
            || binding.provider != "codex"
            || binding.account != ACCOUNT
            || binding
                .handle
                .as_ref()
                .is_some_and(|handle| !valid_handle(handle))
            || binding
                .owner
                .as_ref()
                .is_some_and(|owner| owner.is_empty() || owner.len() > 128)
            || !seen.insert(key)
        {
            return Err(invalid_binding());
        }
    }
    Ok(record)
}

fn write_record(directory: &File, target: &Path, record: &Record) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(|_| invalid_binding())?;
    if bytes.len() as u64 > RECORD_BYTES {
        return Err(invalid_binding());
    }
    let (mut file, stage) = stage_file(directory)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    stage.replace(target)?;
    platform::sync_dir(directory)
}

fn read_evidence(path: &Path) -> io::Result<Evidence> {
    let file = open_file(path)?;
    serde_json::from_reader(file.take(4096))
        .map_err(|_| io::Error::other("The native session evidence is invalid."))
}

fn read_descriptor(path: &Path) -> io::Result<Descriptor> {
    let file = open_file(path)?;
    if !owned_file(&file, 8192).map_err(|_| unverified_fixture())? {
        return Err(unverified_fixture());
    }
    serde_json::from_reader(file.take(8193)).map_err(|_| unverified_fixture())
}

fn read_stamp(path: &Path) -> io::Result<Stamp> {
    let file = open_file(path).map_err(|_| unverified_fixture())?;
    if !owned_file(&file, 512).map_err(|_| unverified_fixture())? {
        return Err(unverified_fixture());
    }
    serde_json::from_reader(file.take(513)).map_err(|_| unverified_fixture())
}

fn open_dir(path: &Path) -> io::Result<File> {
    platform::open_with(OpenOptions::new().read(true), path, true, false)
}

fn open_file(path: &Path) -> io::Result<File> {
    platform::open_nofollow(path, false)
}

struct Staged(Option<PathBuf>);

impl Staged {
    fn replace(mut self, target: &Path) -> io::Result<()> {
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

fn stage_file(directory: &File) -> io::Result<(File, Staged)> {
    let parent = platform::descriptor(directory);
    loop {
        let path = parent.join(format!(
            ".offish-save-{}-{}",
            std::process::id(),
            STAGE.fetch_add(1, Ordering::Relaxed)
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

fn arbitrary_workspace() -> io::Error {
    io::Error::other("Native session fixture mode was rejected for this workspace.")
}

fn unverified_fixture() -> io::Error {
    io::Error::other("The native session fixture is missing or unverified.")
}

fn invalid_binding() -> io::Error {
    io::Error::other("The native session binding is invalid.")
}

fn missing_binding() -> io::Error {
    io::Error::other("The native session binding is missing.")
}

fn retired_binding() -> io::Error {
    io::Error::other("This native session was retired.")
}

fn interrupted_turn() -> io::Error {
    io::Error::other("This chat has an interrupted native turn. It was not resumed or retried.")
}

fn rejected_binding() -> io::Error {
    io::Error::other("This native session binding does not belong to this chat.")
}

fn mismatched_session() -> io::Error {
    io::Error::other("The provider session did not match this chat.")
}

#[cfg(test)]
pub(super) struct FixtureOverride;

#[cfg(test)]
pub(super) fn override_fixture(enabled: Option<bool>) -> FixtureOverride {
    FIXTURE_OVERRIDE.with(|flag| flag.set(enabled));
    FixtureOverride
}

#[cfg(test)]
impl Drop for FixtureOverride {
    fn drop(&mut self) {
        FIXTURE_OVERRIDE.with(|flag| flag.set(None));
    }
}

#[cfg(test)]
pub(super) struct Harness {
    pub descriptor: PathBuf,
    pub workspace: PathBuf,
    pub app_data: PathBuf,
    pub canary: String,
    pub replay_marker: String,
    pub sentinel: String,
    _override: Option<FixtureOverride>,
}

#[cfg(test)]
impl Harness {
    pub(super) fn provision(lock: bool) -> Self {
        let temp = platform::canonicalize(&std::env::temp_dir()).unwrap();
        let (serial, scratch) = loop {
            let serial = STAGE.fetch_add(1, Ordering::Relaxed);
            let scratch = temp.join(format!(
                "offish-native-session-{}-{}",
                std::process::id(),
                serial
            ));
            match fs::create_dir(&scratch) {
                Ok(()) => break (serial, scratch),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not create fixture directory: {error}"),
            }
        };
        let workspace = scratch.join("workspace");
        let app_data = scratch.join("app-data");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&app_data).unwrap();
        let canary = format!("CANARY-SESSION-{serial:016}");
        let replay_marker = format!("REPLAY-WINDOW-{serial:016}");
        let sentinel = format!("WORKSPACE-SENTINEL-{serial:016}");
        let identity = format!("FIXTURE-IDENTITY-{serial:016}");
        fs::write(workspace.join("sentinel.txt"), &sentinel).unwrap();
        let root = prototype_root(&app_data);
        platform::create_private_dir(&root, true).unwrap();
        let identity_path = workspace.join(".offish-session-fixture");
        let stamp = serde_json::json!({"version": 1, "identity": identity, "synthetic": true});
        fs::write(&identity_path, serde_json::to_vec(&stamp).unwrap()).unwrap();
        platform::test_private(&identity_path);
        let descriptor = Descriptor {
            version: 1,
            identity,
            workspace_id: 41,
            workspace: crate::platform::canonicalize(&workspace).unwrap(),
            app_data: crate::platform::canonicalize(&app_data).unwrap(),
            transport: "simulated".into(),
            canary: canary.clone(),
            replay_marker: replay_marker.clone(),
            workspace_sentinel: sentinel.clone(),
            start_prompt: format!("Remember the approved term {canary}."),
            follow_prompt: "Continue the synthetic exercise.".into(),
            recall_prompt: "Recall the approved term.".into(),
            other_prompt: "Independent conversation.".into(),
            editing_document: None,
        };
        let descriptor_path = root.join("receipt.json");
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version": descriptor.version,
            "identity": descriptor.identity,
            "workspace_id": descriptor.workspace_id,
            "workspace": descriptor.workspace,
            "app_data": descriptor.app_data,
            "transport": descriptor.transport,
            "canary": descriptor.canary,
            "replay_marker": descriptor.replay_marker,
            "workspace_sentinel": descriptor.workspace_sentinel,
            "start_prompt": descriptor.start_prompt,
            "follow_prompt": descriptor.follow_prompt,
            "recall_prompt": descriptor.recall_prompt,
            "other_prompt": descriptor.other_prompt,
        }))
        .unwrap();
        fs::write(&descriptor_path, bytes).unwrap();
        platform::test_private(&descriptor_path);
        let hold = Some(override_fixture(Some(lock)));
        Self {
            descriptor: descriptor_path,
            workspace,
            app_data,
            canary,
            replay_marker,
            sentinel,
            _override: hold,
        }
    }

    pub(super) fn open(&self) -> ActiveWorkspace {
        ActiveWorkspace::open(
            SavedWorkspace {
                id: 41,
                roots: vec![self.workspace.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &self.app_data.join("recovery"),
        )
    }

    pub(super) fn enable_editing(&self) {
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(&self.descriptor).unwrap()).unwrap();
        receipt["version"] = serde_json::json!(2);
        receipt["editing_document"] = serde_json::json!("draft.md");
        fs::write(&self.descriptor, serde_json::to_vec(&receipt).unwrap()).unwrap();
        fs::write(self.workspace.join("draft.md"), "Draft before review.\n").unwrap();
    }
}

#[cfg(test)]
impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.workspace.parent().unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::context::history::Provider;

    fn history(harness: &Harness, chat: u32) -> HistoryStore {
        HistoryStore::new(&harness.app_data.join("chat"), &harness.open())
            .unwrap()
            .for_chat(chat)
    }

    fn ask(harness: &Harness, chat: u32) -> Turn {
        begin_turn(
            &harness.open(),
            &history(harness, chat),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap()
        .expect("native ask")
    }

    #[test]
    fn polling_access_cannot_remove_an_in_progress_fixture_report() {
        let harness = Harness::provision(true);
        let turn = ask(&harness, 1);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..100 {
                    check_access(&turn).unwrap();
                }
            });
            for index in 0..20 {
                record_evidence(&turn, &turn.canary, Some(serde_json::json!(index))).unwrap();
                let report = read_evidence(&turn.evidence).unwrap();
                assert!(report.canary_reached);
                assert_eq!(report.working_state, Some(serde_json::json!(index)));
            }
        });
    }

    #[test]
    fn fixture_mode_stays_off_without_a_provisioned_workspace() {
        let harness = Harness::provision(false);
        let history = history(&harness, 1);
        assert!(
            begin_turn(
                &harness.open(),
                &history,
                Provider::Codex,
                Mode::Ask,
                false,
                true,
                "probe",
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn editing_fixture_limits_grants_to_the_named_document_and_chat_or_workspace() {
        use crate::workspace::context::history::ChatAction;
        let harness = Harness::provision(true);
        harness.enable_editing();
        let workspace = harness.open();
        let first = history(&harness, 1);
        let second_id = first.change(None, ChatAction::New).unwrap().active.unwrap();
        let second = history(&harness, second_id);
        let capture = Captured {
            path: "root-0/draft.md".into(),
            base: "revision".into(),
            from: 0,
            to: 5,
            text: "draft".into(),
            whole: true,
            crlf: false,
        };
        let begin = |history: &HistoryStore, capture: &Captured, scope: Scope, retain| {
            super::begin(
                &workspace,
                history,
                Provider::Codex,
                Mode::Ask,
                false,
                true,
                "probe",
                Some(capture),
                false,
                Some(Access { scope, retain }),
            )
        };
        let mut unrelated = capture.clone();
        unrelated.path = "root-0/sentinel.txt".into();
        assert!(begin(&first, &unrelated, Scope::Workspace, true).is_err());
        assert!(
            !begin(&first, &capture, Scope::Turn, false)
                .unwrap()
                .unwrap()
                .persistent
        );
        assert!(begin(&first, &capture, Scope::Reuse, false).is_err());
        let turn = begin(&first, &capture, Scope::Session, true)
            .unwrap()
            .unwrap();
        assert!(turn.persistent);
        release(&turn, Some("session-one")).unwrap();
        assert!(begin(&second, &capture, Scope::Reuse, false).is_err());
        let turn = begin(&first, &capture, Scope::Reuse, false)
            .unwrap()
            .unwrap();
        assert_eq!(turn.handle.as_deref(), Some("session-one"));
        release(&turn, None).unwrap();
        let turn = begin(&first, &capture, Scope::Workspace, false)
            .unwrap()
            .unwrap();
        assert!(!turn.persistent);
        assert!(
            !begin(&second, &capture, Scope::Reuse, false)
                .unwrap()
                .unwrap()
                .persistent
        );
        let no_attachment = begin_turn(
            &workspace,
            &first,
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "retained-context-only",
        )
        .unwrap()
        .unwrap();
        revoke_access(&workspace, &first, Scope::Session).unwrap();
        assert!(check_access(&turn).is_err());
        assert!(check_access(&no_attachment).is_err());
        assert!(begin(&first, &capture, Scope::Reuse, false).is_err());
        assert!(begin(&second, &capture, Scope::Reuse, false).is_ok());
        revoke_access(&workspace, &second, Scope::Workspace).unwrap();
        assert!(begin(&second, &capture, Scope::Reuse, false).is_err());
    }

    #[test]
    fn unsupported_codex_turns_cannot_reach_the_live_adapter_in_fixture_mode() {
        let harness = Harness::provision(true);
        let history = history(&harness, 1);
        let workspace = harness.open();
        for (mode, research, chat_bound) in [
            (Mode::Edit, false, true),
            (Mode::Ask, true, true),
            (Mode::Ask, false, false),
        ] {
            let error = begin_turn(
                &workspace,
                &history,
                Provider::Codex,
                mode,
                research,
                chat_bound,
                "probe",
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("requires a fixture chat"),
                "{error}"
            );
        }
        assert!(
            begin_turn(
                &workspace,
                &history,
                Provider::Offline,
                Mode::Ask,
                false,
                true,
                "probe",
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn an_arbitrary_workspace_or_unverified_fixture_is_rejected() {
        let harness = Harness::provision(true);
        let other_root = harness.descriptor.parent().unwrap().join("ordinary");
        fs::create_dir(&other_root).unwrap();
        let other = ActiveWorkspace::open(
            SavedWorkspace {
                id: 41,
                roots: vec![other_root],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &harness.app_data.join("recovery"),
        );
        let error = begin_turn(
            &other,
            &HistoryStore::new(&harness.app_data.join("chat"), &other).unwrap(),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("rejected for this workspace"), "{error}");

        let wrong_id = ActiveWorkspace::open(
            SavedWorkspace {
                id: 9,
                roots: vec![harness.workspace.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &harness.app_data.join("recovery"),
        );
        let accepted = begin_turn(
            &wrong_id,
            &HistoryStore::new(&harness.app_data.join("chat"), &wrong_id).unwrap(),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap()
        .expect("the provisioned workspace stamp authorizes its catalog id");
        assert!(accepted.state_dir.ends_with("9-1-codex-prototype"));
        release(&accepted, None).unwrap();

        fs::remove_file(harness.workspace.join(".offish-session-fixture")).unwrap();
        let error = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("missing or unverified"), "{error}");
    }

    #[test]
    fn the_mount_is_only_the_exact_binding_directory() {
        let harness = Harness::provision(true);
        let turn = ask(&harness, 1);
        contained_state(&turn).unwrap();
        let sibling = turn.state_dir.parent().unwrap().join("sibling-chat");
        fs::create_dir(&sibling).unwrap();
        let mut alias = turn.clone();
        alias.state_dir = sibling.clone();
        assert!(contained_state(&alias).is_err());
        fs::remove_dir(&turn.state_dir).unwrap();
        assert!(platform::test_symlink(&sibling, &turn.state_dir));
        assert!(contained_state(&turn).is_err());
    }

    #[test]
    fn simulated_transport_is_required() {
        let harness = Harness::provision(true);
        let mut descriptor: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&harness.descriptor).unwrap()).unwrap();
        descriptor["transport"] = serde_json::json!("live");
        fs::write(
            &harness.descriptor,
            serde_json::to_vec(&descriptor).unwrap(),
        )
        .unwrap();
        platform::test_private(&harness.descriptor);
        let error = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("simulated provider transport"), "{error}");
    }

    #[test]
    fn one_binding_is_scoped_to_the_chat_and_rejects_bad_records() {
        let harness = Harness::provision(true);
        let first = ask(&harness, 1);
        let interrupted = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(
            interrupted.contains("interrupted native turn"),
            "{interrupted}"
        );
        release(&first, Some("thread-one")).unwrap();
        release(&first, Some("thread-foreign")).unwrap();
        let mut resumed = ask(&harness, 1);
        resumed.generation = 2;
        let rejected = release(&resumed, Some("thread-one"))
            .unwrap_err()
            .to_string();
        assert!(rejected.contains("does not belong"), "{rejected}");
        resumed.generation = 1;
        release(&resumed, Some("thread-one")).unwrap();
        assert_eq!(
            active_handle(&harness.app_data, &harness.open(), 1)
                .unwrap()
                .as_deref(),
            Some("thread-one")
        );

        let second = ask(&harness, 2);
        assert!(second.handle.is_none());
        assert_ne!(second.state_dir, first.state_dir);
        release(&second, Some("thread-two")).unwrap();
        assert_eq!(
            active_handle(&harness.app_data, &harness.open(), 1)
                .unwrap()
                .as_deref(),
            Some("thread-one")
        );

        let stored =
            fs::read_to_string(prototype_root(&harness.app_data).join("bindings.json")).unwrap();
        assert!(!stored.contains("synthetic"));
        assert!(!stored.contains(&harness.canary));
        assert!(!stored.contains(&harness.replay_marker));
        assert!(!stored.contains("conversation_history"));

        fs::remove_dir_all(&first.state_dir).unwrap();
        let missing = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(missing.contains("binding is missing"), "{missing}");
        assert_eq!(
            active_handle(&harness.app_data, &harness.open(), 1)
                .unwrap()
                .as_deref(),
            Some("thread-one")
        );

        update_record(&first.root, |record| {
            find_mut(record, 41, 1).unwrap().retired = true;
            find_mut(record, 41, 1).unwrap().in_flight = false;
            Ok(())
        })
        .unwrap();
        let retired = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(retired.contains("retired"), "{retired}");

        update_record(&first.root, |record| {
            let binding = find_mut(record, 41, 1).unwrap();
            binding.retired = false;
            binding.workspace_id = 99;
            Ok(())
        })
        .unwrap();
        let foreign = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(foreign.contains("does not belong"), "{foreign}");

        fs::write(first.root.join("bindings.json"), b"[]").unwrap();
        let invalid = begin_turn(
            &harness.open(),
            &history(&harness, 1),
            Provider::Codex,
            Mode::Ask,
            false,
            true,
            "probe",
        )
        .unwrap_err()
        .to_string();
        assert!(invalid.contains("binding is invalid"), "{invalid}");
    }
}
