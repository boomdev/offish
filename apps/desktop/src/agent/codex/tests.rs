use super::*;
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn accepts_qualified_and_newer_cli_versions() {
    assert!(supported_version(b"codex-cli 0.172.0\n"));
    assert!(supported_version(b"codex-cli 0.174.0\r\n"));
    assert!(supported_version(b"codex-cli 1.0.0"));
}

#[cfg(target_os = "linux")]
#[test]
fn discovers_newest_mise_install_and_skips_wrappers() {
    let scratch = env::temp_dir().join(format!("offish-codex-discovery-{}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let shim_dir = scratch.join("shims");
    let native_dir = scratch.join("native");
    let mise_data = scratch.join("mise-data");
    let minimum = mise_data
        .join("installs/codex")
        .join(MINIMUM_CODEX_VERSION.to_string())
        .join("bin/codex");
    fs::create_dir(&shim_dir).unwrap();
    fs::create_dir(&native_dir).unwrap();
    fs::create_dir_all(minimum.parent().unwrap()).unwrap();
    let newer = mise_data
        .join("installs/codex/0.200.0/bin")
        .join(EXECUTABLE);
    fs::create_dir_all(newer.parent().unwrap()).unwrap();
    let direct = native_dir.join("codex");
    let mise = scratch.join("mise");
    for file in [&minimum, &newer, &direct, &mise] {
        fs::write(file, b"\x7fELF").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let shim = shim_dir.join("codex");
    std::os::unix::fs::symlink(&mise, &shim).unwrap();
    let search = [shim_dir, native_dir];
    assert_eq!(
        resolve_binary(None, Some(&mise_data), search.clone()).unwrap(),
        newer
    );
    assert_eq!(resolve_binary(None, None, search.clone()).unwrap(), direct);
    assert_eq!(
        resolve_binary(Some(&direct), Some(&mise_data), search.clone()).unwrap(),
        direct
    );
    assert!(resolve_binary(Some(&shim), Some(&mise_data), search).is_err());
}

#[cfg(windows)]
#[test]
fn discovers_newest_mise_install_and_skips_wrappers() {
    let scratch = env::temp_dir().join(format!("offish-codex-discovery-{}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let scratch = crate::platform::canonicalize(&scratch).unwrap();
    let wrapper_dir = scratch.join("wrappers");
    let native_dir = scratch.join("native");
    let mise_data = scratch.join("mise-data");
    let minimum = mise_data
        .join("installs/codex")
        .join(MINIMUM_CODEX_VERSION.to_string())
        .join("bin/codex.exe");
    fs::create_dir(&wrapper_dir).unwrap();
    fs::create_dir(&native_dir).unwrap();
    fs::create_dir_all(minimum.parent().unwrap()).unwrap();
    let newer = mise_data
        .join("installs/codex/0.200.0/bin")
        .join(EXECUTABLE);
    fs::create_dir_all(newer.parent().unwrap()).unwrap();
    let direct = native_dir.join("codex.exe");
    for file in [&minimum, &newer, &direct] {
        fs::write(file, b"MZ").unwrap();
    }
    fs::write(wrapper_dir.join("codex.exe"), b"@echo off").unwrap();
    fs::write(wrapper_dir.join("codex.cmd"), b"@echo off").unwrap();
    let mise = scratch.join("mise.exe");
    fs::write(&mise, b"MZ").unwrap();
    let search = [wrapper_dir, native_dir];
    assert_eq!(
        resolve_binary(None, Some(&mise_data), search.clone()).unwrap(),
        crate::platform::canonicalize(&newer).unwrap()
    );
    assert_eq!(
        resolve_binary(None, None, search.clone()).unwrap(),
        crate::platform::canonicalize(&direct).unwrap()
    );
    assert!(resolve_binary(Some(&mise), Some(&mise_data), search).is_err());
}

#[cfg(target_os = "linux")]
fn fixture(frames: &[Value]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("printf '%s\\n' \"$@\"")
        .arg("codex-fixture");
    command.args(frames.iter().map(Value::to_string));
    command
}

/// Print each frame on a line, then keep reading input when `drain` is set.
#[cfg(windows)]
fn printer(frames: &[String], drain: bool) -> Command {
    use std::os::windows::process::CommandExt;
    static SERIAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let directory = env::temp_dir().join(format!("offish-codex-frames-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!(
        "{}.jsonl",
        SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut lines = String::new();
    for frame in frames {
        lines.push_str(frame);
        lines.push('\n');
    }
    fs::write(&path, lines).unwrap();
    let mut command = Command::new("cmd.exe");
    command.raw_arg(format!(
        "/d /c type \"{}\"{}",
        path.display(),
        if drain { " & sort >NUL" } else { "" }
    ));
    command
}

/// Frames written to a file when the fixture starts, so tests can append.
#[cfg(windows)]
struct Fixture {
    frames: Vec<String>,
    drain: bool,
}

#[cfg(windows)]
impl Fixture {
    fn arg(&mut self, frame: impl Into<String>) -> &mut Self {
        self.frames.push(frame.into());
        self
    }
}

#[cfg(windows)]
impl Spawn for Fixture {
    fn start(&mut self) -> io::Result<(Process, Input, Output)> {
        printer(&self.frames, self.drain).start()
    }
}

#[cfg(windows)]
fn fixture(frames: &[Value]) -> Fixture {
    Fixture {
        frames: frames.iter().map(Value::to_string).collect(),
        drain: false,
    }
}

#[test]
fn only_completed_matching_turn_can_return_a_replacement() {
    let reply =
        json!({"summary":"Schedule revised.", "replacement":"Plan for December."}).to_string();
    let mut command = fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread","turnId":"other","tokenUsage":{"last":{"totalTokens":999}}}}),
        json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread","turnId":"turn","tokenUsage":{"last":{"totalTokens":42},"total":{"totalTokens":700},"modelContextWindow":8192}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn",
            "item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"other","turnId":"turn","itemId":"answer","delta":"ignored"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn",
            "item":{"id":"note","type":"agentMessage","phase":"commentary"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"note","delta":"{\"summary\":\"commentary\"}"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn",
            "item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
    ]);
    for (index, chunk) in reply.as_bytes().chunks(9).enumerate() {
        let delta = String::from_utf8(chunk.to_vec()).unwrap();
        command.arg(
            json!({"method":"item/agentMessage/delta","params":{
                "threadId":"thread","turnId":"turn","itemId":"answer","delta":delta
            }})
            .to_string(),
        );
        if index == 0 {
            command.arg(json!({"method":"item/agentMessage/delta","params":{
                "threadId":"thread","turnId":"late","itemId":"answer","delta":"{\"summary\":\"late\"}"
            }}).to_string());
        }
    }
    command.arg(
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn",
        "item":{"id":"answer","type":"agentMessage","phase":"finalAnswer","text":reply}}})
        .to_string(),
    );
    command.arg(json!({"method":"turn/completed","params":{"threadId":"other","turn":{"id":"turn","status":"failed"}}}).to_string());
    command.arg(json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}).to_string());
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    let (tx, rx) = mpsc::channel();
    server.usage_tx = Some(tx);
    let mut preview = String::new();
    let output = finish_turn(&mut server, "thread", "", |text| preview.push_str(text)).unwrap();
    let Event::Usage(usage) = rx.try_recv().unwrap() else {
        panic!("expected usage")
    };
    assert_eq!(
        (usage.last, usage.session, usage.window),
        (Some(42), Some(700), Some(8192))
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(preview, "Schedule revised.");
    assert!(!preview.contains("Plan for December."));
    assert!(!preview.contains("commentary"));
    assert!(!preview.contains("late"));
    assert_eq!(output.summary, "Schedule revised.");
    assert_eq!(output.replacement.as_deref(), Some("Plan for December."));
}

#[test]
fn summary_preview_decodes_split_escapes_and_suppresses_credentials() {
    let raw = r#"{"requires_edit":false,"summary":"A\nB\\C\"D\u0045\uD83D\uDE00"}"#;
    let expected = "A\nB\\C\"D\u{0045}\u{1F600}";
    for boundary in 0..=raw.len() {
        let mut preview = SummaryPreview::default();
        let mut shown = String::new();
        for part in [&raw[..boundary], &raw[boundary..]] {
            if let Some(next) = preview.push(part, "") {
                shown.push_str(&next);
            }
        }
        assert_eq!(shown, expected, "split at {boundary}");
    }
    assert!(!expected.contains('{'));

    let mut leaked = String::new();
    let escaped = r#"{"summary":"prefix \u0073ekret-token"}"#;
    for boundary in 0..=escaped.len() {
        let mut hidden = SummaryPreview::default();
        leaked.clear();
        for part in [&escaped[..boundary], &escaped[boundary..]] {
            if let Some(next) = hidden.push(part, "sekret-token") {
                leaked.push_str(&next);
            }
        }
        assert!(
            !leaked.contains("sekret-token"),
            "escaped split at {boundary}"
        );
    }
    let secret = "k".repeat(180);
    let shown = SummaryPreview::default()
        .push(r#"{"summary":"Hi"}"#, &secret)
        .unwrap();
    assert_eq!(shown, "Hi");
    assert!(
        SummaryPreview::default()
            .push("{\"summary\":\"bad\nb\"}", "")
            .is_none()
    );
    assert!(
        SummaryPreview::default()
            .push(r#"{"summary":{"nested":true}}"#, "")
            .is_none()
    );
    let mut huge = SummaryPreview::default();
    assert!(huge.push(&" ".repeat(PREVIEW_SCAN_LIMIT + 1), "").is_none());
    let exact = format!("{{\"summary\":\"{}\"}}", "a".repeat(SUMMARY_LIMIT));
    assert_eq!(
        SummaryPreview::default().push(&exact, "").unwrap(),
        "a".repeat(SUMMARY_LIMIT)
    );
    let over = format!("{{\"summary\":\"{}é\"}}", "a".repeat(SUMMARY_LIMIT - 1));
    assert!(SummaryPreview::default().push(&over, "").is_none());
}

#[test]
fn preview_requires_a_final_answer_phase_and_a_matching_item() {
    let reply = r#"{"summary":"Safe answer.","requires_edit":false}"#;
    let frames = vec![
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"other","turnId":"turn","item":{"id":"foreign","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","delta":"{\"summary\":\"missing id\"}"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"bare","type":"agentMessage"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"bare","delta":"{\"summary\":\"no phase\"}"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"odd","type":"agentMessage","phase":"draft"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"odd","delta":"{\"summary\":\"unfamiliar\"}"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"note","type":"agentMessage","phase":"commentary"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"note","delta":"{\"summary\":\"commentary\"}"}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"think","type":"reasoning"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"answer","delta":reply}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"second","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"second","delta":"{\"summary\":\"duplicate\"}"}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer","text":reply}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"answer","delta":"{\"summary\":\"late\"}"}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ];
    let mut command = fixture(&frames);
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    let mut preview = String::new();
    let output = finish_turn(&mut server, "thread", "sekret-token", |text| {
        preview.push_str(text)
    })
    .unwrap();
    assert_eq!(preview, "Safe answer.");
    assert_eq!(output.summary, "Safe answer.");
}

fn finish_fixture(frames: &[Value]) -> io::Result<Reply> {
    let mut command = fixture(frames);
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    finish_turn(&mut server, "thread", "", |_| {})
}

#[test]
fn closed_server_output_is_distinct_from_an_invalid_reply() {
    let result = finish_fixture(&[json!({"id":3,"result":{"turn":{"id":"turn"}}})]);
    let error = result.err().expect("server exited before turn completion");
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    assert!(error.to_string().contains("closed its connection"));
}

#[test]
fn the_terminal_reply_stays_bound_to_the_tracked_answer() {
    let tracked = r#"{"summary":"Tracked answer.","requires_edit":false}"#;
    let other = r#"{"summary":"Other answer.","requires_edit":false}"#;
    let output = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"other","type":"agentMessage","phase":"final_answer","text":other}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer","text":tracked}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ])
    .unwrap();
    assert_eq!(output.summary, "Tracked answer.");

    let Err(missing) = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"other","type":"agentMessage","phase":"final_answer","text":other}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ]) else {
        panic!("a different item must not complete the tracked answer");
    };
    let missing = missing.to_string();
    assert_eq!(
        missing,
        "The Codex App Server could not complete the protocol."
    );

    let fallback = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"legacy","type":"agentMessage","text":tracked}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ])
    .unwrap();
    assert_eq!(fallback.summary, "Tracked answer.");

    for phase in ["commentary", "draft"] {
        let Err(rejected) = finish_fixture(&[
            json!({"id":3,"result":{"turn":{"id":"turn"}}}),
            json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"note","type":"agentMessage","phase":phase,"text":tracked}}}),
            json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
        ]) else {
            panic!("phase {phase} must not become the final answer");
        };
        let rejected = rejected.to_string();
        assert_eq!(
            rejected,
            "The Codex App Server could not complete the protocol."
        );
    }
}

#[test]
fn a_tracked_answer_cannot_finish_with_an_earlier_fallback_reply() {
    let reply = r#"{"summary":"Earlier reply.","requires_edit":false}"#;
    let result = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"legacy","type":"agentMessage","text":reply}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","itemId":"answer","delta":"{\"summary\":\"Tracked preview\"}"}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ]);
    assert!(result.is_err());
}

#[test]
fn conflicting_completion_frames_for_the_tracked_answer_fail() {
    let first = r#"{"summary":"First completion.","requires_edit":false}"#;
    let other = r#"{"summary":"Conflicting completion.","requires_edit":false}"#;
    let result = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer","text":first}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"answer","type":"agentMessage","phase":"final_answer","text":other}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ]);
    assert!(result.is_err());
}

#[test]
fn a_foreign_turn_tool_does_not_fail_the_active_answer() {
    let reply = r#"{"summary":"Still here.","requires_edit":false}"#;
    let output = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"other","item":{"id":"cmd","type":"commandExecution"}}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":"legacy","type":"agentMessage","text":reply}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ])
    .unwrap();
    assert_eq!(output.summary, "Still here.");

    let Err(active) = finish_fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"id":"cmd","type":"commandExecution"}}}),
    ]) else {
        panic!("an active-turn tool must fail the turn");
    };
    let active = active.to_string();
    assert!(active.contains("outside this conversation"));
    assert!(!active.contains("commandExecution"));
}

#[test]
fn unsolicited_server_requests_and_late_frames_are_refused() {
    let mut command =
        fixture(&[json!({"id":7,"method":"item/tool/call","params":{"message":"SECRET_CANARY"}})]);
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    let error = server.frame().unwrap_err().to_string();
    assert!(error.contains("outside this conversation"));
    assert!(!error.contains("SECRET_CANARY"));
    stop.store(true, Ordering::Release);
    assert_eq!(
        server.frame().unwrap_err().to_string(),
        "Codex turn cancelled."
    );
}

#[test]
#[ignore = "requires installed Codex App Server, no live credentials"]
fn pinned_research_turn_uses_the_production_transport_offline() {
    use crate::{
        workspace::research::Grant,
        workspaces::{ActiveWorkspace, SavedWorkspace},
    };

    let scratch = env::temp_dir().join(format!(
        "offish-native-research-{}",
        auth::random().unwrap()
    ));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let notes = scratch.join("notes");
    fs::create_dir(&notes).unwrap();
    fs::write(notes.join("alpha.md"), "Launch note: follow BETA-KEY.\n").unwrap();
    fs::write(notes.join("beta.md"), "BETA-KEY confirms 14 December.\n").unwrap();
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            // Temporary paths can be aliases, including Windows short names.
            // Use the same canonical roots as the desktop folder picker.
            roots: crate::workspaces::canonical_roots(vec![notes]).unwrap(),
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &scratch.join("recovery"),
    );
    let grant = Arc::new(Mutex::new(
        Grant::prepare(&workspace, &[], "workspace", None, false).unwrap(),
    ));

    let function = |name: &str, arguments: Value, id: &str| {
        let item = json!({"type":"function_call","id":format!("fc_{id}"),"call_id":id,"name":name,
            "arguments":arguments.to_string(),"status":"completed"});
        let mut initial = item.clone();
        initial["arguments"] = json!("");
        let body = sse(&[
            (
                "response.output_item.added",
                json!({"type":"response.output_item.added","output_index":0,"item":initial}),
            ),
            (
                "response.function_call_arguments.done",
                json!({"type":"response.function_call_arguments.done","output_index":0,"item_id":item["id"],"arguments":item["arguments"]}),
            ),
            (
                "response.output_item.done",
                json!({"type":"response.output_item.done","output_index":0,"item":item}),
            ),
            (
                "response.completed",
                json!({"type":"response.completed","response":{"id":format!("resp_{id}"),"status":"completed","output":[item]}}),
            ),
        ]);
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
        )
        .into_bytes()
    };
    let responses = [
        function("search_text", json!({"query":"Launch note"}), "search"),
        function(
            "read_excerpt",
            json!({"path":"root-0/beta.md","start_line":1,"end_line":1}),
            "read",
        ),
        scripted_http(
            json!({"summary":"The launch note points to BETA-KEY, which confirms 14 December (root-0/alpha.md:1, root-0/beta.md:1).","requires_edit":false}),
        ),
    ];
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = calls.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(30);
    let relay = relay::Relay::mediated_fixture(
        relay::ToolScope::Workspace,
        deadline,
        stop.clone(),
        Arc::new(move |body| {
            let req: Value = serde_json::from_slice(body).unwrap();
            let tools = req["tools"].as_array().unwrap();
            for name in ["search_text", "read_excerpt"] {
                assert!(
                    tools.iter().any(|tool| tool["name"] == name),
                    "missing {name}"
                );
            }
            let body = String::from_utf8_lossy(body);
            let index = observed.fetch_add(1, Ordering::AcqRel);
            match index {
                0 if body.contains("search_text") && !body.contains("BETA-KEY") => {}
                1 if body.contains("root-0/alpha.md") && body.contains("follow BETA-KEY") => {}
                2 if body.contains("root-0/beta.md")
                    && body.contains("BETA-KEY confirms 14 December") => {}
                _ => return Err(protocol_error()),
            }
            Ok(responses[index].clone())
        }),
    )
    .unwrap();
    let mut command = mediated_command(&binary().unwrap(), Some(&relay), None).unwrap();
    let mut server = Transport::spawn(command.args(CONFIG), &stop, deadline).unwrap();
    server.research = Some(grant.clone());
    let start = open_thread(
        &mut server,
        MODEL,
        Mode::Ask,
        true,
        false,
        false,
        false,
        None,
        true,
        false,
    )
    .unwrap();
    let thread = start["thread"]["id"].as_str().unwrap();
    server.send(json!({"id":3,"method":"turn/start","params":{
        "threadId":thread,
        "input":[{"type":"text","text":"Follow the clue in the launch note.","text_elements":[]}],
        "outputSchema":reply_schema(Mode::Ask)
    }})).unwrap();
    let answer = finish_turn(&mut server, thread, "synthetic", |_| {}).unwrap();
    assert!(answer.summary.contains("14 December"));
    assert!(answer.summary.contains("root-0/alpha.md:1"));
    assert!(answer.summary.contains("root-0/beta.md:1"));
    assert_eq!(calls.load(Ordering::Acquire), 3);
    let grant = grant.lock().unwrap();
    assert_eq!(
        grant
            .sources
            .iter()
            .map(|source| source.path.as_str())
            .collect::<Vec<_>>(),
        ["root-0/alpha.md", "root-0/beta.md"],
    );
}

#[cfg_attr(windows, allow(dead_code))]
fn chunked(body: &str) -> String {
    format!("{:X}\r\n{body}\r\n", body.len())
}

#[cfg_attr(windows, allow(dead_code))]
fn sse(events: &[(&str, Value)]) -> String {
    events
        .iter()
        .map(|(name, payload)| format!("event: {name}\ndata: {payload}\n\n"))
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn code_mode_call(call_id: &str, javascript: &str) -> Vec<u8> {
    let response_id = format!("resp_{call_id}");
    let item = json!({
        "type": "custom_tool_call", "id": format!("ctc_{call_id}"), "call_id": call_id,
        "namespace": "functions", "name": "exec", "input": javascript, "status": "completed"
    });
    let mut response =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".to_vec();
    response.extend(sse(&[
        ("response.created", json!({"type":"response.created","response":{"id":response_id,"status":"in_progress"}})),
        ("response.output_item.added", json!({"type":"response.output_item.added","output_index":0,"item":item})),
        ("response.output_item.done", json!({"type":"response.output_item.done","output_index":0,"item":item})),
        ("response.completed", json!({"type":"response.completed","response":{"id":response_id,"status":"completed","output":[item]}})),
    ]).into_bytes());
    response
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the pinned static Codex binary and a Linux bubblewrap installation"]
fn pinned_answer_streams_before_the_final_completion() {
    let visible = "Visible prepared answer";
    let answer = format!(r#"{{"summary":"{visible}","requires_edit":false}}"#);
    let visible_at = answer.find(visible).unwrap();
    let prefix = &answer[..visible_at];
    let suffix = &answer[visible_at + visible.len()..];
    let release = Arc::new(AtomicBool::new(false));
    let gate = Arc::clone(&release);
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(20);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{}",
        chunked(&sse(&[
            (
                "response.created",
                json!({"type":"response.created","response":{"id":"resp_stream","status":"in_progress"}})
            ),
            (
                "response.output_item.added",
                json!({"type":"response.output_item.added","output_index":0,"item":{
                    "type":"message","id":"msg_final","role":"assistant","status":"in_progress",
                    "phase":"final_answer",
                    "content":[{"type":"output_text","text":"","annotations":[]}]
                }})
            ),
            (
                "response.output_text.delta",
                json!({"type":"response.output_text.delta","item_id":"msg_final","output_index":0,"content_index":0,"delta":prefix})
            ),
            (
                "response.output_text.delta",
                json!({"type":"response.output_text.delta","item_id":"msg_final","output_index":0,"content_index":0,"delta":visible})
            ),
        ]))
    );
    let tail = format!(
        "{}0\r\n\r\n",
        chunked(&sse(&[
            (
                "response.output_text.delta",
                json!({"type":"response.output_text.delta","item_id":"msg_final","output_index":0,"content_index":0,"delta":suffix})
            ),
            (
                "response.output_text.done",
                json!({"type":"response.output_text.done","item_id":"msg_final","output_index":0,"content_index":0,"text":answer})
            ),
            (
                "response.output_item.done",
                json!({"type":"response.output_item.done","output_index":0,"item":{
                "type":"message","id":"msg_final","role":"assistant","status":"completed",
                "phase":"final_answer",
                "content":[{"type":"output_text","text":answer,"annotations":[]}]
                }})
            ),
            (
                "response.completed",
                json!({"type":"response.completed","response":{
                    "id":"resp_stream","status":"completed","output":[{
                "type":"message","id":"msg_final","role":"assistant","status":"completed",
                "phase":"final_answer",
                "content":[{"type":"output_text","text":answer,"annotations":[]}]
                    }]
                }})
            ),
        ]))
    );
    let relay = relay::Relay::start_staged(
        relay::Policy::Ordinary,
        deadline,
        stop.clone(),
        Arc::new(move |_| {
            Ok(relay::StagedResponse {
                head: head.clone().into_bytes(),
                tail: tail.clone().into_bytes(),
                release: Arc::clone(&gate),
            })
        }),
    )
    .unwrap();
    let mut command = sandbox(&binary().unwrap(), Some(&relay)).unwrap();
    let mut server = Transport::spawn(
        command.env("ACCESS_TOKEN", "synthetic").args(CONFIG),
        &stop,
        deadline,
    )
    .unwrap();
    let start = open_thread(
        &mut server,
        MODEL,
        Mode::Ask,
        false,
        false,
        false,
        false,
        None,
        true,
        false,
    )
    .unwrap();
    let thread = start["thread"]["id"].as_str().unwrap();
    server
        .send(json!({"id":3,"method":"turn/start","params":{
            "threadId":thread,
            "input":[{"type":"text","text":"Say the synthetic answer.","text_elements":[]}],
            "outputSchema":reply_schema(Mode::Ask)
        }}))
        .unwrap();
    let mut shown = String::new();
    let mut preview_before_completion = false;
    let final_answer = finish_turn(&mut server, thread, "synthetic", |text| {
        if !release.load(Ordering::Acquire) {
            preview_before_completion = true;
        }
        shown.push_str(text);
        if !shown.is_empty() {
            release.store(true, Ordering::Release);
        }
    })
    .unwrap_or_else(|error| panic!("{error}; preview={shown:?}"));
    assert!(preview_before_completion);
    assert_eq!(shown, visible);
    assert!(!shown.contains("requires_edit"));
    assert!(!shown.contains("replacement"));
    assert_eq!(final_answer.summary, visible);
    assert_eq!(final_answer.requires_edit, Some(false));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the pinned static Codex binary and a Linux bubblewrap installation"]
fn pinned_binary_initializes_and_starts_an_ephemeral_thread_offline() {
    let binary = binary().unwrap();
    let stop = AtomicBool::new(false);
    verify_version(&binary, &stop).unwrap();
    let mut command = sandbox(&binary, None).unwrap();
    let mut server = Transport::spawn(
        command.args(CONFIG),
        &stop,
        Instant::now() + Duration::from_secs(15),
    )
    .unwrap();
    let result = open_thread(
        &mut server,
        MODEL,
        Mode::Edit,
        false,
        false,
        false,
        false,
        None,
        true,
        false,
    )
    .unwrap();
    assert!(
        result
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .is_some()
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a static C compiler and a Linux bubblewrap installation"]
fn sandbox_hides_the_workspace_and_refuses_direct_writes() {
    let scratch = env::temp_dir().join(format!("offish-sandbox-check-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());

    let canary = scratch.join("private.md");
    std::fs::write(&canary, "host-private fixture").unwrap();
    let source = scratch.join("probe.c");
    let executable = scratch.join("probe");
    std::fs::write(
        &source,
        r#"
#include <fcntl.h>
#include <arpa/inet.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc != 3 || getenv("OFFISH_TEST_PRIVATE") || getenv("DBUS_SESSION_BUS_ADDRESS")) return 1;
    if (open(argv[1], O_RDONLY) != -1) return 2;
    if (open(argv[1], O_WRONLY) != -1) return 3;
    if (open("/app/codex", O_WRONLY) != -1) return 4;
    if (open("/app/new", O_WRONLY | O_CREAT, 0600) != -1) return 5;
    int scratch = open("/tmp/codex/check", O_WRONLY | O_CREAT, 0600);
    if (scratch == -1) return 6;
    close(scratch);
    struct sockaddr_in host = { .sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK),
                                .sin_port = htons(atoi(argv[2])) };
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0 || connect(fd, (struct sockaddr *)&host, sizeof(host)) != -1 || errno != ECONNREFUSED) return 7;
    puts("isolated");
    return 0;
}
"#,
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .arg("-static")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .status()
            .unwrap()
            .success()
    );
    let relay = relay::Relay::start(
        "test",
        Instant::now() + Duration::from_secs(30),
        Arc::new(AtomicBool::new(false)),
        relay::Policy::Ordinary,
    )
    .unwrap();
    let mut command = sandbox(&executable, Some(&relay)).unwrap();
    let stop = AtomicBool::new(false);
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();
    let mut server = Transport::spawn(
        command.arg(&canary).arg(port.to_string()),
        &stop,
        Instant::now() + Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(server.line().unwrap(), b"isolated\n");
    assert_eq!(
        std::fs::read_to_string(canary).unwrap(),
        "host-private fixture"
    );
}

#[test]
fn model_options_combine_account_visibility_with_runtime_capabilities() {
    let account = json!({"models":[
        {"slug":"first","visibility":"list","display_name":"First"},
        {"slug":"second","visibility":"list","display_name":"Second"},
        {"slug":"hidden","visibility":"hidden"}
    ]});
    let runtime = json!({"data":[
        {"model":"first","hidden":false,"defaultReasoningEffort":"medium",
         "supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"high"}],
         "serviceTiers":[{"id":"priority"}]},
        {"model":"second","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"low"}]}
    ]});
    let models = choices(Some(&account), &runtime);
    assert_eq!(models.len(), 2);
    assert_eq!(choices(None, &runtime).len(), 2);
    assert!(models[0].fast);
    assert!(!models[1].fast);
    assert!(!models[0].image_input);
    assert!(!models[1].image_input);
    let mut settings = Settings {
        model: Some("first".into()),
        effort: Some("high".into()),
        fast: true,
    };
    assert_eq!(
        turn_settings(&settings, &models).unwrap(),
        ("first".into(), Some("high".into()), "priority".into())
    );
    settings.model = Some("second".into());
    assert!(turn_settings(&settings, &models).is_err());
    settings.effort = Some("low".into());
    assert!(turn_settings(&settings, &models).is_err());
    settings.fast = false;
    assert_eq!(turn_settings(&settings, &models).unwrap().2, "default");
}

#[test]
fn model_options_track_image_input_and_reject_non_image_model_for_pdf_turn() {
    let account = json!({"models":[
        {"slug":"vision-model","visibility":"list","display_name":"Vision","input_modalities":["text","image"]},
        {"slug":"text-only","visibility":"list","display_name":"Text Only","input_modalities":["text"]},
        {"slug":"account-blocked","visibility":"list","display_name":"Blocked","input_modalities":["text"]}
    ]});
    let runtime = json!({"data":[
        {"model":"vision-model","hidden":false,"inputModalities":["text","image"],"supportedReasoningEfforts":[{"reasoningEffort":"medium"}]},
        {"model":"text-only","hidden":false,"inputModalities":["text"],"supportedReasoningEfforts":[{"reasoningEffort":"low"}]},
        {"model":"account-blocked","hidden":false,"inputModalities":["text","image"],"supportedReasoningEfforts":[]}
    ]});
    let models = choices(Some(&account), &runtime);
    assert_eq!(models.len(), 3);
    assert!(models[0].image_input);
    assert!(!models[1].image_input);
    assert!(!models[2].image_input);

    let ok = Settings {
        model: Some("vision-model".into()),
        effort: Some("medium".into()),
        fast: false,
    };
    assert_eq!(
        turn_settings_for_image(&ok, &models, true).unwrap().0,
        "vision-model"
    );

    let text_only = Settings {
        model: Some("text-only".into()),
        effort: None,
        fast: false,
    };
    let error = turn_settings_for_image(&text_only, &models, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("image input"), "unexpected error: {error}");

    let blocked = Settings {
        model: Some("account-blocked".into()),
        effort: None,
        fast: false,
    };
    assert!(turn_settings_for_image(&blocked, &models, true).is_err());

    let missing_default = Settings::default();
    assert!(turn_settings_for_image(&missing_default, &models, true).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn pdf_correction_synthetic_upstream_sends_single_page_image_and_body_only() {
    let Ok(binary) = binary() else {
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    if verify_version(&binary, &stop).is_err() {
        return;
    }

    // Build a 2-page PDF where Page 1 has a secret that must NOT be sent when correcting Page 2.
    let mut page1_stream =
        String::from("BT\n/F1 12 Tf\n1 0 0 1 72 720 Tm\n(PAGE-ONE-SECRET) Tj\nET\n");
    let mut page2_stream =
        String::from("BT\n/F1 12 Tf\n1 0 0 1 72 720 Tm\n(PAGE-TWO-VISIBLE) Tj\nET\n");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 2 /Kids [3 0 R 5 0 R] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}endstream", page1_stream.len(), page1_stream),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}endstream", page2_stream.len(), page2_stream),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut pdf_bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (i, obj) in objs.iter().enumerate() {
        offsets.push(pdf_bytes.len());
        pdf_bytes.extend_from_slice(format!("{} 0 obj\n{obj}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf_bytes.len();
    pdf_bytes
        .extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for offset in offsets.iter().skip(1) {
        pdf_bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf_bytes.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    let _ = (&mut page1_stream, &mut page2_stream);

    let max_png = crate::pdf::max_image_bytes_for_relay(
        relay::MAX_BODY,
        REQUEST_ENVELOPE_OVERHEAD + 16 * 1024,
    )
    .unwrap();
    let rendered = crate::pdf::render_pdf_page_isolated(
        &pdf_bytes,
        2,
        2,
        max_png,
        &crate::converter::ImportControl::labelled("PDF test render"),
    )
    .unwrap();
    let expected_b64 =
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &rendered.bytes);
    let data_url = format!("data:image/png;base64,{expected_b64}");

    let captured_body = Arc::new(Mutex::new(Vec::new()));
    let body_sink = Arc::clone(&captured_body);
    let deadline = Instant::now() + Duration::from_secs(60);
    let relay = relay::Relay::mediated_fixture(
        relay::ToolScope::None,
        deadline,
        Arc::clone(&stop),
        Arc::new(move |body| {
            assert!(body.len() <= relay::MAX_BODY);
            *body_sink.lock().unwrap() = body.to_vec();
            Ok(scripted_http(json!({
                "summary": "Corrected page 2 from the rendered image.",
                "replacement": "PAGE-TWO-VISIBLE corrected.\n",
                "create": null
            })))
        }),
    )
    .unwrap();

    let input = json!({
        "request": "Fix extraction on page 2.",
        "document": "PAGE-TWO-EXTRACT\n",
        "document_scope": "pdf page body",
        "creation_folder": null,
        "references": [],
        "folder_references": [],
        "pdf_page": {
            "source_label": "bundle/source/source.pdf",
            "page": 2,
            "page_count": 2,
            "extraction_warning": null
        }
    });
    let mut progress = NativeProgress::NotStarted;
    let reply = turn_with_relay_image(
        &binary,
        "synthetic-token",
        input,
        Some(data_url.clone()),
        Mode::Edit,
        (MODEL.into(), None, "default".into()),
        &stop,
        None,
        |_| {},
        None,
        None,
        None,
        &mut progress,
        &mut |_| {},
        &relay,
        deadline,
    )
    .unwrap();
    assert_eq!(
        reply.replacement.as_deref(),
        Some("PAGE-TWO-VISIBLE corrected.\n")
    );
    assert!(reply.create.is_none());

    let sent: Value = serde_json::from_slice(&captured_body.lock().unwrap()).unwrap();
    let raw = sent.to_string();
    assert!(raw.contains("PAGE-TWO-EXTRACT"));
    assert!(!raw.contains("PAGE-ONE-SECRET"));
    assert!(!raw.contains("%PDF-1.4"));
    let has_image = sent["input"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .any(|part| {
            part["type"] == "input_image" && part["image_url"].as_str() == Some(data_url.as_str())
        });
    assert!(
        has_image,
        "expected input_image with exact rendered PNG data URL"
    );

    // Verify unreadable / unable-to-correct reply leaves replacement null and emits Event::Complete
    let stop2 = Arc::new(AtomicBool::new(false));
    let deadline2 = Instant::now() + Duration::from_secs(60);
    let relay2 = relay::Relay::mediated_fixture(
        relay::ToolScope::None,
        deadline2,
        Arc::clone(&stop2),
        Arc::new(move |_| {
            Ok(scripted_http(json!({
                "summary": "The scanned passage is too blurred to read reliably.",
                "replacement": null,
                "create": null
            })))
        }),
    )
    .unwrap();
    let mut progress2 = NativeProgress::NotStarted;
    let reply2 = turn_with_relay_image(
        &binary,
        "synthetic-token",
        json!({"request":"Fix unreadable scan.","document":"[unreadable]\n","document_scope":"pdf page body","creation_folder":null,"references":[],"folder_references":[]}),
        Some(data_url),
        Mode::Edit,
        (MODEL.into(), None, "default".into()),
        &stop2,
        None,
        |_| {},
        None,
        None,
        None,
        &mut progress2,
        &mut |_| {},
        &relay2,
        deadline2,
    )
    .unwrap();
    assert!(reply2.replacement.is_none());
    assert!(reply2.summary.contains("blurred"));
    assert!(matches!(
        candidate_event(
            Mode::Edit,
            None,
            reply2.replacement,
            reply2.create,
            None,
            None
        )
        .unwrap(),
        Event::Complete
    ));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires signed-in ChatGPT account and network access"]
fn signed_in_pdf_correction_image_turn_check() {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::home_dir().unwrap().join(".local/share"));
    let accounts = auth::AccountStore::new(data.join("org.offish.desktop/siwc"));
    let stop = Arc::new(AtomicBool::new(false));
    let binary = binary().unwrap();
    verify_version(&binary, &stop).unwrap();
    let token = accounts.access_token().unwrap();
    let catalog = available_models(&binary, &token, &stop).unwrap();
    let choice = catalog
        .models
        .iter()
        .find(|entry| entry.image_input)
        .expect("signed-in account should have an image-capable Codex model");
    let stream = "BT\n/F1 18 Tf\n1 0 0 1 72 720 Tm\n(OFFISH-PDF-CHECK-42) Tj\nET\n";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut pdf_bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (i, obj) in objs.iter().enumerate() {
        offsets.push(pdf_bytes.len());
        pdf_bytes.extend_from_slice(format!("{} 0 obj\n{obj}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf_bytes.len();
    pdf_bytes
        .extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for offset in offsets.iter().skip(1) {
        pdf_bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf_bytes.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    let rendered = crate::pdf::render_pdf_page_isolated(
        &pdf_bytes,
        1,
        1,
        crate::pdf::MAX_PAGE_IMAGE_BYTES,
        &crate::converter::ImportControl::labelled("PDF signed-in check"),
    )
    .unwrap();
    let data_url = format!(
        "data:image/png;base64,{}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &rendered.bytes)
    );
    let mut progress = NativeProgress::NotStarted;
    let reply = turn_with_image(
        &binary,
        &token,
        json!({
            "request": "Replace the garbled token with the exact text visible in the page image.",
            "document": "OFFISH-PDF-GARBLED\n",
            "document_scope": "pdf page body",
            "creation_folder": null,
            "references": [],
            "folder_references": []
        }),
        Some(data_url),
        Mode::Edit,
        (choice.model.clone(), None, "default".into()),
        &stop,
        None,
        |_| {},
        None,
        None,
        None,
        &mut progress,
        &mut |_| {},
    )
    .unwrap();
    assert!(
        reply
            .replacement
            .as_deref()
            .is_some_and(|text| text.contains("OFFISH-PDF-CHECK-42")),
        "expected corrected text from image, got: {:?}",
        reply.replacement
    );
}

#[test]
fn explicit_documents_fit_as_whole_escaped_bodies_or_remain_references() {
    let mut input = json!({"request":"review", "document_references":[
        {"id":"a"}, {"id":"b"}, {"id":"c"}, {"id":"d"}
    ]});
    let a = "x".repeat(500_000);
    let b = "\\".repeat(150_000);
    let c = "😀\r\n".repeat(12_000);
    attach_documents(
        &mut input,
        &[
            ("a".into(), a.clone()),
            ("b".into(), b),
            ("c".into(), c.clone()),
            ("d".into(), "x".repeat(400_000)),
        ],
    );
    let docs = &input["document_references"];
    assert_eq!(docs[0]["text"], a);
    assert_eq!(docs[1], json!({"id":"b"}));
    assert_eq!(docs[2]["text"], c);
    assert_eq!(docs[3], json!({"id":"d"}));
    assert!(
        json!(input.to_string()).to_string().len() + REQUEST_ENVELOPE_OVERHEAD <= relay::MAX_BODY
    );
}

#[test]
#[ignore = "requires the installed Codex app-server and local relay"]
fn native_edit_forwards_complete_explicit_document_to_synthetic_relay() {
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(15);
    let text = format!(
        "# Contract\n{}Final clause 😀",
        "Notice.\r\n".repeat(28_000)
    );
    let mut input = json!({
        "request":"Review the attached contract in review.md", "creation_folder":"pilot",
        "document_references":[{"id":"a","label":"pilot/contract.md","bytes":text.len()}]
    });
    attach_documents(&mut input, &[("a".into(), text.clone())]);
    let relay = relay::Relay::mediated_fixture(
        relay::ToolScope::Workspace,
        deadline,
        stop.clone(),
        Arc::new(move |body| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let delivered = request["input"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|item| item["content"][0]["text"].as_str())
                .filter_map(|raw| serde_json::from_str::<Value>(raw).ok())
                .any(|value| value["document_references"][0]["text"] == text);
            assert!(delivered);
            Ok(scripted_http(json!({"summary":"Ready","replacement":null,
                "create":{"path":"review.md","text":"Review the final clause."}})))
        }),
    )
    .unwrap();
    let reply = turn_with_relay(
        &binary().unwrap(),
        "synthetic-token",
        input,
        Mode::Edit,
        (MODEL.into(), None, "default".into()),
        &stop,
        None,
        |_| {},
        None,
        None,
        &mut NativeProgress::NotStarted,
        &mut |_| {},
        &relay,
        deadline,
    )
    .unwrap();
    assert_eq!(reply.create.unwrap().path, "review.md");
}

#[test]
fn codex_edit_contract_accepts_one_creation_and_ask_rejects_it() {
    let source = r#"{"summary":"Poem ready for review","replacement":null,"create":{"path":"pilot/assets/happy.md","text":"First\nSecond\nThird\n"}}"#;
    let reply: Reply = serde_json::from_str(source).unwrap();
    let event = candidate_event(
        Mode::Edit,
        None,
        reply.replacement,
        reply.create,
        None,
        None,
    )
    .unwrap();
    let Event::Create(file) = event else {
        panic!("expected create candidate");
    };
    assert_eq!(file.path, "pilot/assets/happy.md");
    assert_eq!(file.text, "First\nSecond\nThird\n");
    let reply: Reply = serde_json::from_str(source).unwrap();
    assert!(candidate_event(Mode::Ask, None, None, reply.create, None, None).is_err());
    let reply: Reply = serde_json::from_str(source).unwrap();
    assert!(
        candidate_event(
            Mode::Edit,
            None,
            Some("replace".into()),
            reply.create,
            None,
            None
        )
        .is_err()
    );
    assert!(candidate_event(Mode::Edit, None, Some("replace".into()), None, None, None).is_err());
    assert!(
        reply_schema(Mode::Ask)["properties"]
            .get("create")
            .is_none()
    );
    assert_eq!(
        reply_schema(Mode::Edit)["properties"]["create"]["required"],
        json!(["path", "text"])
    );
}

#[test]
fn codex_ask_redirects_change_requests_and_preserves_ordinary_answers() {
    let blocked: Reply =
        serde_json::from_str(r#"{"summary":"Editing is unavailable.","requires_edit":true}"#)
            .unwrap();
    assert_eq!(
        reply_text(Mode::Ask, blocked.requires_edit, blocked.summary),
        EDIT_MODE_GUIDANCE
    );

    let answer: Reply =
        serde_json::from_str(r#"{"summary":"Here is a draft to copy.","requires_edit":false}"#)
            .unwrap();
    assert_eq!(
        reply_text(Mode::Ask, answer.requires_edit, answer.summary),
        "Here is a draft to copy."
    );
    assert_eq!(
        reply_schema(Mode::Ask)["required"],
        json!(["summary", "requires_edit"])
    );
    assert!(
        reply_schema(Mode::Edit)["properties"]
            .get("requires_edit")
            .is_none()
    );
}

#[test]
fn native_turns_omit_the_bounded_transcript_and_resume_the_same_thread() {
    let followup = vec![crate::workspace::context::history::FollowUp {
        prompt: "Remember REPLAY-WINDOW-MARKER.".into(),
        answer: "Stored.".into(),
    }];
    let settings = Settings::default();
    let files = Vec::new();
    let ephemeral = ProviderContext {
        prompt: "Recall the approved term.",
        followup: &followup,
        selection: None,
        creation_folder: None,
        mode: Mode::Ask,
        settings: &settings,
        workspace_route: crate::agent::connector::WorkspaceRoute::Dedicated,
        files: &files,
        inline_documents: Vec::new(),
        folders: &[],
        research: None,
        native: None,
        dispatch_state: None,
        working: None,
        pdf_page: None,
    };
    let replay = provider_input(&ephemeral);
    assert!(
        replay["conversation_history"]
            .to_string()
            .contains("REPLAY-WINDOW-MARKER")
    );
    let native = super::super::native::Turn {
        root: PathBuf::from("/tmp/offish-native-root"),
        workspace_root: PathBuf::from("/tmp/offish-native-workspace"),
        workspace_id: 1,
        chat_id: 1,
        generation: 1,
        handle: Some("thread-one".into()),
        state_dir: PathBuf::from("/tmp/offish-native-root/state/chat"),
        profile: PathBuf::from("/tmp/offish-native-profile"),
        owner: "turn".into(),
        canary: "CANARY-SESSION-0000000000000001".into(),
        replay_marker: "REPLAY-WINDOW-0000000000000001".into(),
        recall_prompt: "Recall the approved term.".into(),
        evidence: PathBuf::from("/tmp/offish-native-root/evidence.json"),
        persistent: true,
        policy_epoch: 0,
        working: None,
    };
    let mut resumed = ephemeral;
    resumed.native = Some(native);
    let fresh = provider_input(&resumed);
    assert!(fresh.get("conversation_history").is_none());
    assert_eq!(fresh["request"], "Recall the approved term.");

    resumed.native = None;
    resumed.dispatch_state = Some(Box::new(DispatchState {
        session: Some(ProductionSession {
            state_dir: PathBuf::from("/tmp/offish-production-state"),
            handle: Some("thread-one".into()),
        }),
        research_followup: Vec::new(),
    }));
    let production = provider_input(&resumed);
    assert!(production.get("conversation_history").is_none());
    assert_eq!(production["request"], "Recall the approved term.");

    let matched = json!({"thread":{"id":"thread-one"}});
    assert_eq!(
        accepted_thread(&matched, Some("thread-one")).unwrap(),
        "thread-one"
    );
    let foreign = accepted_thread(&json!({"thread":{"id":"thread-two"}}), Some("thread-one"))
        .unwrap_err()
        .to_string();
    assert!(foreign.contains("did not match"), "{foreign}");

    let frames = [
        json!({"id":1,"result":{}}),
        json!({"id":2,"result":{"thread":{"id":"thread-two"}}}),
    ];
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("printf '%s\\n' \"$1\" \"$2\"; cat >/dev/null")
            .arg("codex-fixture")
            .arg(frames[0].to_string())
            .arg(frames[1].to_string());
        command
    };
    #[cfg(windows)]
    let mut command = Fixture {
        frames: frames.iter().map(Value::to_string).collect(),
        drain: true,
    };
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    let resumed = open_thread(
        &mut server,
        MODEL,
        Mode::Ask,
        false,
        false,
        false,
        false,
        Some("thread-one"),
        false,
        false,
    )
    .unwrap();
    assert!(accepted_thread(&resumed, Some("thread-one")).is_err());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a static Codex installation with its code-mode host and Linux bubblewrap"]
fn native_app_server_researches_after_resume_through_the_local_relay() {
    use crate::{
        workspace::research::Grant,
        workspaces::{ActiveWorkspace, SavedWorkspace},
    };

    let root = env::temp_dir().join(format!(
        "offish-native-transport-{}",
        auth::random().unwrap()
    ));
    fs::create_dir(&root).unwrap();
    let _cleanup = Cleanup(root.clone());
    let first = root.join("first");
    let other = root.join("other");
    let workspace_root = root.join("workspace");
    crate::platform::create_private_dir(&first, false).unwrap();
    crate::platform::create_private_dir(&other, false).unwrap();
    fs::create_dir(&workspace_root).unwrap();
    let notes = workspace_root.join("notes.md");
    fs::write(
        &notes,
        format!(
            "# Notes\nsample before restart\n{}sample on page two\n",
            "sample\n".repeat(7)
        ),
    )
    .unwrap();
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![workspace_root],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &root.join("recovery"),
    );
    let binary = binary().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    verify_version(&binary, &stop).unwrap();
    let marker = "remember OFFISH-NATIVE-TRANSPORT-VALIDATION";
    let run = |state_dir: PathBuf, handle: Option<String>, prompt: &str, mode, evidence| {
        let session = ProductionSession { state_dir, handle };
        let deadline = Instant::now() + Duration::from_secs(8);
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = requests.clone();
        let relay = relay::Relay::start_synthetic(
            relay::Policy::Research,
            deadline,
            stop.clone(),
            Arc::new(move |body| {
                let request: Value = serde_json::from_slice(body).unwrap();
                let index = seen.fetch_add(1, Ordering::AcqRel);
                let input = request["input"].to_string();
                match index {
                    0 => {
                        assert!(!input.contains("conversation_history"));
                        assert!(input.contains("declare const tools: { search_text("));
                        assert_eq!(input.contains(marker), evidence != "No matches.");
                        if evidence == "sample before restart" {
                            assert!(input.contains("case_sensitive") && input.contains("cursor"));
                            return Ok(code_mode_call("search", r#"
                                const args = {query:"SAMPLE", case_sensitive:false};
                                const page = await tools.search_text(args);
                                text(page);
                                const cursor = JSON.stringify(page).match(/next cursor=([0-9a-f]{32})/)[1];
                                text(await tools.search_text({...args, cursor}));
                            "#));
                        }
                        let query = if evidence == "No matches." { "missing" } else { "sample" };
                        Ok(code_mode_call("search", &format!("text(await tools.search_text({{query: {query:?}}}));")))
                    }
                    1 if evidence == "No matches." => {
                        assert_code_mode_result(&request, "search", evidence);
                        Ok(scripted_http(json!({"summary":evidence,"requires_edit":false})))
                    }
                    1 => {
                        assert_code_mode_result(&request, "search", evidence);
                        if evidence == "sample before restart" {
                            assert_code_mode_result(&request, "search", "sample on page two");
                        }
                        let end = if mode == Mode::Edit { 1_000_000 } else { 2 };
                        Ok(code_mode_call("read", &format!(r#"text(await tools.read_excerpt({{path: "root-0/notes.md", start_line: 1, end_line: {end}}}));"#)))
                    }
                    2 => {
                        assert_code_mode_result(&request, "read", evidence);
                        let answer = if mode == Mode::Edit {
                            assert_code_mode_result(&request, "read", "capture_id=capture-2");
                            json!({"summary": evidence,"capture_id":"capture-2","create":null,"replacement":"# Updated\nsample after restart\n"})
                        } else {
                            json!({"summary":evidence,"requires_edit":false})
                        };
                        Ok(scripted_http(answer))
                    }
                    _ => Err(protocol_error()),
                }
            }),
        )
        .unwrap();
        let mut grant =
            Grant::prepare(&workspace, &[], "workspace", None, mode == Mode::Edit).unwrap();
        grant.explicit_capture = true;
        let grant = Arc::new(Mutex::new(grant));
        let mut progress = NativeProgress::NotStarted;
        let result = turn_with_relay(
            &binary,
            "synthetic-token",
            json!({"request":prompt, "task_mode":mode}),
            mode,
            (MODEL.into(), None, "default".into()),
            &stop,
            Some(grant.clone()),
            |_| {},
            None,
            Some(&session),
            &mut progress,
            &mut |_| {},
            &relay,
            deadline,
        )
        .unwrap();
        assert_eq!(result.summary, evidence);
        let expected_requests = if evidence == "No matches." { 2 } else { 3 };
        assert_eq!(requests.load(Ordering::Acquire), expected_requests);
        let grant = grant.lock().unwrap();
        assert_eq!(
            grant.sources.len(),
            match evidence {
                "sample before restart" => 10,
                "No matches." => 0,
                _ => 2,
            }
        );
        if mode == Mode::Edit {
            let capture = grant.capture.clone().expect("full edit capture");
            assert_eq!(capture.path, "root-0/notes.md");
            assert_eq!(capture.text, "# Notes\nsample after restart\n");
            assert!(matches!(
                candidate_event(
                    mode,
                    None,
                    result.replacement,
                    result.create,
                    Some(capture),
                    result.capture_id
                )
                .unwrap(),
                Event::Candidate(_)
            ));
        }
        let NativeProgress::Completed(handle) = progress else {
            panic!("missing completed session")
        };
        handle
    };
    let handle = run(
        first.clone(),
        None,
        marker,
        Mode::Ask,
        "sample before restart",
    );
    // The first turn had no references. A resumed native thread must still
    // have its original read_document declaration for this new attachment.
    let tail = "# Annex A\nLate clause 9d47";
    let contract = format!("{}\n{tail}", "x".repeat(1024 * 1024 - tail.len() - 1));
    let bytes = contract.len();
    let (_, root, _) = workspace.route("root-0/contract.md").unwrap();
    fs::write(Path::new(&root.name).join("contract.md"), &contract).unwrap();
    let mut reader = crate::workspace::context::ContextReader::new(&[]);
    reader.allow_text_references = true;
    reader.mention(root, 0, "contract.md", false, None).unwrap();
    let mut grant = Grant::prepare(&workspace, &[], "workspace", None, false).unwrap();
    grant
        .bind_document(&workspace, reader.references.pop().unwrap())
        .unwrap();
    let _access = grant.activate_documents();
    let doc_id = grant.documents[0].id.clone();
    let input = json!({"request":"Read the final clause.", "task_mode":"ask","document_references":grant.documents});
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut count = 0;
    let relay = relay::Relay::start_synthetic(
        relay::Policy::Research,
        deadline,
        stop.clone(),
        Arc::new(move |body| {
            let request: Value = serde_json::from_slice(body).unwrap();
            let input = request["input"].to_string();
            assert!(input.contains(&doc_id));
            if input.contains("Late clause 9d47") {
                assert_code_mode_result(&request, "late", "Late clause 9d47");
                assert_code_mode_result(&request, "late", "resolved");
                assert_code_mode_result(&request, "late", "outline");
                assert_code_mode_result(&request, "late", "# Annex A");
                Ok(scripted_http(
                    json!({"summary":"Late clause 9d47","requires_edit":false}),
                ))
            } else {
                assert!(input.contains("read_document("));
                assert!(!input.contains("xxxxxxxxxxxxxxxx"));
                Ok(code_mode_call(
                    "late",
                    &format!(
                        r#"
                    const id = {doc_id:?};
                    text(await tools.document_outline({{id}}));
                    text(await tools.lookup_reference({{id, target:"Annex A"}}));
                    text(await tools.read_section({{id, start:{}}}));
                    text(await tools.read_document({{id, start:{}, end:{bytes}}}));
                "#,
                        bytes - tail.len(),
                        bytes - 16
                    ),
                ))
            }
        }),
    )
    .unwrap();
    let grant = Arc::new(Mutex::new(grant));
    let mut progress = NativeProgress::NotStarted;
    let answer = turn_with_relay(
        &binary,
        "synthetic-token",
        input,
        Mode::Ask,
        (MODEL.into(), None, "default".into()),
        &stop,
        Some(grant.clone()),
        |_| {},
        None,
        Some(&ProductionSession {
            state_dir: first.clone(),
            handle: Some(handle.clone()),
        }),
        &mut progress,
        &mut |_| count += 1,
        &relay,
        deadline,
    )
    .unwrap();
    assert_eq!(answer.summary, "Late clause 9d47");
    assert_eq!(grant.lock().unwrap().sources.len(), 4);
    assert_eq!(count, 1);
    drop(relay);
    fs::write(&notes, "# Notes\nsample after restart\n").unwrap();
    assert_eq!(
        run(
            first.clone(),
            Some(handle.clone()),
            "Search again.",
            Mode::Ask,
            "sample after restart"
        ),
        handle
    );
    assert_eq!(
        run(
            first,
            Some(handle.clone()),
            "Find the note and update its heading.",
            Mode::Edit,
            "sample after restart"
        ),
        handle
    );
    assert_ne!(
        run(
            other,
            None,
            "What was the marker?",
            Mode::Ask,
            "No matches."
        ),
        handle
    );
    assert_eq!(
        fs::read_to_string(notes).unwrap(),
        "# Notes\nsample after restart\n"
    );
}

#[cfg(target_os = "linux")]
fn assert_code_mode_result(request: &Value, call_id: &str, evidence: &str) {
    let output = request["input"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|item| item["type"] == "custom_tool_call_output" && item["call_id"] == call_id)
        .expect("code-mode tool result");
    assert!(output["output"].to_string().contains(evidence), "{output}");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "uses the signed-in ChatGPT account and sends synthetic prompts"]
fn signed_in_production_codex_session_resumes() {
    use super::super::{
        Conversation, Request, Staged, Update, accept_chat_hunk, cursor, note_review_decision,
    };
    use crate::{
        workspace::context::history::{HistoryStore, Provider, SessionResume},
        workspaces::{ActiveWorkspace, SavedWorkspace},
    };

    assert_eq!(env::var("OFFISH_TEST_LIVE_CODEX").as_deref(), Ok("1"));
    let root = env::temp_dir().join(format!("offish-native-live-{}", auth::random().unwrap()));
    crate::platform::create_private_dir(&root, false).unwrap();
    let _cleanup = Cleanup(root.clone());
    let workspace_root = root.join("workspace");
    fs::create_dir(&workspace_root).unwrap();
    let accounts = auth::AccountStore::new(root.join("siwc"));
    assert!(!models(&accounts).unwrap().models.is_empty());
    let (_, account) = accounts.bind_turn().unwrap();
    #[cfg(not(target_os = "linux"))]
    let account = format!("native:{account}");
    let cursor = cursor::auth::AccountStore::new(root.join("cursor"));
    let marker = "FERN-TRIANGLE-47";
    let document = "root-0/validation.md";
    let todo_root = root.join("ToDo");
    fs::create_dir(&todo_root).unwrap();
    let initial = "# Synthetic draft\n";
    fs::write(workspace_root.join("validation.md"), initial).unwrap();
    fs::write(
        workspace_root.join("reference.md"),
        "# Reference\nQUARTZ-SEARCH-92 identifies the synthetic site as Alder.\n",
    )
    .unwrap();
    fs::write(
        todo_root.join("errands.md"),
        "# Todo list\n\n- [ ] Buy tea\n",
    )
    .unwrap();
    let cases = [
        (
            format!(
                "Remember this synthetic validation phrase for my next question: {marker}. Reply OK."
            ),
            None,
        ),
        (
            "What exact validation phrase did I ask you to remember? Reply with the phrase.".into(),
            None,
        ),
        (
            "Is there a todo list in this workspace? Give me its filename.".into(),
            None,
        ),
        ("Check now.".into(), None),
        (
            "Search my workspace for QUARTZ-SEARCH-92. What site does it name? Cite the saved file.".into(),
            None,
        ),
        (
            "Replace the selected document with the heading # Rejected draft".into(),
            Some(("Rejected draft", false)),
        ),
        (
            "Find validation.md in my workspace and replace its heading with # Accepted draft".into(),
            Some(("Accepted draft", true)),
        ),
    ];
    for (index, (prompt, edit)) in cases.into_iter().enumerate() {
        if index == 3 {
            fs::rename(todo_root.join("errands.md"), todo_root.join("groceries.md")).unwrap();
        }
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![workspace_root.clone(), todo_root.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &root.join("recovery"),
        );
        let history = HistoryStore::new(&root.join("chat"), &workspace).unwrap();
        if index == 2 {
            let mut grant = crate::workspace::research::Grant::prepare(
                &workspace,
                &[],
                "workspace",
                None,
                false,
            )
            .unwrap();
            let context = grant
                .list_mentioned_folder(
                    &prompt,
                    &AtomicBool::new(false),
                    Instant::now() + Duration::from_secs(2),
                )
                .expect("expected the named folder to match the question");
            assert!(context.contains("errands.md") && context.contains("Buy tea"));
        }
        let (_, document_root, relative) = workspace.route(document).unwrap();
        let mut conversation = Conversation::default();
        let selection = edit.filter(|(_, accept)| !accept).map(
            |_| json!({"path": document, "base": document_root.read(relative).unwrap().revision}),
        );
        let request: Request = serde_json::from_value(json!({
            "provider": "codex", "mode": if edit.is_some() { "edit" } else { "ask" },
            "mentions": [], "prompt": prompt, "selection": selection,
        }))
        .unwrap();
        let message = conversation
            .send_workspace_turn(&workspace, &[], request, &history, &accounts, &cursor)
            .unwrap();
        assert_eq!(
            history
                .dispatched_session_handle(
                    Provider::Codex,
                    &account,
                    &message.id,
                    history.generation().unwrap()
                )
                .unwrap()
                .is_some(),
            !cfg!(target_os = "linux") && index > 0
        );
        let deadline = Instant::now() + Duration::from_secs(125);
        let (reply, staged) = loop {
            match conversation
                .poll(&message.id, &workspace, &[], &history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Update::Done { message, staged } => break (message, staged),
                Update::Failed { error, .. } => panic!("synthetic Codex turn failed: {error}"),
                _ => panic!("synthetic Codex turn did not complete"),
            }
        };
        assert_eq!(reply.shareable, cfg!(target_os = "linux"));
        let resume = history.session_resume(Provider::Codex, &account).unwrap();
        if cfg!(target_os = "linux") {
            assert!(message.id.starts_with("ws-"));
            assert!(matches!(resume, SessionResume::Fresh));
        } else {
            assert!(matches!(resume, SessionResume::Continue));
        }
        if index == 1 {
            assert!(
                reply.answer.contains(marker),
                "the reopened chat lost the test phrase"
            );
        }
        if matches!(index, 2 | 3) {
            let filename = if index == 2 {
                "errands.md"
            } else {
                "groceries.md"
            };
            assert!(
                reply.answer.contains(filename)
                    && reply
                        .sources
                        .iter()
                        .any(|source| source.path.ends_with(filename)),
                "Codex did not find the synthetic todo list: {} ({} sources)",
                reply.answer,
                reply.sources.len()
            );
        }
        if index == 4 {
            assert!(
                reply.answer.contains("Alder")
                    && reply
                        .sources
                        .iter()
                        .any(|source| source.path == "root-0/reference.md"),
                "Codex did not retrieve the synthetic workspace reference: {}",
                reply.answer
            );
        }
        if let Some((heading, accept)) = edit {
            let Some(Staged::Edit { proposal, .. }) = staged else {
                panic!("Codex did not prepare a reviewable edit: {}", reply.answer);
            };
            assert_eq!(
                document_root.read(relative).unwrap().text.as_deref(),
                Some(initial)
            );
            let hunk = &proposal.hunks[0].id;
            if accept {
                #[cfg(target_os = "linux")]
                conversation
                    .verify_workspace_review(&workspace, &message.id, Some((document, &proposal)))
                    .unwrap();
                assert!(matches!(
                    accept_chat_hunk(&history, document_root, &proposal, hunk, document).unwrap(),
                    crate::workspace::review::Acceptance::Accepted { .. }
                ));
                assert!(
                    document_root
                        .read(relative)
                        .unwrap()
                        .text
                        .unwrap()
                        .contains(heading)
                );
            } else {
                note_review_decision(
                    &history,
                    &proposal.operation_id,
                    &proposal.base_revision,
                    "rejected",
                    std::slice::from_ref(hunk),
                    document,
                )
                .unwrap();
                assert_eq!(
                    document_root.read(relative).unwrap().text.as_deref(),
                    Some(initial)
                );
            }
        } else {
            assert!(staged.is_none());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn native_sandbox_mounts_only_the_chat_provider_state() {
    crate::platform::bubblewrap_preflight().unwrap();
    let scratch = env::temp_dir().join(format!("offish-native-mount-{}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let state = scratch.join("state-one");
    let other = scratch.join("state-two");
    let workspace = scratch.join("ordinary-workspace");
    let catalog = scratch.join("chat-catalog");
    fs::create_dir(&state).unwrap();
    fs::create_dir(&other).unwrap();
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&catalog).unwrap();
    let canary = workspace.join("sentinel.txt");
    fs::write(&canary, "workspace-only-sentinel").unwrap();
    fs::write(other.join("secret.txt"), "other-chat-state").unwrap();
    let command = sandbox_in(Path::new("/usr/bin/bwrap"), None, Some(&state)).unwrap();
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert!(args.windows(3).any(|item| {
        item[0] == "--bind" && item[1] == state.to_string_lossy() && item[2] == "/tmp/codex"
    }));
    assert!(args.iter().any(|arg| arg == "--unshare-all"));
    for hidden in [&workspace, &catalog, &other] {
        assert!(
            args.iter()
                .all(|arg| !arg.contains(&hidden.to_string_lossy().as_ref())),
            "{hidden:?} leaked into {args:?}"
        );
    }

    let source = scratch.join("probe.c");
    let executable = scratch.join("probe");
    fs::write(
        &source,
        r#"
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc != 3) return 1;
    if (open(argv[1], O_RDONLY) != -1) return 2;
    if (open(argv[2], O_RDONLY) != -1) return 3;
    int scratch = open("/tmp/codex/probe-ok", O_WRONLY | O_CREAT, 0600);
    if (scratch == -1) return 4;
    close(scratch);
    puts("isolated");
    return 0;
}
"#,
    )
    .unwrap();
    let compiled = Command::new("cc")
        .arg("-static")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap();
    assert!(compiled.success());
    let mut command = sandbox_in(&executable, None, Some(&state)).unwrap();
    let stop = AtomicBool::new(false);
    let mut server = Transport::spawn(
        command.arg(&canary).arg(other.join("secret.txt")),
        &stop,
        Instant::now() + Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(server.line().unwrap(), b"isolated\n");
    assert_eq!(
        fs::read_to_string(&canary).unwrap(),
        "workspace-only-sentinel"
    );
    assert!(state.join("probe-ok").is_file());
    assert!(!other.join("probe-ok").exists());
}

#[cfg(windows)]
fn system_curl() -> PathBuf {
    crate::platform::windows::secret::system_curl()
}

#[cfg(windows)]
fn file_url(path: &Path) -> String {
    format!("file:///{}", path.display().to_string().replace('\\', "/"))
}

#[cfg(windows)]
#[test]
fn the_container_reaches_only_the_relay() {
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let recorded = bodies.clone();
    let relay = relay::Relay::start_synthetic(
        relay::Policy::Ordinary,
        Instant::now() + Duration::from_secs(20),
        Arc::new(AtomicBool::new(false)),
        Arc::new(move |body| {
            recorded.lock().unwrap().push(body.to_vec());
            Ok(
                b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nrelayed\r\n"
                    .to_vec(),
            )
        }),
    )
    .unwrap();
    let mut command = sandbox(&system_curl(), Some(&relay)).unwrap();
    command.args([
        "-s",
        "--max-time",
        "10",
        "--data-binary",
        "{}",
        "http://127.0.0.1:17931/v1/responses",
    ]);
    let stop = AtomicBool::new(false);
    let mut server = Transport::spawn(
        &mut command,
        &stop,
        Instant::now() + Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!(server.line().unwrap(), b"relayed\r\n");
    assert_eq!(bodies.lock().unwrap().as_slice(), [b"{}".to_vec()]);
}

#[cfg(windows)]
#[test]
fn the_container_cannot_read_the_profile_or_the_network() {
    let scratch = env::temp_dir().join(format!("offish-sandbox-check-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let scratch = crate::platform::canonicalize(&scratch).unwrap();
    let secret = scratch.join("secret.txt");
    fs::write(&secret, "profile-only").unwrap();
    let run = |args: &[String]| {
        let mut command = sandbox(&system_curl(), None).unwrap();
        command.args(args);
        let mut child = command.spawn().unwrap();
        drop(child.stdin.take());
        child.wait().unwrap()
    };
    let unsandboxed = Command::new(system_curl())
        .args(["-s", &file_url(&secret)])
        .output()
        .unwrap();
    assert_eq!(unsandboxed.stdout, b"profile-only");
    assert_ne!(run(&["-s".into(), file_url(&secret)]), 0);
    assert_ne!(
        run(&[
            "-s".into(),
            "--max-time".into(),
            "5".into(),
            "https://1.1.1.1".into()
        ]),
        0
    );
    assert_ne!(
        run(&[
            "-s".into(),
            "-o".into(),
            scratch.join("written.txt").display().to_string(),
            file_url(Path::new(r"C:\Windows\win.ini")),
        ]),
        0
    );
    assert!(!scratch.join("written.txt").exists());
}

#[cfg(windows)]
#[test]
fn native_sandbox_grants_only_the_chat_provider_state() {
    let scratch = env::temp_dir().join(format!("offish-native-mount-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let scratch = crate::platform::canonicalize(&scratch).unwrap();
    let state = scratch.join("state-one");
    let other = scratch.join("state-two");
    crate::platform::create_private_dir(&state, false).unwrap();
    crate::platform::create_private_dir(&other, false).unwrap();
    fs::write(state.join("session.json"), "kept").unwrap();
    let source = file_url(Path::new(r"C:\Windows\win.ini"));
    for (target, allowed) in [
        (state.join("probe-ok"), true),
        (other.join("probe-ok"), false),
    ] {
        let mut command = sandbox_in(&system_curl(), None, Some(&state)).unwrap();
        let codex_home = command
            .env
            .iter()
            .find(|(name, _)| name == "CODEX_HOME")
            .map(|(_, value)| PathBuf::from(value));
        assert_eq!(codex_home.as_deref(), Some(state.as_path()));
        command.args(["-s", "-o"]).arg(&target).arg(&source);
        let mut child = command.spawn().unwrap();
        assert_eq!(child.wait().unwrap() == 0, allowed, "{target:?}");
    }
    assert!(state.join("probe-ok").is_file());
    assert!(!other.join("probe-ok").exists());
    assert_eq!(
        fs::read_to_string(state.join("session.json")).unwrap(),
        "kept"
    );
    assert!(crate::platform::private_path(&state).unwrap());
    assert!(crate::platform::private_path(&state.join("probe-ok")).unwrap());
}

/// A local app-server peer that learns the reference ID only from turn/start.
#[cfg(target_os = "linux")]
pub(crate) struct ScriptedDocument(pub usize);

#[cfg(target_os = "linux")]
impl Adapter for ScriptedDocument {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let input = provider_input(&context);
        let mut command = Command::new("python3");
        command.args(["-I", "-B", "-u", "-c", r###"
import json, sys
def receive(method):
    frame = json.loads(input())
    assert frame["method"] == method
    return frame.get("params")
def send(**frame):
    print(json.dumps(frame))
receive("initialize")
send(id=1, result={})
receive("initialized")
thread = receive("thread/start")
send(id=2, result={"thread":{"id":"fixture"}})
turn = receive("turn/start")
raw = turn["input"][0]["text"]
assert len(raw) < 2048 and "Goods are inspected" not in raw and "Adjacent clause." not in raw
payload = json.loads(raw)
assert payload["references"] == [] and payload["document"] is None
send(id=3, result={"turn":{"id":"ask"}})
scope = {"threadId":"fixture","turnId":"ask"}
def finish(clause):
    answer = json.dumps({"summary":clause,"requires_edit":False})
    send(method="item/completed",params=dict(scope,item={"type":"agentMessage","id":"answer","phase":"final_answer","text":answer}))
    send(method="turn/completed",params={"threadId":"fixture","turn":{"id":"ask","status":"completed"}})
    raise SystemExit
if "document_references" not in payload:
    finish(payload["request"].split('"')[1])
tool, = [t for t in thread["dynamicTools"] if t["name"] == "read_document"]
assert set(tool["inputSchema"]["required"]) == {"id","start","end"}
assert "read_document" in thread["baseInstructions"]
assert "notice." not in raw
doc, = payload["document_references"]
assert set(doc) == {"label","bytes","id"} and doc["bytes"] == int(sys.argv[1])
def read(call, start):
    args = {"id":doc["id"], "start":start, "end":doc["bytes"]}
    send(id=call,method="item/tool/call",params=dict(scope,callId=call,tool="read_document",arguments=args))
    frame = json.loads(input())
    assert frame["id"] == call
    result = frame["result"]
    return result["success"],result["contentItems"][0]["text"]
ok, error = read("bad-offset", doc["bytes"]+1)
assert not ok and "Invalid byte range" in error
ok, reply = read("retry", doc["bytes"]-256)
excerpt = json.loads(reply)
assert ok and excerpt["id"] == doc["id"] and excerpt["next"] is None
assert excerpt["start"] == doc["bytes"]-256 and len(excerpt["text"].encode()) == 256
clause = excerpt["text"].split("Annex A")[1].strip().splitlines()[0]
finish(clause)
"###]).arg(self.0.to_string());
        let stop = AtomicBool::new(false);
        let mut server =
            Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(5)).unwrap();
        server.research = context.research;
        let thread = open_thread(
            &mut server,
            MODEL,
            Mode::Ask,
            true,
            false,
            false,
            false,
            None,
            true,
            false,
        )
        .unwrap();
        let thread = accepted_thread(&thread, None).unwrap();
        send_turn(
            &mut server,
            &thread,
            input,
            None,
            None,
            "default".into(),
            reply_schema(Mode::Ask),
        )
        .unwrap();
        let reply = finish_turn(&mut server, &thread, "synthetic", |_| {}).unwrap();
        Box::new([Event::Answer(reply.summary), Event::Complete].into_iter())
    }
}

#[test]
fn context_limit_is_reported_only_for_the_current_failed_turn() {
    let failure = json!({"codexErrorInfo":"contextWindowExceeded","message":"private diagnostic"});
    for frames in [
        vec![json!({"id":3,"error":{"message":"maximum context length exceeded"}})],
        vec![
            json!({"id":3,"result":{"turn":{"id":"turn"}}}),
            json!({"method":"error","params":{"threadId":"thread","turnId":"turn","willRetry":false,"error":failure}}),
        ],
        vec![
            json!({"id":3,"result":{"turn":{"id":"turn"}}}),
            json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"failed","error":failure}}}),
        ],
    ] {
        let error = finish_fixture(&frames).err().unwrap().to_string();
        assert!(error.contains("Codex reached its context limit"), "{error}");
        assert!(!error.contains("private diagnostic"));
    }
    let frames = [
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"error","params":{"threadId":"thread","turnId":"turn","willRetry":true,"error":failure}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"foreign","status":"failed","error":failure}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"failed","error":{"message":"permission denied"}}}}),
    ];
    assert!(
        !finish_fixture(&frames)
            .err()
            .unwrap()
            .to_string()
            .contains("context limit")
    );
}

#[test]
#[ignore = "installed Codex app-server and local relay"]
fn fresh_review_batches_use_ordinary_relay() {
    let binary = binary().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    verify_version(&binary, &stop).unwrap();
    for i in 0..2 {
        let deadline = Instant::now() + Duration::from_secs(20);
        let relay=relay::Relay::mediated_fixture(relay::ToolScope::None,deadline,stop.clone(),Arc::new(move |body|{
            let req:Value=serde_json::from_slice(body).unwrap();
            let input=req["input"].to_string();
            assert!(input.contains(&format!("ONLY-BATCH-{i}")));
            assert!(!input.contains(&format!("ONLY-BATCH-{}",1-i)));
            Ok(scripted_http(json!({"summary":json!({"batch":i,"findings":[]}).to_string(),"requires_edit":false})))
        })).unwrap();
        let reply=turn_with_relay(&binary,"synthetic-token",json!({"request":"review","references":[{"path":"core.md","text":format!("ONLY-BATCH-{i}")}]}),Mode::Ask,
            (MODEL.into(),None,"default".into()),&stop,None,|_|{},None,None,&mut NativeProgress::NotStarted,&mut |_|{},&relay,deadline).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&reply.summary).unwrap()["batch"],
            i
        );
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct ScriptedAmendments;

#[cfg(target_os = "linux")]
impl Adapter for ScriptedAmendments {
    fn start(&self, ctx: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let binary = binary().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        verify_version(&binary, &stop).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let relay=relay::Relay::mediated_fixture(relay::ToolScope::None,deadline,stop.clone(),Arc::new(|body|{
            let req:Value=serde_json::from_slice(body).unwrap();
            let input=req["input"].to_string();
            assert!(input.contains("review.json") && input.contains("Alpha") && input.contains("Bravo"));
            assert!(!input.contains("Private sentinel"));
            Ok(scripted_http(json!({"summary":"Two changes","replacement":r#"["First","Second"]"#,"create":null})))
        })).unwrap();
        let reply = turn_with_relay(
            &binary,
            "synthetic-token",
            provider_input(&ctx),
            ctx.mode,
            (MODEL.into(), None, "default".into()),
            &stop,
            None,
            |_| {},
            None,
            None,
            &mut NativeProgress::NotStarted,
            &mut |_| {},
            &relay,
            deadline,
        )
        .unwrap();
        let event = candidate_event(
            ctx.mode,
            ctx.selection.cloned(),
            reply.replacement,
            reply.create,
            None,
            reply.capture_id,
        )
        .unwrap();
        Box::new([Event::Answer(reply.summary), event].into_iter())
    }
}

/// Drives the installed CLI without a live account. Exercise the same launcher,
/// cwd and relay as the ordinary desktop on each supported OS.
#[test]
#[ignore = "requires installed Codex App Server, no live credentials"]
fn mediated_installed_server_discovery_and_resume() {
    check_app_server().unwrap();
    let binary = binary().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let catalog = local_catalog(&binary, &stop).unwrap();
    assert!(catalog["data"].is_array());
    let state = crate::agent::workspace::private_dir("offish session with spaces").unwrap();
    let _cleanup = Cleanup(state.clone());
    let mut session = ProductionSession {
        state_dir: state,
        handle: None,
    };
    for index in 0..2 {
        let deadline = Instant::now() + Duration::from_secs(30);
        let relay = relay::Relay::mediated_fixture(
            relay::ToolScope::None,
            deadline,
            stop.clone(),
            Arc::new(move |body| {
                let req: Value = serde_json::from_slice(body).unwrap();
                let input = req["input"].to_string();
                assert!(input.contains(&format!("QUESTION-{index}")));
                if index == 1 {
                    assert!(input.contains("QUESTION-0"));
                }
                assert!(!input.contains("account-token-sentinel"));
                assert!(req["tools"].as_array().is_none_or(|tools| tools.is_empty()));
                Ok(scripted_http(
                    json!({"summary":format!("Answer {index}"),"requires_edit":false}),
                ))
            }),
        )
        .unwrap();
        let mut progress = NativeProgress::NotStarted;
        let reply = turn_with_relay(
            &binary,
            "account-token-sentinel",
            json!({"request":format!("QUESTION-{index}")}),
            Mode::Ask,
            (MODEL.into(), None, "default".into()),
            &stop,
            None,
            |_| {},
            None,
            Some(&session),
            &mut progress,
            &mut |_| {},
            &relay,
            deadline,
        )
        .unwrap();
        assert_eq!(reply.summary, format!("Answer {index}"));
        let NativeProgress::Completed(handle) = progress else {
            panic!("missing session")
        };
        if let Some(previous) = &session.handle {
            assert_eq!(previous, &handle);
        }
        session.handle = Some(handle);
    }
}
