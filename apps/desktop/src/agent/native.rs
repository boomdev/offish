//! Fixture-only native session bindings. Offish stores the opaque handle.
//! The Codex adapter owns the provider protocol.

use super::{Mode, Provider};
use crate::{
    workspace::context::history::HistoryStore,
    workspaces::{ActiveWorkspace, SavedWorkspace},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const RECORD_BYTES: u64 = 64 * 1024;
const BINDING_LIMIT: usize = 32;
const ACCOUNT: &str = "prototype";
static STAGE: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
static FIXTURE_OVERRIDE: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
#[cfg(test)]
static FIXTURE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    bindings: Vec<Binding>,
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
    owner: Option<String>,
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
}

#[derive(Serialize, Deserialize)]
struct Evidence {
    canary_reached: bool,
    replay_marker_reached: bool,
    history_field: bool,
    workspace_sentinel_reached: bool,
}

struct Fixture {
    descriptor: Descriptor,
    root: PathBuf,
}

pub(super) fn begin_turn(
    workspace: &ActiveWorkspace,
    history: &HistoryStore,
    provider: Provider,
    mode: Mode,
    researching: bool,
    chat_bound: bool,
    turn_id: &str,
) -> io::Result<Option<Turn>> {
    if provider != Provider::Codex || !fixture_switch() {
        return Ok(None);
    }
    #[cfg(not(any(test, debug_assertions)))]
    {
        let _ = (workspace, history, mode, researching, chat_bound, turn_id);
        Err(unverified_fixture())
    }
    #[cfg(any(test, debug_assertions))]
    {
        if mode != Mode::Ask || researching || !chat_bound {
            return Err(io::Error::other(
                "The native session fixture supports only ordinary Ask in a fixture chat.",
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
        acquire(&fixture, workspace.record.id, history.chat_id(), turn_id)
    }
}

pub(super) fn release(turn: &Turn, bound: Option<&str>) -> io::Result<()> {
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
        if let Some(handle) = bound {
            if binding
                .handle
                .as_deref()
                .is_some_and(|current| current != handle)
            {
                return Err(mismatched_session());
            }
            binding.handle = Some(handle.to_owned());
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
    let workspace_root = requested
        .workspace
        .canonicalize()
        .map_err(|_| arbitrary_workspace())?;
    let app_data = requested
        .app_data
        .canonicalize()
        .map_err(|_| unverified_fixture())?;
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: requested.workspace_id,
            roots: vec![workspace_root],
            custom_name: None,
            retired_root_ids: Default::default(),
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
        _ => {
            return Err(io::Error::other(
                "The native session fixture role is invalid.",
            ));
        }
    };
    let mut conversation = super::Conversation::default();
    let prepared = conversation.prepare_in_chat(
        &workspace,
        &[app_data.clone()],
        super::Request {
            provider: Provider::Codex,
            prompt,
            selection: None,
            folder: None,
            mode: Mode::Ask,
            settings: super::codex::Settings::default(),
            mentions: Vec::new(),
            inline: Vec::new(),
            research: None,
        },
        &history,
    )?;
    let accounts = super::codex::auth::AccountStore::new(app_data.join("siwc"));
    let message = conversation.approve_with_account(
        &prepared.id,
        &workspace,
        &[app_data.clone()],
        &history,
        Some(&accounts),
    )?;
    let message = loop {
        match conversation.poll(&message.id, &workspace, &[app_data.clone()], &history)? {
            super::Update::Waiting | super::Update::Delta { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            super::Update::Done { message, .. } => break message,
            super::Update::Failed { error, .. } => return Err(io::Error::other(error)),
            super::Update::Revoked => {
                return Err(io::Error::other("The native session turn was revoked."));
            }
        }
    };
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
        Ok(find(&record, workspace.record.id, chat_id).and_then(|binding| binding.handle.clone()))
    }
}

#[cfg(any(test, debug_assertions))]
fn acquire(
    fixture: &Fixture,
    workspace_id: u64,
    chat_id: u32,
    turn_id: &str,
) -> io::Result<Option<Turn>> {
    let root = fixture.root.clone();
    let state_dir = state_dir(&root, workspace_id, chat_id);
    let turn = update_record(&root, |record| {
        if record.bindings.len() > BINDING_LIMIT {
            return Err(invalid_binding());
        }
        if record
            .bindings
            .iter()
            .any(|binding| binding.chat_id == chat_id && binding.workspace_id != workspace_id)
        {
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
            owner: Some(turn_id.to_owned()),
        };
        record.bindings.push(binding.clone());
        Ok(binding)
    })?;
    if turn.handle.is_none() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&state_dir)?;
    }
    let profile = root.parent().ok_or_else(unverified_fixture)?.to_path_buf();
    let owned = Turn {
        evidence: root.join("evidence.json"),
        root,
        workspace_root: fixture.descriptor.workspace.clone(),
        workspace_id,
        chat_id,
        generation: turn.generation,
        handle: turn.handle,
        state_dir,
        profile,
        owner: turn_id.to_owned(),
        canary: fixture.descriptor.canary.clone(),
        replay_marker: fixture.descriptor.replay_marker.clone(),
        recall_prompt: fixture.descriptor.recall_prompt.clone(),
    };
    contained_state(&owned)?;
    Ok(Some(owned))
}

pub(super) fn record_evidence(turn: &Turn, body: &str) -> io::Result<()> {
    let evidence = Evidence {
        canary_reached: body.contains(&turn.canary),
        replay_marker_reached: body.contains(&turn.replay_marker),
        history_field: body.contains("\"conversation_history\""),
        workspace_sentinel_reached: false,
    };
    let reached = read_descriptor(&turn.root.join("receipt.json"))
        .ok()
        .is_some_and(|descriptor| body.contains(&descriptor.workspace_sentinel));
    let evidence = Evidence {
        workspace_sentinel_reached: reached,
        ..evidence
    };
    let bytes = serde_json::to_vec(&evidence).map_err(|_| invalid_binding())?;
    let directory = open_dir(&turn.root)?;
    let (mut file, stage) = stage_file(&directory)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    stage.replace(&turn.evidence)?;
    directory.sync_all()?;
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
    if descriptor.version != 1 || descriptor.transport != "simulated" {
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
    root.canonicalize().map_err(|_| arbitrary_workspace())
}

pub(super) fn fixture_switch() -> bool {
    #[cfg(test)]
    if let Some(enabled) = FIXTURE_OVERRIDE.lock().ok().and_then(|guard| *guard) {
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
    let metadata = fs::symlink_metadata(&actual)?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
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
            std::path::Component::RootDir => resolved.push("/"),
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
    let directory = lock_root(root)?;
    let target = descriptor(&directory).join("bindings.json");
    let mut record = read_record(&target)?;
    let result = update(&mut record)?;
    write_record(&directory, &target, &record)?;
    Ok(result)
}

fn lock_root(root: &Path) -> io::Result<File> {
    DirBuilder::new().recursive(true).mode(0o700).create(root)?;
    let directory = open_dir(root)?;
    let metadata = directory.metadata()?;
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
        return Err(invalid_binding());
    }
    directory.lock().map_err(|_| invalid_binding())?;
    if let Ok(entries) = fs::read_dir(descriptor(&directory)) {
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
    Ok(directory)
}

fn read_record(target: &Path) -> io::Result<Record> {
    let file = match open_file(target) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Record {
                version: 1,
                bindings: Vec::new(),
            });
        }
        Err(_) => return Err(invalid_binding()),
    };
    let metadata = file.metadata().map_err(|_| invalid_binding())?;
    if !metadata.is_file()
        || metadata.len() > RECORD_BYTES
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1
    {
        return Err(invalid_binding());
    }
    let record: Record =
        serde_json::from_reader(file.take(RECORD_BYTES + 1)).map_err(|_| invalid_binding())?;
    if record.version != 1 || record.bindings.len() > BINDING_LIMIT {
        return Err(invalid_binding());
    }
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
    directory.sync_all()
}

fn read_evidence(path: &Path) -> io::Result<Evidence> {
    let file = open_file(path)?;
    serde_json::from_reader(file.take(4096))
        .map_err(|_| io::Error::other("The native session evidence is invalid."))
}

fn read_descriptor(path: &Path) -> io::Result<Descriptor> {
    let file = open_file(path)?;
    let metadata = file.metadata().map_err(|_| unverified_fixture())?;
    if !metadata.is_file()
        || metadata.len() > 8192
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1
    {
        return Err(unverified_fixture());
    }
    serde_json::from_reader(file.take(8193)).map_err(|_| unverified_fixture())
}

fn read_stamp(path: &Path) -> io::Result<Stamp> {
    let file = open_file(path).map_err(|_| unverified_fixture())?;
    let metadata = file.metadata().map_err(|_| unverified_fixture())?;
    if !metadata.is_file()
        || metadata.len() > 512
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.nlink() != 1
    {
        return Err(unverified_fixture());
    }
    serde_json::from_reader(file.take(513)).map_err(|_| unverified_fixture())
}

fn open_dir(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(path)
}

fn open_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn descriptor(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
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
    let parent = descriptor(directory);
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
pub(super) struct FixtureOverride {
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
pub(super) fn override_fixture(enabled: Option<bool>) -> FixtureOverride {
    let guard = FIXTURE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    *FIXTURE_OVERRIDE
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = enabled;
    FixtureOverride { _guard: guard }
}

#[cfg(test)]
impl Drop for FixtureOverride {
    fn drop(&mut self) {
        *FIXTURE_OVERRIDE.lock().expect("fixture path") = None;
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
        let serial = STAGE.fetch_add(1, Ordering::Relaxed);
        let scratch = std::env::temp_dir().join(format!(
            "offish-native-session-{}-{}",
            std::process::id(),
            serial
        ));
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
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)
            .unwrap();
        let identity_path = workspace.join(".offish-session-fixture");
        let stamp = serde_json::json!({"version": 1, "identity": identity, "synthetic": true});
        fs::write(&identity_path, serde_json::to_vec(&stamp).unwrap()).unwrap();
        fs::set_permissions(&identity_path, fs::Permissions::from_mode(0o600)).unwrap();
        let descriptor = Descriptor {
            version: 1,
            identity,
            workspace_id: 41,
            workspace: workspace.canonicalize().unwrap(),
            app_data: app_data.canonicalize().unwrap(),
            transport: "simulated".into(),
            canary: canary.clone(),
            replay_marker: replay_marker.clone(),
            workspace_sentinel: sentinel.clone(),
            start_prompt: format!("Remember the approved term {canary}."),
            follow_prompt: "Continue the synthetic exercise.".into(),
            recall_prompt: "Recall the approved term.".into(),
            other_prompt: "Independent conversation.".into(),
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
        fs::set_permissions(&descriptor_path, fs::Permissions::from_mode(0o600)).unwrap();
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
            },
            &self.app_data.join("recovery"),
        )
    }
}

#[cfg(test)]
impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.descriptor.parent().unwrap());
    }
}

#[cfg(test)]
use std::os::unix::fs::PermissionsExt;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::context::history::Provider;
    use std::os::unix::fs::PermissionsExt;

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
            assert!(error.to_string().contains("only ordinary Ask"), "{error}");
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
        std::os::unix::fs::symlink(&sibling, &turn.state_dir).unwrap();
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
        fs::set_permissions(&harness.descriptor, fs::Permissions::from_mode(0o600)).unwrap();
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
