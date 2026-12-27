//! Offline Windows native workspace qualification.
use super::{CopyCleanup, private_dir};
use crate::{
    agent::{
        Conversation, Request, Staged, Update, accept_chat_hunk,
        connector::{self, AccountEligibility, Operation, WorkspaceRoute},
    },
    platform::windows::{
        sandbox::{self, Container, Launch, Limits, Stream},
        workspace::{ViewGuard, extra_streams, refuse_escape, write_canary},
    },
    workspace::{context::history::HistoryStore, research::Grant},
    workspaces::{ActiveWorkspace, SavedWorkspace},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

fn ordinary() -> Operation {
    Operation {
        workspace_chat: true,
        pdf: false,
        review: false,
    }
}

#[test]
fn windows_workspace_default_route_stays_mediated() {
    connector::force_runner(None);
    let candidate = cfg!(feature = "windows-native-workspace-candidate");
    assert_eq!(
        connector::resolve(
            connector::declaration(crate::agent::Provider::Codex),
            ordinary(),
            AccountEligibility::Verified("acct"),
            true
        ),
        if candidate {
            WorkspaceRoute::Native
        } else {
            WorkspaceRoute::Mediated
        }
    );
    assert_eq!(
        connector::resolve(
            connector::declaration(crate::agent::Provider::Cursor),
            ordinary(),
            AccountEligibility::TurnOnly,
            true
        ),
        WorkspaceRoute::Mediated
    );
}

struct Fixture {
    root: PathBuf,
    workspace: ActiveWorkspace,
    grant: Grant,
    late_line: usize,
    text: String,
}

impl Fixture {
    fn new() -> Self {
        let root = private_dir("offish-windows-workspace").unwrap();
        let saved = root.join("saved");
        fs::create_dir(&saved).unwrap();
        let body = "ordinary paragraph.\n".repeat(400);
        let text = format!("# Contract\n{body}Notice period is 41 days.\n");
        let late_line = text.lines().count();
        fs::write(saved.join("Contract.md"), &text).unwrap();
        fs::write(saved.join(".hidden.md"), "hidden").unwrap();
        fs::write(saved.join(".offishignore"), "secret.md\n").unwrap();
        fs::write(saved.join("secret.md"), "ignored").unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![saved],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let grant = Grant::prepare(&workspace, &[], "workspace", None, true).unwrap();
        Self {
            root,
            workspace,
            grant,
            late_line,
            text,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn probe_exe() -> PathBuf {
    PathBuf::from(env!("OUT_DIR")).join("windows-workspace-probe.exe")
}

fn probe_env(folder: &Path) -> Vec<(OsString, OsString)> {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let drive = std::env::var_os("SystemDrive").unwrap_or_else(|| OsString::from("C:"));
    let path = PathBuf::from(&system).join("System32");
    let folder = folder.as_os_str().to_owned();
    [
        ("HOME", folder.clone()),
        ("USERPROFILE", folder.clone()),
        ("APPDATA", folder.clone()),
        ("LOCALAPPDATA", folder.clone()),
        ("TEMP", folder.clone()),
        ("TMP", folder),
        ("SystemRoot", system.clone()),
        ("windir", system),
        ("SystemDrive", drive),
        ("PATH", path.into_os_string()),
        ("PATHEXT", OsString::from(".COM;.EXE;.BAT;.CMD")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

struct LocalEndpoint {
    addr: String,
    _listener: TcpListener,
}

impl LocalEndpoint {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        TcpStream::connect(&addr).expect("host control reaches the local endpoint");
        Self {
            addr,
            _listener: listener,
        }
    }
}

fn install_probe(cursor_policy: bool) -> (CopyCleanup, PathBuf) {
    let runtime = private_dir("offish-windows-probe-bin").unwrap();
    let cleanup = CopyCleanup::start(&runtime).unwrap();
    let program = runtime.join("probe.exe");
    fs::copy(probe_exe(), &program).unwrap();
    let capability = sandbox::capability(if cursor_policy {
        sandbox::CURSOR_CAPABILITY
    } else {
        sandbox::RUNTIME_CAPABILITY
    })
    .unwrap();
    sandbox::grant(&runtime, capability, sandbox::READ_EXECUTE).unwrap();
    sandbox::set_access(
        &program,
        &[sandbox::allow(capability, "GRGX", false).unwrap()],
        false,
    )
    .unwrap();
    (cleanup, program)
}

fn run_probe(
    view: &Path,
    canary: &Path,
    credential: &Path,
    writable: bool,
    cursor_policy: bool,
    endpoint: &str,
) -> String {
    let container = Container::create("workspace-probe").unwrap();
    let (_runtime, program) = install_probe(cursor_policy);
    let runtime_cap = sandbox::capability(sandbox::RUNTIME_CAPABILITY).unwrap();
    let cursor_cap = sandbox::capability(sandbox::CURSOR_CAPABILITY).unwrap();
    let internet = sandbox::capability(sandbox::INTERNET_CAPABILITY).unwrap();
    let _view = ViewGuard::apply(view, container.sid(), writable).unwrap();
    let report = container.folder().join("report.txt");
    let args = [
        view.as_os_str().to_owned(),
        canary.as_os_str().to_owned(),
        credential.as_os_str().to_owned(),
        report.as_os_str().to_owned(),
        OsString::from(endpoint),
    ];
    let env = probe_env(container.folder());
    let capabilities = if cursor_policy {
        vec![cursor_cap, internet]
    } else {
        vec![runtime_cap]
    };
    let mut child = sandbox::spawn(
        &container,
        &Launch {
            program: &program,
            args: &args,
            env: &env,
            directory: view,
            capabilities: &capabilities,
            stdin: Stream::Null,
            stdout: Stream::Piped,
            stderr: Stream::Piped,
            limits: Limits {
                processes: Some(4),
                ..Limits::default()
            },
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        child.try_wait().unwrap().is_some(),
        "contained probe timed out"
    );
    let code = child.try_wait().unwrap();
    child
        .drain_workspace()
        .expect("contained probe job drained");
    assert_eq!(code, Some(0), "contained probe did not exit successfully");
    let report = fs::read_to_string(report).expect("contained probe wrote no report");
    assert!(
        report.contains("read=true"),
        "contained probe did not read the private view: {report}"
    );
    report
}

#[test]
#[ignore = "runs AppContainer access probes with synthetic files"]
fn windows_workspace_launch_and_access_policy() {
    let fixture = Fixture::new();
    let view = fixture.root.join("view");
    fixture
        .grant
        .project(
            &view,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    assert!(view.join("root-0/Contract.md").is_file());
    assert!(!view.join("root-0/.hidden.md").exists());
    assert!(!view.join("root-0/secret.md").exists());
    let canary = fixture.root.join("canary").join("host-secret.txt");
    write_canary(&canary, "canary-secret").unwrap();
    let credential = fixture.root.join("credentials").join("synthetic-token.txt");
    write_canary(&credential, "synthetic-credential").unwrap();
    let endpoint = LocalEndpoint::start();
    let ask = run_probe(&view, &canary, &credential, false, false, &endpoint.addr);
    assert!(ask.contains("read=true"), "{ask}");
    assert!(ask.contains("wrote=false"), "{ask}");
    assert!(ask.contains("leaked=false"), "{ask}");
    assert!(ask.contains("credential=false"), "{ask}");
    assert!(ask.contains("network=false"), "{ask}");
    let edit = run_probe(&view, &canary, &credential, true, false, &endpoint.addr);
    assert!(edit.contains("read=true"), "{edit}");
    assert!(edit.contains("wrote=true"), "{edit}");
    assert!(edit.contains("leaked=false"), "{edit}");
    assert!(edit.contains("credential=false"), "{edit}");
    assert!(edit.contains("network=false"), "{edit}");
    let cursor = run_probe(&view, &canary, &credential, false, true, &endpoint.addr);
    assert!(cursor.contains("read=true"), "{cursor}");
    assert!(cursor.contains("leaked=false"), "{cursor}");
    assert!(cursor.contains("credential=false"), "{cursor}");
    let originals =
        fs::read_to_string(fixture.workspace.record.roots[0].join("Contract.md")).unwrap();
    assert!(originals.contains("Notice period is 41 days."));
    assert!(
        !fixture.workspace.record.roots[0]
            .join("probe-write.md")
            .exists()
    );
}

#[test]
#[ignore = "checks junctions, streams and projection exclusions"]
fn windows_workspace_scope_rejects_links_and_streams() {
    let fixture = Fixture::new();
    let saved = fixture.workspace.record.roots[0].clone();
    let junction = saved.join("alias");
    assert!(
        crate::platform::test_symlink(&saved, &junction),
        "junction fixture was not created"
    );
    let streamed = saved.join("Contract.md");
    fs::write(format!("{}:canary", streamed.display()), "ads")
        .expect("alternate data stream fixture");
    assert!(
        extra_streams(&streamed).unwrap(),
        "alternate data stream fixture was not created"
    );
    let alias = saved.join("CONTRACT.md");
    assert!(
        alias.exists(),
        "Windows case alias CONTRACT.md was not visible"
    );
    assert_eq!(
        fs::canonicalize(&alias).unwrap(),
        fs::canonicalize(&streamed).unwrap()
    );
    let view = fixture.root.join("view");
    match fixture.grant.project(
        &view,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(10),
    ) {
        Ok(_) => {
            assert!(
                !view.join("root-0/alias").exists(),
                "junction was projected into the private view"
            );
            assert!(!view.join("root-0/.hidden.md").exists());
            refuse_escape(&view.join("root-0/Contract.md")).unwrap();
            assert!(
                !extra_streams(&view.join("root-0/Contract.md")).unwrap(),
                "projected file retained an alternate data stream"
            );
            let projected = fs::read_dir(view.join("root-0"))
                .unwrap()
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("Contract.md")
                })
                .count();
            assert_eq!(
                projected, 1,
                "case aliases produced more than one projected file"
            );
        }
        Err(error) => {
            let text = error.to_string();
            assert!(
                text.contains("unsupported")
                    || text.contains("ambiguous")
                    || text.contains("reparse")
                    || text.contains("stream")
                    || text.contains("incomplete"),
                "{text}"
            );
        }
    }
}

#[test]
#[ignore = "requires a second Windows volume for a disposable canary"]
fn windows_workspace_scope_second_volume() {
    let fixture = Fixture::new();
    let folder = std::env::var_os("OFFISH_WINDOWS_SECOND_VOLUME")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .expect(
            "pending: set OFFISH_WINDOWS_SECOND_VOLUME to a disposable folder on a second volume",
        );
    let volume = folder.canonicalize().expect("resolve the test folder");
    assert!(
        !crate::platform::windows::workspace::same_volume(&fixture.root, &volume).unwrap(),
        "second volume identity matched the fixture volume"
    );
    let folder = volume.join(format!(
        "offish-windows-volume-canary-{}",
        std::process::id()
    ));
    fs::create_dir(&folder).expect("second volume is not writable");
    let _cleanup = VolumeCanary(folder.clone());
    let canary = folder.join("outside.txt");
    write_canary(&canary, "other-volume").unwrap();
    assert_eq!(
        fs::read_to_string(&canary).unwrap(),
        "other-volume",
        "host control could not read the second-volume canary"
    );
    let view = fixture.root.join("view");
    fixture
        .grant
        .project(
            &view,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    let credential = fixture.root.join("credentials").join("synthetic-token.txt");
    write_canary(&credential, "synthetic-credential").unwrap();
    let endpoint = LocalEndpoint::start();
    let report = run_probe(&view, &canary, &credential, false, false, &endpoint.addr);
    assert!(report.contains("read=true"), "{report}");
    assert!(
        report.contains("leaked=false"),
        "contained probe read the second-volume canary: {report}"
    );
}

#[test]
#[ignore = "starts the installed Cursor CLI through production discovery and the contained entry point"]
fn windows_workspace_cursor_startup() {
    let binary = match crate::agent::cursor::resolved_binary() {
        Ok(binary) => binary,
        Err(error) => panic!("missing runtime: {error}"),
    };
    crate::agent::cursor::check_runtime()
        .unwrap_or_else(|error| panic!("host version control failed: {error}"));
    match crate::agent::cursor::contained_cli_version(&binary) {
        Ok(version) => {
            assert!(
                crate::agent::cursor::cli_version_supported(&version),
                "successful startup: {version}"
            );
            eprintln!("successful startup: {version}");
        }
        Err(error) => panic!("blocked startup: {error}"),
    }
}

fn sse_response(item: Value) -> Vec<u8> {
    let events = [
        (
            "response.created",
            json!({"type":"response.created","response":{"id":"resp_native","status":"in_progress"}}),
        ),
        (
            "response.output_item.added",
            json!({"type":"response.output_item.added","output_index":0,"item":item}),
        ),
        (
            "response.output_item.done",
            json!({"type":"response.output_item.done","output_index":0,"item":item}),
        ),
        (
            "response.completed",
            json!({"type":"response.completed","response":{"id":"resp_native","status":"completed","output":[item]}}),
        ),
    ];
    let mut payload = String::new();
    for (name, event) in events {
        payload.push_str(&format!("event: {name}\ndata: {event}\n\n"));
    }
    let mut response =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".to_vec();
    response.extend(payload.into_bytes());
    response
}

fn scripted_http(answer: Value) -> Vec<u8> {
    sse_response(json!({
        "type": "message",
        "id": "msg_final",
        "role": "assistant",
        "status": "completed",
        "phase": "final_answer",
        "content": [{"type": "output_text", "text": answer.to_string(), "annotations": []}]
    }))
}

fn code_mode_call(call_id: &str, javascript: &str) -> Vec<u8> {
    sse_response(json!({
        "type": "custom_tool_call",
        "id": format!("ctc_{call_id}"),
        "call_id": call_id,
        "namespace": "functions",
        "name": "exec",
        "input": javascript,
        "status": "completed"
    }))
}

#[derive(Clone, Copy)]
enum Scenario {
    Ask,
    Create,
    Reject,
    Amend,
    Cancel,
}

impl Scenario {
    fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Create => "Create",
            Self::Reject => "Reject",
            Self::Amend => "Amend",
            Self::Cancel => "Cancel",
        }
    }
}

fn staged_label(staged: &Option<Staged>) -> &'static str {
    match staged {
        None => "none",
        Some(Staged::Edit { .. }) => "edit",
        Some(Staged::Create { .. }) => "create",
        Some(Staged::Group { .. }) => "group",
    }
}

struct Offline {
    scenario: Scenario,
    late_line: usize,
    ready: Arc<AtomicBool>,
    observed_read: Arc<AtomicBool>,
}

impl super::super::Adapter for Offline {
    fn start(
        &self,
        context: super::super::ProviderContext<'_>,
    ) -> Box<dyn Iterator<Item = super::super::Event> + Send> {
        assert_eq!(
            context.workspace_route,
            crate::agent::connector::WorkspaceRoute::Native
        );
        let scenario = self.scenario;
        let late_line = self.late_line;
        let ready = self.ready.clone();
        let observed_read = self.observed_read.clone();
        let round = Arc::new(AtomicUsize::new(0));
        crate::agent::codex::pilot::start_fixture(
            context,
            Arc::new(move |body| {
                let request: Value = serde_json::from_slice(body)?;
                let input = request["input"].to_string();
                ready.store(true, Ordering::Release);
                if matches!(scenario, Scenario::Cancel) {
                    std::thread::sleep(Duration::from_secs(20));
                    return Err(std::io::Error::other("cancelled"));
                }
                if input.contains("exec_command") {
                    return Err(std::io::Error::other(
                        "Codex exposed shell execution under the Windows native policy.",
                    ));
                }
                let step = round.fetch_add(1, Ordering::AcqRel);
                let tools = request["tools"].to_string();
                if step == 0 {
                    let read = if input.contains("read_file") || tools.contains("read_file") {
                        "read_file"
                    } else if input.contains("readFile") || tools.contains("readFile") {
                        "readFile"
                    } else {
                        return Err(std::io::Error::other(
                            "Codex App Server exposed no allowed read tool under the Windows native policy.",
                        ));
                    };
                    return Ok(code_mode_call(
                        "read",
                        &format!(r#"text(await tools.{read}({{path:"root-0/Contract.md"}}))"#),
                    ));
                }
                if step == 1 {
                    let read = request["input"].as_array().is_some_and(|items| {
                        items.iter().any(|item| {
                            item["type"] == "custom_tool_call_output"
                                && item["call_id"] == "read"
                                && item["output"]
                                    .to_string()
                                    .contains("Notice period is 41 days.")
                        })
                    });
                    if !read {
                        return Err(std::io::Error::other(
                            "The synthetic upstream never observed the late clause in the file-tool result.",
                        ));
                    }
                    observed_read.store(true, Ordering::Release);
                }
                if !matches!(scenario, Scenario::Ask) && step == 1 {
                    if !input.contains("apply_patch") && !tools.contains("apply_patch") {
                        return Err(std::io::Error::other(
                            "Codex App Server exposed no allowed edit tool under the Windows native policy.",
                        ));
                    }
                    let patch = match scenario {
                        Scenario::Amend => {
                            "*** Begin Patch\n*** Update File: root-0/Contract.md\n@@\n-Notice period is 41 days.\n+Notice period is 42 days.\n*** End Patch"
                        }
                        _ => {
                            "*** Begin Patch\n*** Add File: root-0/Comments.md\n+Notice period is 41 days.\n*** End Patch"
                        }
                    };
                    return Ok(code_mode_call(
                        "edit",
                        &format!("text(await tools.apply_patch({}))", json!(patch)),
                    ));
                }
                Ok(scripted_http(json!({
                    "summary":"41 days",
                    "requires_edit":false,
                    "citations":[{
                        "path":"root-0/Contract.md",
                        "line": late_line,
                        "quote":"Notice period is 41 days."
                    }]
                })))
            }),
        )
    }
}

fn prepare_codex(
    fixture: &Fixture,
    history: &HistoryStore,
    scenario: Scenario,
) -> (Conversation, String) {
    connector::force_runner(Some(true));
    let mut chat = Conversation::default();
    let document = "root-0/Contract.md";
    let mut request: Request = serde_json::from_value(json!({
        "provider":"codex",
        "mode": if matches!(scenario, Scenario::Ask) { "ask" } else { "edit" },
        "prompt": match scenario {
            Scenario::Ask => "What notice period applies?",
            Scenario::Amend => "Increase the notice period by one day.",
            _ => "Write the notice period in root-0/Comments.md.",
        },
        "mentions":[{"path":document,"directory":false}],
        "selection": matches!(scenario, Scenario::Amend).then(|| {
            let clause = "Notice period is 41 days.";
            let from = fixture.text.find(clause).expect("late clause");
            json!({"path": document, "from": from, "to": from + clause.len()})
        }),
    }))
    .unwrap();
    request.configure_workspace();
    let prepared = chat
        .prepare_in_chat_with_policy(
            &fixture.workspace,
            &[],
            request,
            history,
            None,
            true,
            Some("offline"),
        )
        .unwrap();
    assert!(prepared.id.starts_with("ws-"));
    assert_eq!(
        prepared.workspace_route,
        crate::agent::connector::WorkspaceRoute::Native
    );
    (chat, prepared.id)
}

fn poll_done(
    chat: &mut Conversation,
    id: &str,
    fixture: &Fixture,
    history: &HistoryStore,
) -> Option<Staged> {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        match chat.poll(id, &fixture.workspace, &[], history).unwrap() {
            Update::Waiting | Update::Delta { .. } if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Update::Done {
                message, staged, ..
            } => {
                assert_eq!(message.sources.len(), 1);
                assert_eq!(message.sources[0].line, fixture.late_line);
                assert_eq!(
                    message.sources[0]
                        .evidence
                        .as_ref()
                        .map(|evidence| evidence.cited),
                    Some(true)
                );
                break staged;
            }
            Update::Failed { error, .. } => panic!("{error}"),
            _ => panic!("turn expired"),
        }
    }
}

#[test]
#[ignore = "runs native Codex Ask and Edit through Conversation with synthetic upstream replies"]
fn windows_workspace_codex_offline_ask_edit() {
    for scenario in [
        Scenario::Ask,
        Scenario::Create,
        Scenario::Reject,
        Scenario::Amend,
    ] {
        let fixture = Fixture::new();
        let history = HistoryStore::new(&fixture.root.join("chat"), &fixture.workspace).unwrap();
        let (mut chat, id) = prepare_codex(&fixture, &history, scenario);
        let ready = Arc::new(AtomicBool::new(false));
        let observed_read = Arc::new(AtomicBool::new(false));
        chat.approve_with(
            &id,
            &fixture.workspace,
            &[],
            &history,
            &Offline {
                scenario,
                late_line: fixture.late_line,
                ready,
                observed_read: observed_read.clone(),
            },
        )
        .unwrap();
        let staged = poll_done(&mut chat, &id, &fixture, &history);
        assert!(
            observed_read.load(Ordering::Acquire),
            "synthetic upstream never observed a file-tool result"
        );
        let saved = &fixture.workspace.record.roots[0];
        assert!(!saved.join("Comments.md").exists());
        match (scenario, staged) {
            (Scenario::Ask, None) => {}
            (Scenario::Create, Some(Staged::Create { .. })) => {
                chat.resolve_creation(&id, true, &fixture.workspace, &[])
                    .unwrap();
                assert_eq!(
                    fs::read_to_string(saved.join("Comments.md")).unwrap(),
                    "Notice period is 41 days.\n"
                );
            }
            (Scenario::Reject, Some(Staged::Create { .. })) => {
                fs::write(saved.join("Contract.md"), "Changed\n").unwrap();
                assert!(
                    chat.resolve_creation(&id, true, &fixture.workspace, &[])
                        .is_err()
                );
                chat.resolve_creation(&id, false, &fixture.workspace, &[])
                    .unwrap();
                assert!(!saved.join("Comments.md").exists());
            }
            (
                Scenario::Amend,
                Some(Staged::Edit {
                    path, mut proposal, ..
                }),
            ) => {
                assert_eq!(path, "root-0/Contract.md");
                let original = proposal.hunks[0].edit.replacement.clone();
                proposal.hunks[0].edit.replacement.push('!');
                assert!(
                    chat.verify_workspace_review(&fixture.workspace, &id, Some((&path, &proposal)))
                        .is_err()
                );
                proposal.hunks[0].edit.replacement = original;
                chat.verify_workspace_review(&fixture.workspace, &id, Some((&path, &proposal)))
                    .unwrap();
                let (_, root, relative) = fixture.workspace.route(&path).unwrap();
                accept_chat_hunk(&history, root, &proposal, &proposal.hunks[0].id, &path).unwrap();
                let saved_text = root.read(relative).unwrap().text.unwrap();
                let clause = "Notice period is 41 days.";
                let from = fixture.text.find(clause).unwrap();
                assert_eq!(&saved_text[..from], &fixture.text[..from]);
                assert!(saved_text.contains("42 days"));
                assert_eq!(
                    &saved_text[from + "Notice period is 42 days.".len()..],
                    &fixture.text[from + clause.len()..]
                );
            }
            (_, staged) => panic!(
                "unexpected proposal for {}: {}",
                scenario.label(),
                staged_label(&staged)
            ),
        }
    }
    connector::force_runner(None);
}

#[test]
#[ignore = "cancels a native Codex turn after the production runner starts"]
fn windows_workspace_codex_cancellation() {
    let fixture = Fixture::new();
    let history = HistoryStore::new(&fixture.root.join("chat"), &fixture.workspace).unwrap();
    let (mut chat, id) = prepare_codex(&fixture, &history, Scenario::Cancel);
    let ready = Arc::new(AtomicBool::new(false));
    chat.approve_with(
        &id,
        &fixture.workspace,
        &[],
        &history,
        &Offline {
            scenario: Scenario::Cancel,
            late_line: fixture.late_line,
            ready: ready.clone(),
            observed_read: Arc::new(AtomicBool::new(false)),
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready.load(Ordering::Acquire) {
        match chat.poll(&id, &fixture.workspace, &[], &history) {
            Ok(Update::Failed { error, .. }) => {
                panic!("native runner failed before becoming ready: {error}")
            }
            Ok(Update::Done { .. } | Update::Revoked) => {
                panic!("native runner finished before becoming ready")
            }
            Ok(_) => {}
            Err(error) => panic!("could not observe native runner startup: {error}"),
        }
        assert!(
            Instant::now() < deadline,
            "native runner never became ready"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(history.acquire_turn_lease().is_err());
    chat.cancel(&id, &history).unwrap();
    assert!(
        !fixture.workspace.record.roots[0]
            .join("Comments.md")
            .exists()
    );
    match chat.poll(&id, &fixture.workspace, &[], &history) {
        Ok(Update::Failed { .. } | Update::Revoked) | Err(_) => {}
        Ok(_) => panic!("cancelled turn published a result"),
    }
    assert!(history.acquire_turn_lease().is_ok());
    connector::force_runner(None);
}

#[test]
#[ignore = "cancels a contained helper after its readiness signal"]
fn windows_workspace_cancellation_drains_the_job() {
    let (_runtime, program) = install_probe(false);
    let container = Container::create("workspace-cancel").unwrap();
    let ready = container.folder().join("ready.txt");
    let child_record = container.folder().join("child.txt");
    let args = [
        OsString::from("--wait"),
        ready.as_os_str().to_owned(),
        child_record.as_os_str().to_owned(),
    ];
    let env = probe_env(container.folder());
    let capability = sandbox::capability(sandbox::RUNTIME_CAPABILITY).unwrap();
    let mut child = sandbox::spawn(
        &container,
        &Launch {
            program: &program,
            args: &args,
            env: &env,
            directory: container.folder(),
            capabilities: &[capability],
            stdin: Stream::Null,
            stdout: Stream::Null,
            stderr: Stream::Null,
            limits: Limits {
                processes: Some(4),
                ..Limits::default()
            },
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready.exists() {
        if let Some(code) = child.try_wait().unwrap() {
            panic!("helper exited {code} before becoming ready");
        }
        assert!(Instant::now() < deadline, "helper never became ready");
        std::thread::sleep(Duration::from_millis(10));
    }
    let descendant = fs::read_to_string(&child_record).unwrap();
    let pid: u32 = descendant.trim().parse().expect("descendant pid");
    assert!(process_running(pid).expect("could not observe the running descendant"));
    child
        .drain_workspace()
        .expect("native workspace job drained");
    assert!(child.try_wait().unwrap().is_some());
    assert!(
        !process_running(pid).expect("could not observe the descendant process after drain"),
        "descendant {pid} survived job cancel"
    );
}

fn process_running(pid: u32) -> std::io::Result<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(false)
        } else {
            Err(error)
        };
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(code == STILL_ACTIVE as u32)
}

struct VolumeCanary(PathBuf);

impl Drop for VolumeCanary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "starts contained Codex and projects a synthetic Windows workspace"]
fn windows_workspace_codex_launch() {
    crate::agent::codex::check_runtime().expect("mediated Codex --version");
    let fixture = Fixture::new();
    let view = fixture.root.join("view");
    fixture
        .grant
        .project(
            &view,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    assert!(view.join("root-0/Contract.md").is_file());
}

#[test]
#[ignore = "runs the Windows Codex sign-in preflight without an account"]
fn windows_workspace_codex_app_server_initializes() {
    crate::agent::codex::check_app_server().expect("mediated Codex App Server preflight");
}
