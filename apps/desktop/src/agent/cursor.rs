//! Approved turns through the Cursor CLI. The CLI sees an empty directory and
//! the text Offish already approved. It does not see the workspace.

pub mod auth;
#[cfg(windows)]
mod windows;

use super::{
    Adapter, Event, Mode, ProviderContext, REPLACEMENT_BYTES,
    codex::{self, Settings},
    creation,
};
use crate::markdown::SourceEdit;
use auth::Material;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const VERSION: &str = "2026.12.04-3564be9";
const PERMISSIONS: &str = r#"{"permissions":{"allow":[],"deny":["Shell(*)","Read(*)","Write(*)","WebFetch(*)","Mcp(*:*)"]}}"#;
const SANDBOX_HOME: &str = "/tmp/offish";

pub fn check_runtime() -> io::Result<()> {
    let binary = binary()?;
    let stop = AtomicBool::new(false);
    verify_version(&binary, &stop)
}

#[derive(Serialize)]
pub struct ModelChoice {
    model: String,
    name: String,
    efforts: Vec<String>,
    default_effort: Option<String>,
    fast: bool,
}

#[derive(Serialize)]
pub struct ModelCatalog {
    models: Vec<ModelChoice>,
    account_specific: bool,
}

pub fn models(accounts: &auth::AccountStore) -> io::Result<ModelCatalog> {
    let material = accounts.material()?;
    let binary = binary()?;
    let stop = AtomicBool::new(false);
    verify_version(&binary, &stop)?;
    let home = tempfile_home()?;
    let output = run(
        &binary,
        &home,
        &material,
        &Run::Models,
        &stop,
        Instant::now() + Duration::from_secs(20),
    )?;
    let _ = accounts.store_rotation(&material.refresh, &output.access, &output.refresh);
    if output.code != 0 {
        return Err(io::Error::other(failure_text(
            &output.stderr,
            &material.token,
            "Cursor could not list models for this account.",
        )));
    }
    let models = parse_models(&output.lines.join("\n"));
    if models.is_empty() {
        return Err(io::Error::other(
            "Cursor did not list any models for this account.",
        ));
    }
    Ok(ModelCatalog {
        models,
        account_specific: true,
    })
}

pub(super) struct Cursor(pub auth::AccountStore);

impl Adapter for Cursor {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let input = TurnInput {
            prompt: context.prompt.to_owned(),
            followup: context.followup.to_vec(),
            document: context.selection.map(|selection| selection.text.clone()),
            document_scope: context.selection.map(|selection| {
                match (selection.whole, context.mode) {
                    (false, _) => "selection",
                    (true, Mode::Ask) => "whole document",
                    (true, Mode::Edit) => "whole editable body",
                }
                .to_owned()
            }),
            folder: context.creation_folder.map(|folder| folder.label.clone()),
            files: serde_json::to_value(context.files).unwrap_or(json!([])),
            mode: context.mode,
            settings: context.settings.clone(),
            research: context.research.clone(),
            selection: context.selection.map(|selection| SelectionSnap {
                from: selection.from,
                to: selection.to,
                text: selection.text.clone(),
                crlf: selection.crlf,
            }),
            session_home: context.session_home.map(Path::to_owned),
        };
        let store = self.0.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (send, events) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| {
                let reply = execute(&store, &input, &worker_stop, &mut |text| {
                    if !text.is_empty() {
                        let _ = send.send(Event::Text(text.to_owned()));
                    }
                })?;
                if contains_secret(&reply, &store) {
                    return Err(io::Error::other(
                        "Cursor returned a reply Offish could not show.",
                    ));
                }
                let text = codex::reply_text(input.mode, reply.requires_edit, reply.summary);
                send.send(Event::Answer(text)).map_err(|_| cancelled())?;
                let capture = input.research.as_ref().and_then(|grant| {
                    grant.lock().ok().and_then(|grant| {
                        grant.capture.as_ref().map(|capture| Chosen {
                            id: capture.id.clone(),
                            from: capture.from,
                            to: capture.to,
                            text: capture.text.clone(),
                            crlf: capture.crlf,
                        })
                    })
                });
                let event = proposal(
                    input.mode,
                    input.selection.as_ref(),
                    reply.replacement,
                    reply.create,
                    capture,
                    reply.capture_id,
                )?;
                send.send(event).map_err(|_| cancelled())
            })();
            if let Err(error) = result {
                let _ = send.send(Event::Failed(error.to_string()));
            }
        });
        Box::new(Events { events, stop })
    }
}

struct Events {
    events: mpsc::Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Iterator for Events {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => Some(Event::Pending),
            Err(mpsc::TryRecvError::Disconnected) => None,
        }
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct TurnInput {
    prompt: String,
    followup: Vec<crate::workspace::context::history::FollowUp>,
    document: Option<String>,
    document_scope: Option<String>,
    folder: Option<String>,
    files: Value,
    mode: Mode,
    settings: Settings,
    research: Option<Arc<Mutex<crate::workspace::research::Grant>>>,
    selection: Option<SelectionSnap>,
    session_home: Option<PathBuf>,
}

struct SelectionSnap {
    from: usize,
    to: usize,
    text: String,
    crlf: bool,
}

struct Chosen {
    id: String,
    from: usize,
    to: usize,
    text: String,
    crlf: bool,
}

struct Reply {
    summary: String,
    requires_edit: Option<bool>,
    replacement: Option<String>,
    create: Option<creation::Candidate>,
    capture_id: Option<String>,
    research: Option<ResearchRequest>,
}

enum Run {
    Version,
    Models,
    Prompt {
        model: Option<String>,
        resume: Option<String>,
        prompt: String,
    },
}

struct RunOutput {
    lines: Vec<String>,
    code: i32,
    stderr: String,
    access: String,
    refresh: String,
}

fn execute(
    store: &auth::AccountStore,
    input: &TurnInput,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(&str),
) -> io::Result<Reply> {
    let binary = binary()?;
    verify_version(&binary, stop)?;
    let material = store.material()?;
    let home = input
        .session_home
        .clone()
        .ok_or_else(|| io::Error::other("Cursor has no private session directory."))?;
    platform_home(&home)?;
    let resume = load_session(&home, &material.subject)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let first = turn(
        store,
        &binary,
        &home,
        &material,
        input,
        resume.clone(),
        stop,
        deadline,
        progress,
    );
    if first.is_err() && resume.is_some() && !stop.load(Ordering::Acquire) {
        clear_session(&home)?;
        return turn(
            store, &binary, &home, &material, input, None, stop, deadline, progress,
        );
    }
    first
}

fn turn(
    store: &auth::AccountStore,
    binary: &Path,
    home: &Path,
    material: &Material,
    input: &TurnInput,
    resume: Option<String>,
    stop: &AtomicBool,
    deadline: Instant,
    progress: &mut dyn FnMut(&str),
) -> io::Result<Reply> {
    let find_target = input
        .research
        .as_ref()
        .and_then(|grant| grant.lock().ok())
        .is_some_and(|grant| grant.find_target);
    let include_history = resume.is_none();
    let mut resume = resume;
    let mut notes = Vec::new();
    for step in 0..6 {
        check(stop, deadline)?;
        let prompt = prompt_for(input, include_history && step == 0, find_target, &notes);
        let model = model_argument(&input.settings)?;
        let output = run(
            binary,
            home,
            material,
            &Run::Prompt {
                model,
                resume: resume.clone(),
                prompt,
            },
            stop,
            deadline,
        )?;
        let _ = store.store_rotation(&material.refresh, &output.access, &output.refresh);
        if let Some(session) = session_from(&output.lines) {
            save_session(home, &material.subject, &session)?;
            resume = Some(session);
        }
        if output.code != 0 {
            return Err(io::Error::other(failure_text(
                &output.stderr,
                &material.token,
                "Cursor stopped before it answered.",
            )));
        }
        if output
            .lines
            .iter()
            .any(|line| line.contains("\"tool_call\""))
        {
            return Err(io::Error::other(
                "Cursor tried to use a tool. Offish only sends approved text.",
            ));
        }
        let text = answer_text(&output.lines)
            .ok_or_else(|| io::Error::other("Cursor stopped before it answered."))?;
        if text.contains(&material.token) {
            return Err(io::Error::other(
                "Cursor returned a reply Offish could not show.",
            ));
        }
        let parsed = interpret(&text, input.mode, find_target)?;
        if let Some(note) = research_note(input, &parsed, step, stop, deadline)? {
            progress("Searching the approved scope. ");
            notes.push(note);
            continue;
        }
        return Ok(parsed);
    }
    Err(io::Error::other("The research budget is exhausted."))
}

fn research_note(
    input: &TurnInput,
    reply: &Reply,
    step: usize,
    stop: &AtomicBool,
    deadline: Instant,
) -> io::Result<Option<String>> {
    let Some(request) = reply.research.as_ref() else {
        return Ok(None);
    };
    let Some(grant) = input.research.as_ref() else {
        return Err(io::Error::other(
            "Cursor asked to search without an approved scope.",
        ));
    };
    let mut grant = grant
        .lock()
        .map_err(|_| io::Error::other("The research grant has expired."))?;
    let call = format!("cursor-{step}");
    let text = match request.tool.as_str() {
        "search_text" => {
            let query = request.query.as_deref().ok_or_else(|| {
                io::Error::other("Cursor requested a capability outside this conversation.")
            })?;
            grant.search(&call, query, stop, deadline)
        }
        "read_excerpt" => {
            let path = request.path.as_deref().unwrap_or("");
            let start = request.start_line.ok_or_else(|| {
                io::Error::other("Cursor requested a capability outside this conversation.")
            })?;
            let end = request.end_line.ok_or_else(|| {
                io::Error::other("Cursor requested a capability outside this conversation.")
            })?;
            grant.read(&call, path, start, end, stop, deadline)
        }
        _ => {
            return Err(io::Error::other(
                "Cursor requested a capability outside this conversation.",
            ));
        }
    }?;
    Ok(Some(text))
}

struct ResearchRequest {
    tool: String,
    query: Option<String>,
    path: Option<String>,
    start_line: Option<usize>,
    end_line: Option<usize>,
}

fn interpret(text: &str, mode: Mode, find_target: bool) -> io::Result<Reply> {
    let trimmed = strip_fence(text);
    let parsed = serde_json::from_str::<Value>(trimmed).ok();
    let Some(value) = parsed.filter(|value| value.is_object()) else {
        if mode == Mode::Ask
            && !find_target
            && !trimmed.starts_with('{')
            && trimmed.len() <= 32 * 1024
        {
            return Ok(Reply {
                summary: trimmed.to_owned(),
                requires_edit: Some(false),
                replacement: None,
                create: None,
                capture_id: None,
                research: None,
            });
        }
        return Err(io::Error::other(
            "Cursor did not return the expected reply.",
        ));
    };
    if value.get("summary").is_none() {
        if let Some(research) = value.get("research").filter(|item| item.is_object()) {
            return Ok(Reply {
                summary: String::new(),
                requires_edit: None,
                replacement: None,
                create: None,
                capture_id: None,
                research: Some(ResearchRequest {
                    tool: research
                        .get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    query: research
                        .get("query")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    path: research
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    start_line: research
                        .get("start_line")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize),
                    end_line: research
                        .get("end_line")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize),
                }),
            });
        }
    }
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .filter(|text| text.len() <= 32 * 1024)
        .ok_or_else(|| io::Error::other("Cursor did not return the expected reply."))?
        .to_owned();
    let replacement = match value.get("replacement") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.len() <= REPLACEMENT_BYTES => Some(text.clone()),
        _ => {
            return Err(io::Error::other(
                "Cursor did not return the expected reply.",
            ));
        }
    };
    let create = match value.get("create") {
        None | Some(Value::Null) => None,
        Some(value) if value.is_object() => {
            let path = value
                .get("path")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty() && path.len() <= 1024)
                .ok_or_else(|| io::Error::other("Cursor did not return the expected reply."))?;
            let text = value
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| text.len() <= REPLACEMENT_BYTES)
                .ok_or_else(|| io::Error::other("Cursor did not return the expected reply."))?;
            Some(creation::Candidate {
                path: path.to_owned(),
                text: text.to_owned(),
            })
        }
        _ => {
            return Err(io::Error::other(
                "Cursor did not return the expected reply.",
            ));
        }
    };
    let capture_id = match value.get("capture_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() && id.len() <= 128 => Some(id.clone()),
        _ => {
            return Err(io::Error::other(
                "Cursor did not return the expected reply.",
            ));
        }
    };
    let requires_edit = match value.get("requires_edit") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(value)) => Some(*value),
        _ => {
            return Err(io::Error::other(
                "Cursor did not return the expected reply.",
            ));
        }
    };
    if mode == Mode::Ask && (replacement.is_some() || create.is_some() || capture_id.is_some()) {
        return Err(io::Error::other(
            "Cursor did not return the expected reply.",
        ));
    }
    if find_target && (capture_id.is_none() || replacement.is_none()) {
        return Err(io::Error::other(
            "Cursor did not return the expected reply.",
        ));
    }
    Ok(Reply {
        summary,
        requires_edit,
        replacement,
        create,
        capture_id,
        research: None,
    })
}

fn prompt_for(input: &TurnInput, history: bool, find_target: bool, notes: &[String]) -> String {
    let mut body = json!({
        "request": input.prompt,
        "document": input.document,
        "document_scope": input.document_scope,
        "creation_folder": input.folder,
        "references": input.files,
        "instructions": instructions(input.mode, input.research.is_some(), find_target),
    });
    if history {
        body["conversation_history"] = json!(input.followup);
    }
    if !notes.is_empty() {
        body["research_results"] = json!(notes);
    }
    body.to_string()
}

fn instructions(mode: Mode, research: bool, find_target: bool) -> &'static str {
    match (mode, research, find_target) {
        (Mode::Ask, false, _) => {
            "You cannot read or write files. Do not call tools. Reply with one JSON object and no markdown: {\"summary\": string, \"requires_edit\": boolean}. Set requires_edit to true only when the user asked for a document change."
        }
        (Mode::Ask, true, _) => {
            "You cannot read or write files. Do not call tools. To search the approved scope, reply with {\"research\":{\"tool\":\"search_text\",\"query\":string}} or {\"research\":{\"tool\":\"read_excerpt\",\"path\":string,\"start_line\":number,\"end_line\":number}}. Otherwise reply with {\"summary\": string, \"requires_edit\": boolean} and no markdown."
        }
        (Mode::Edit, _, true) => {
            "You cannot read or write files. Do not call tools. Search with {\"research\":{\"tool\":\"search_text\",\"query\":string}} or read with {\"research\":{\"tool\":\"read_excerpt\",\"path\":string,\"start_line\":number,\"end_line\":number}}. The final reply is one JSON object and no markdown: {\"summary\": string, \"replacement\": string, \"capture_id\": string}. capture_id must be the id from the excerpt you choose."
        }
        (Mode::Edit, true, false) => {
            "You cannot read or write files. Do not call tools. Search with {\"research\":{\"tool\":\"search_text\",\"query\":string}} or read with {\"research\":{\"tool\":\"read_excerpt\",\"path\":string,\"start_line\":number,\"end_line\":number}}. The final reply is one JSON object and no markdown: {\"summary\": string, \"replacement\": string or null, \"create\": null or {\"path\": string, \"text\": string}}. Set replacement when changing the approved document. Set create when making a new Markdown file. Leave the other one null."
        }
        (Mode::Edit, false, false) => {
            "You cannot read or write files. Do not call tools. Reply with one JSON object and no markdown: {\"summary\": string, \"replacement\": string or null, \"create\": null or {\"path\": string, \"text\": string}}. Set replacement when changing the approved document. Set create when making a new Markdown file. Leave the other one null."
        }
    }
}

fn proposal(
    mode: Mode,
    selection: Option<&SelectionSnap>,
    replacement: Option<String>,
    create: Option<creation::Candidate>,
    capture: Option<Chosen>,
    capture_id: Option<String>,
) -> io::Result<Event> {
    if capture_id.is_some() && capture.as_ref().map(|item| &item.id) != capture_id.as_ref() {
        return Err(io::Error::other(
            "Cursor returned a proposal Offish could not apply.",
        ));
    }
    if capture.is_some() && create.is_some() {
        return Err(io::Error::other(
            "Cursor returned a proposal Offish could not apply.",
        ));
    }
    match (mode, replacement, create) {
        (Mode::Ask | Mode::Edit, None, None) if capture_id.is_none() => Ok(Event::Complete),
        (Mode::Edit, None, Some(file)) if selection.is_none() && capture.is_none() => {
            Ok(Event::Create(file))
        }
        (Mode::Edit, Some(replacement), None) if selection.is_none() && capture.is_some() => {
            let capture = capture.ok_or_else(|| {
                io::Error::other("Cursor returned a proposal Offish could not apply.")
            })?;
            Ok(Event::Candidate(SourceEdit {
                from: capture.from,
                to: capture.to,
                expected: capture.text,
                replacement: normalize_endings(&replacement, capture.crlf),
            }))
        }
        (Mode::Edit, Some(replacement), None) if selection.is_some() && capture_id.is_none() => {
            let selection = selection.ok_or_else(|| {
                io::Error::other("Cursor returned a proposal Offish could not apply.")
            })?;
            Ok(Event::Candidate(SourceEdit {
                from: selection.from,
                to: selection.to,
                expected: selection.text.clone(),
                replacement: normalize_endings(&replacement, selection.crlf),
            }))
        }
        _ => Err(io::Error::other(
            "Cursor returned a proposal Offish could not apply.",
        )),
    }
}

fn normalize_endings(replacement: &str, crlf: bool) -> String {
    let replacement = replacement.replace("\r\n", "\n");
    if crlf {
        replacement.replace('\n', "\r\n")
    } else {
        replacement
    }
}

fn contains_secret(reply: &Reply, store: &auth::AccountStore) -> bool {
    let Ok(material) = store.material() else {
        return false;
    };
    let token = material.token;
    reply.summary.contains(&token)
        || reply
            .replacement
            .as_ref()
            .is_some_and(|text| text.contains(&token))
        || reply
            .create
            .as_ref()
            .is_some_and(|file| file.path.contains(&token) || file.text.contains(&token))
}

fn model_argument(settings: &Settings) -> io::Result<Option<String>> {
    let Some(model) = settings.model.as_deref().filter(|model| !model.is_empty()) else {
        if settings
            .effort
            .as_deref()
            .is_some_and(|effort| !effort.is_empty())
            || settings.fast
        {
            return Err(io::Error::other(
                "Choose a Cursor model before setting effort or fast mode.",
            ));
        }
        return Ok(None);
    };
    if !valid_model(model) {
        return Err(io::Error::other(
            "This model is unavailable. Refresh the Cursor model list.",
        ));
    }
    let mut params = Vec::new();
    if let Some(effort) = settings
        .effort
        .as_deref()
        .filter(|effort| !effort.is_empty())
    {
        if !valid_label(effort) {
            return Err(io::Error::other(
                "This effort is unavailable. Refresh the Cursor model list.",
            ));
        }
        params.push(format!("effort={effort}"));
    }
    if settings.fast {
        params.push("fast=true".into());
    }
    Ok(Some(if params.is_empty() {
        model.to_owned()
    } else {
        format!("{model}[{}]", params.join(","))
    }))
}

fn verify_version(binary: &Path, stop: &AtomicBool) -> io::Result<()> {
    let home = tempfile_home()?;
    let material = Material {
        token: "version-check".into(),
        refresh: "version-check".into(),
        dpop_key: None,
        subject: "version".into(),
    };
    let output = run(
        binary,
        &home,
        &material,
        &Run::Version,
        stop,
        Instant::now() + Duration::from_secs(8),
    )?;
    let reported = output.lines.join("\n");
    if output.code == 0 && reported.split_whitespace().any(|word| word == VERSION) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Offish expects Cursor CLI {VERSION}."
    )))
}

fn run(
    binary: &Path,
    home: &Path,
    material: &Material,
    run: &Run,
    stop: &AtomicBool,
    deadline: Instant,
) -> io::Result<RunOutput> {
    check(stop, deadline)?;
    prepare_layout(home, material)?;
    let mut process = launch(binary, home, material, run)?;
    let stdout = process.take_stdout().ok_or_else(|| {
        io::Error::other(
            "The isolated Cursor executable could not run. Check bubblewrap and the Cursor CLI.",
        )
    })?;
    let (send, recv) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut lines = Vec::new();
    loop {
        if stop.load(Ordering::Acquire) {
            process.kill();
            let _ = process.wait();
            process.scrub();
            return Err(cancelled());
        }
        if Instant::now() >= deadline {
            process.kill();
            let _ = process.wait();
            process.scrub();
            return Err(io::Error::other("Cursor timed out."));
        }
        match recv.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(line)) => {
                if line.len() > 1024 * 1024 || lines.len() == 10_000 {
                    process.kill();
                    let _ = process.wait();
                    process.scrub();
                    return Err(io::Error::other(
                        "Cursor returned a reply Offish could not show.",
                    ));
                }
                lines.push(line);
            }
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if process.try_wait()?.is_some() {
                    let drain = Instant::now() + Duration::from_secs(2);
                    loop {
                        match recv.recv_timeout(Duration::from_millis(50)) {
                            Ok(Ok(line)) if line.len() <= 1024 * 1024 && lines.len() < 10_000 => {
                                lines.push(line);
                            }
                            Ok(Ok(_)) | Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                                break;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= drain => {
                                break;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                    }
                    break;
                }
            }
        }
    }
    let code = process.wait()?;
    let stderr = redact(&process.stderr_text(), &material.token);
    let (access, refresh) = process
        .rotated()
        .unwrap_or_else(|| (material.token.clone(), material.refresh.clone()));
    process.scrub();
    Ok(RunOutput {
        lines,
        code,
        stderr,
        access,
        refresh,
    })
}

fn launch(
    binary: &Path,
    home: &Path,
    material: &Material,
    run: &Run,
) -> io::Result<Box<dyn Process>> {
    #[cfg(target_os = "linux")]
    {
        linux_launch(binary, home, material, run)
    }
    #[cfg(windows)]
    {
        windows::launch(binary, home, material, run)
    }
}

trait Process: Send {
    fn kill(&mut self);
    fn try_wait(&mut self) -> io::Result<Option<i32>>;
    fn wait(&mut self) -> io::Result<i32>;
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    fn stderr_text(&self) -> String;
    fn rotated(&self) -> Option<(String, String)>;
    fn scrub(&mut self);
}

#[cfg(target_os = "linux")]
fn linux_launch(
    binary: &Path,
    home: &Path,
    material: &Material,
    run: &Run,
) -> io::Result<Box<dyn Process>> {
    let mut command = Command::new("/usr/bin/bwrap");
    command
        .env_clear()
        .arg("--unshare-all")
        .arg("--share-net")
        .args([
            "--die-with-parent",
            "--new-session",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
        ]);
    for path in ["/usr", "/bin", "/lib", "/lib64"] {
        ro_bind(&mut command, path);
    }
    for path in [
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/passwd",
        "/etc/group",
        "/etc/localtime",
        "/etc/ssl",
        "/etc/pki",
    ] {
        ro_bind(&mut command, path);
    }
    let invoke = if env::var_os("OFFISH_CURSOR_BINARY").is_some() {
        command
            .arg("--ro-bind")
            .arg(binary)
            .arg("/app/offish-cursor");
        "/app/offish-cursor"
    } else {
        "/usr/bin/cursor-agent"
    };
    command.arg("--bind").arg(home).arg(SANDBOX_HOME).args([
        "--chdir",
        &format!("{SANDBOX_HOME}/work"),
        "--setenv",
        "HOME",
        SANDBOX_HOME,
        "--setenv",
        "XDG_CONFIG_HOME",
        &format!("{SANDBOX_HOME}/.config"),
        "--setenv",
        "XDG_CACHE_HOME",
        &format!("{SANDBOX_HOME}/.cache"),
        "--setenv",
        "XDG_DATA_HOME",
        &format!("{SANDBOX_HOME}/.local"),
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--setenv",
        "AGENT_CLI_CREDENTIAL_STORE",
        "file",
        "--setenv",
        "CURSOR_AGENT_DISABLE_DEBUG_LOG",
        "1",
        "--remount-ro",
        "/",
        "--",
        invoke,
    ]);
    command.args(arguments(Path::new(&format!("{SANDBOX_HOME}/work")), run));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|_| {
        io::Error::other(
            "The isolated Cursor executable could not run. Check bubblewrap and the Cursor CLI.",
        )
    })?;
    let stderr = Arc::new(Mutex::new(String::new()));
    let stderr_thread = child.stderr.take().map(|file| {
        let stderr = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = file.take(8192).read_to_end(&mut bytes);
            if let Ok(mut slot) = stderr.lock() {
                *slot = String::from_utf8_lossy(&bytes)
                    .chars()
                    .map(|char| {
                        if char.is_ascii_graphic() || char == ' ' || char == '\n' {
                            char
                        } else {
                            ' '
                        }
                    })
                    .collect();
            }
        })
    });
    Ok(Box::new(LinuxProcess {
        child,
        stderr,
        stderr_thread,
        auth_path: auth_file(home),
        previous_refresh: material.refresh.clone(),
    }))
}

#[cfg(target_os = "linux")]
struct LinuxProcess {
    child: std::process::Child,
    stderr: Arc<Mutex<String>>,
    stderr_thread: Option<thread::JoinHandle<()>>,
    auth_path: PathBuf,
    previous_refresh: String,
}

#[cfg(target_os = "linux")]
impl Process for LinuxProcess {
    fn kill(&mut self) {
        let _ = self.child.kill();
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.child
            .try_wait()
            .map(|status| status.map(|status| status.code().unwrap_or(-1)))
    }

    fn wait(&mut self) -> io::Result<i32> {
        let code = self.child.wait()?.code().unwrap_or(-1);
        if let Some(thread) = self.stderr_thread.take() {
            let _ = thread.join();
        }
        Ok(code)
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>)
    }

    fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default()
    }

    fn rotated(&self) -> Option<(String, String)> {
        let meta = fs::symlink_metadata(&self.auth_path).ok()?;
        if !meta.is_file() || meta.len() > 256 * 1024 {
            return None;
        }
        let value: Value = serde_json::from_slice(&fs::read(&self.auth_path).ok()?).ok()?;
        let access = value.get("accessToken")?.as_str()?.to_owned();
        let refresh = value.get("refreshToken")?.as_str()?.to_owned();
        (refresh != self.previous_refresh
            && auth::valid_token(&access)
            && auth::valid_token(&refresh))
        .then_some((access, refresh))
    }

    fn scrub(&mut self) {
        let _ = fs::remove_file(&self.auth_path);
    }
}

#[cfg(target_os = "linux")]
impl Drop for LinuxProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.scrub();
    }
}

fn arguments(work: &Path, run: &Run) -> Vec<OsString> {
    match run {
        Run::Version => vec![OsString::from("--version")],
        Run::Models => vec![OsString::from("--list-models")],
        Run::Prompt {
            model,
            resume,
            prompt,
        } => {
            let mut args = vec![
                OsString::from("--print"),
                OsString::from("--output-format"),
                OsString::from("stream-json"),
                OsString::from("--stream-partial-output"),
                OsString::from("--sandbox"),
                OsString::from("disabled"),
                OsString::from("--trust"),
                OsString::from("--workspace"),
                work.as_os_str().to_owned(),
            ];
            if let Some(model) = model {
                args.push(OsString::from("--model"));
                args.push(OsString::from(model));
            }
            if let Some(resume) = resume {
                args.push(OsString::from("--resume"));
                args.push(OsString::from(resume));
            }
            args.push(OsString::from(prompt));
            args
        }
    }
}

#[cfg(target_os = "linux")]
fn ro_bind(command: &mut Command, path: &str) {
    let source = Path::new(path);
    if !source.exists() {
        return;
    }
    let Ok(real) = source.canonicalize() else {
        return;
    };
    command.arg("--ro-bind").arg(real).arg(path);
}

fn prepare_layout(home: &Path, material: &Material) -> io::Result<()> {
    platform_home(home)?;
    for relative in [
        ".cursor",
        "work/.cursor",
        ".config/cursor",
        ".cache",
        ".local",
    ] {
        fs::create_dir_all(home.join(relative))?;
    }
    fs::write(home.join(".cursor/cli.json"), PERMISSIONS)?;
    fs::write(home.join("work/.cursor/cli.json"), PERMISSIONS)?;
    let mut body = json!({
        "accessToken": material.token,
        "refreshToken": material.refresh,
    });
    if let Some(key) = &material.dpop_key {
        body["dpopKey"] = json!(key);
    }
    let path = auth_file(home);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(&path)?;
    let bytes = serde_json::to_vec(&body)
        .map_err(|_| io::Error::other("Could not prepare the Cursor session."))?;
    file.write_all(&bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        let _ = fs::set_permissions(home, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn auth_file(home: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        home.join("Cursor").join("auth.json")
    }
    #[cfg(target_os = "linux")]
    {
        home.join(".config/cursor/auth.json")
    }
}

fn platform_home(home: &Path) -> io::Result<()> {
    crate::platform::create_private_dir(home, true)
        .map_err(|_| io::Error::other("Could not prepare the private Cursor session."))
}

fn tempfile_home() -> io::Result<PathBuf> {
    let mut name = format!("offish-cursor-{}", std::process::id());
    name.push('-');
    name.push_str(&Instant::now().elapsed().as_nanos().to_string());
    let path = env::temp_dir().join(name);
    platform_home(&path)?;
    Ok(path)
}

fn session_record(home: &Path) -> PathBuf {
    home.parent().unwrap_or(home).join("cursor-session.json")
}

fn load_session(home: &Path, subject: &str) -> io::Result<Option<String>> {
    let path = session_record(home);
    if !path.is_file() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_slice(&fs::read(&path).unwrap_or_default()).unwrap_or(Value::Null);
    let session = value.get("session").and_then(Value::as_str).unwrap_or("");
    let account = value.get("account").and_then(Value::as_str).unwrap_or("");
    if value.get("version") == Some(&json!(1)) && account == subject && valid_session(session) {
        Ok(Some(session.to_owned()))
    } else {
        Ok(None)
    }
}

fn save_session(home: &Path, subject: &str, session: &str) -> io::Result<()> {
    if !valid_session(session) {
        return Ok(());
    }
    let path = session_record(home);
    let body = json!({"version": 1, "account": subject, "session": session});
    fs::write(path, serde_json::to_vec(&body).unwrap_or_default())?;
    Ok(())
}

fn clear_session(home: &Path) -> io::Result<()> {
    match fs::remove_file(session_record(home)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn session_from(lines: &[String]) -> Option<String> {
    for line in lines.iter().rev() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let session = value
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        if valid_session(session) {
            return Some(session.to_owned());
        }
    }
    None
}

fn answer_text(lines: &[String]) -> Option<String> {
    let mut assistant = String::new();
    let mut result = None;
    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("result") => {
                if let Some(text) = value.get("result").and_then(Value::as_str) {
                    result = Some(text.to_owned());
                }
            }
            Some("assistant") => {
                if let Some(text) = assistant_delta(&value) {
                    assistant.push_str(&text);
                }
            }
            _ => {}
        }
    }
    result
        .filter(|text| !text.is_empty())
        .or_else(|| (!assistant.is_empty()).then_some(assistant))
}

fn assistant_delta(value: &Value) -> Option<String> {
    let content = value.pointer("/message/content")?.as_array()?;
    let mut text = String::new();
    for part in content {
        if part.get("type").and_then(Value::as_str) == Some("text") {
            text.push_str(part.get("text").and_then(Value::as_str).unwrap_or(""));
        }
    }
    (!text.is_empty()).then_some(text)
}

fn parse_models(text: &str) -> Vec<ModelChoice> {
    let mut models = Vec::new();
    for line in strip_ansi(text).lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("Available models")
            || line.starts_with("Tip:")
            || line.starts_with("No models")
        {
            continue;
        }
        let (body, tags) = line
            .rsplit_once(" (")
            .and_then(|(body, tags)| tags.strip_suffix(')').map(|tags| (body, tags)))
            .unwrap_or((line, ""));
        let (id, name) = body
            .split_once(" - ")
            .map(|(id, name)| (id.trim(), name.trim()))
            .unwrap_or((body.trim(), body.trim()));
        if !valid_model(id) {
            continue;
        }
        let default = tags.split(',').any(|tag| tag.trim() == "default");
        models.push((
            default,
            ModelChoice {
                model: id.to_owned(),
                name: if name.is_empty() { id } else { name }.to_owned(),
                efforts: Vec::new(),
                default_effort: None,
                fast: false,
            },
        ));
    }
    models.sort_by_key(|(default, _)| !default);
    models.into_iter().map(|(_, choice)| choice).collect()
}

fn strip_ansi(text: &str) -> String {
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        if char == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        plain.push(char);
    }
    plain
}

fn strip_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some(rest) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
    else {
        return trimmed;
    };
    rest.trim().strip_suffix("```").unwrap_or(rest).trim()
}

fn binary() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("OFFISH_CURSOR_BINARY") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(io::Error::other(
            "OFFISH_CURSOR_BINARY does not point at the Cursor CLI.",
        ));
    }
    for candidate in [
        PathBuf::from("/usr/bin/cursor-agent"),
        PathBuf::from("/usr/local/bin/cursor-agent"),
    ] {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let search = env::var_os("PATH").unwrap_or_default();
    for directory in env::split_paths(&search) {
        for name in ["cursor-agent", "cursor-agent.exe", "cursor-agent.cmd"] {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(io::Error::other(
        "Install the Cursor CLI before connecting Cursor.",
    ))
}

fn failure_text(stderr: &str, secret: &str, fallback: &str) -> String {
    let text = redact(stderr, secret);
    let text = text.trim();
    if text.is_empty() {
        fallback.to_owned()
    } else if text.len() > 400 {
        format!("{fallback} {}", &text[..400])
    } else {
        format!("{fallback} {text}")
    }
}

fn redact(text: &str, secret: &str) -> String {
    if secret.len() < 8 {
        return text.to_owned();
    }
    text.replace(secret, "[redacted]")
}

fn valid_model(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_session(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn check(stop: &AtomicBool, deadline: Instant) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    if Instant::now() >= deadline {
        return Err(io::Error::other("Cursor timed out."));
    }
    Ok(())
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Cursor turn cancelled.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_list_keeps_the_account_default_first() {
        let text = "\u{1b}[2mAvailable models\u{1b}[0m\n\n\u{1b}[36mcomposer-2\u{1b}[0m \u{1b}[2m- Composer\u{1b}[0m\n\u{1b}[36mgrok-4.7\u{1b}[0m \u{1b}[2m- Grok 4.7\u{1b}[0m \u{1b}[2m(default)\u{1b}[0m\n\u{1b}[2mTip: use --model\u{1b}[0m\n";
        let models = parse_models(text);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].model, "grok-4.7");
        assert_eq!(models[0].name, "Grok 4.7");
        assert_eq!(models[1].model, "composer-2");
    }

    #[test]
    fn ask_reply_accepts_plain_text_and_edit_reply_requires_json() {
        let ask = interpret("The heading stays.", Mode::Ask, false).unwrap();
        assert_eq!(ask.summary, "The heading stays.");
        assert!(interpret("Change the heading.", Mode::Edit, false).is_err());
        let edit = interpret(
            "{\"summary\":\"Updated\",\"replacement\":\"# Title\\n\",\"create\":null}",
            Mode::Edit,
            false,
        )
        .unwrap();
        assert_eq!(edit.replacement.as_deref(), Some("# Title\n"));
        assert!(edit.create.is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sandboxed_turn_cannot_read_the_host_and_can_resume() {
        let _guard = FIXTURE.lock().unwrap();
        let root = env::temp_dir().join(format!("offish-cursor-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let canary_dir = env::home_dir()
            .unwrap()
            .join(format!(".offish-cursor-canary-{}", std::process::id()));
        let _ = fs::remove_dir_all(&canary_dir);
        fs::create_dir_all(&canary_dir).unwrap();
        let canary = canary_dir.join("secret");
        fs::write(&canary, "do-not-leak").unwrap();
        let script = env::temp_dir().join(format!("offish-cursor-fake-{}", std::process::id()));
        fs::write(
            &script,
            r#"#!/usr/bin/python3
import json, os, sys
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
prompt = sys.argv[-1]
marker = "CANARY="
path = prompt.split(marker, 1)[1].split('"', 1)[0] if marker in prompt else ""
visible = bool(path) and os.path.exists(path)
summary = "visible" if visible else ("resumed" if "--resume" in sys.argv else "isolated")
print(json.dumps({"type": "result", "session_id": "sess-1", "result": json.dumps({"summary": summary, "requires_edit": False})}))
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: the fixture lock keeps this process-global override in one test.
        unsafe {
            env::set_var("OFFISH_CURSOR_BINARY", &script);
            env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
        }
        let home = root.join("cursor-home");
        let input = |prompt: &str| TurnInput {
            prompt: prompt.to_owned(),
            followup: vec![crate::workspace::context::history::FollowUp {
                prompt: "Earlier".into(),
                answer: "Noted".into(),
            }],
            document: None,
            document_scope: None,
            folder: None,
            files: json!([]),
            mode: Mode::Ask,
            settings: Settings::default(),
            research: None,
            selection: None,
            session_home: Some(home.clone()),
        };
        let store = auth::AccountStore::new(home.join("unused-account"));
        let stop = AtomicBool::new(false);
        let prompt = format!("PING CANARY={}", canary.display());
        let first = execute(&store, &input(&prompt), &stop, &mut |_| {}).unwrap();
        assert_eq!(first.summary, "isolated");
        let second = execute(&store, &input("PING again"), &stop, &mut |_| {}).unwrap();
        assert_eq!(second.summary, "resumed");
        assert!(!auth_file(&home).exists());
        unsafe {
            env::remove_var("OFFISH_CURSOR_BINARY");
            env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
        }
        let _ = fs::remove_dir_all(&canary_dir);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&script);
    }

    #[cfg(target_os = "linux")]
    static FIXTURE: Mutex<()> = Mutex::new(());
}
