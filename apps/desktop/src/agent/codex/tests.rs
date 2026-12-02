use super::*;

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn discovers_pinned_mise_install_and_skips_wrappers() {
    let scratch = env::temp_dir().join(format!("offish-codex-discovery-{}", std::process::id()));
    fs::create_dir(&scratch).unwrap();
    let _cleanup = Cleanup(scratch.clone());
    let shim_dir = scratch.join("shims");
    let native_dir = scratch.join("native");
    let mise_data = scratch.join("mise-data");
    let pinned = mise_data
        .join("installs/codex")
        .join(CODEX_VERSION)
        .join("bin/codex");
    fs::create_dir(&shim_dir).unwrap();
    fs::create_dir(&native_dir).unwrap();
    fs::create_dir_all(pinned.parent().unwrap()).unwrap();
    let direct = native_dir.join("codex");
    let mise = scratch.join("mise");
    for file in [&pinned, &direct, &mise] {
        fs::write(file, b"\x7fELF").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let shim = shim_dir.join("codex");
    std::os::unix::fs::symlink(&mise, &shim).unwrap();
    let search = [shim_dir, native_dir];
    assert_eq!(
        resolve_binary(None, Some(&mise_data), search.clone()).unwrap(),
        pinned
    );
    assert_eq!(resolve_binary(None, None, search.clone()).unwrap(), direct);
    assert_eq!(
        resolve_binary(Some(&direct), Some(&mise_data), search.clone()).unwrap(),
        direct
    );
    assert!(resolve_binary(Some(&shim), Some(&mise_data), search).is_err());
}

fn fixture(frames: &[Value]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("printf '%s\\n' \"$@\"")
        .arg("codex-fixture");
    command.args(frames.iter().map(Value::to_string));
    command
}

#[test]
fn only_completed_matching_turn_can_return_a_replacement() {
    let reply =
        json!({"summary":"Schedule revised.", "replacement":"Plan for December."}).to_string();
    let mut command = fixture(&[
        json!({"id":3,"result":{"turn":{"id":"turn"}}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"other","turnId":"turn","delta":"ignored"}}),
        json!({"method":"item/agentMessage/delta","params":{"threadId":"thread","turnId":"turn","delta":"approved progress"}}),
        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn",
            "item":{"type":"agentMessage","phase":"finalAnswer","text":reply}}}),
        json!({"method":"turn/completed","params":{"threadId":"other","turn":{"id":"turn","status":"failed"}}}),
        json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
    ]);
    let stop = AtomicBool::new(false);
    let mut server =
        Transport::spawn(&mut command, &stop, Instant::now() + Duration::from_secs(2)).unwrap();
    let mut received = false;
    let output = finish_turn(&mut server, "thread", || received = true).unwrap();
    assert!(received);
    assert_eq!(output.replacement.as_deref(), Some("Plan for December."));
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
#[ignore = "requires the pinned static Codex binary and a Linux bubblewrap installation"]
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
            roots: vec![notes],
            custom_name: None,
        },
        &scratch.join("recovery"),
    );
    let grant = Arc::new(Mutex::new(
        Grant::prepare(&workspace, &[], "workspace", None, false).unwrap(),
    ));

    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../plans/phases/03-versioning-and-interoperability/check-codex-research-transport.py",
    );
    let fixture = Command::new("python3")
        .arg("-B")
        .arg("-c")
        .arg(r#"
import json, runpy, sys
f = runpy.run_path(sys.argv[1])
responses = [
    f["function_call"]("search_text", {"query": "Launch note"}, "search"),
    f["function_call"]("read_excerpt", {"path": "root-0/beta.md", "start_line": 1, "end_line": 1}, "read"),
    f["final_message"](json.dumps({
        "summary": "The launch note points to BETA-KEY, which confirms 14 December (root-0/alpha.md:1, root-0/beta.md:1).",
        "requires_edit": False,
    })),
]
print(json.dumps([reply.decode() for reply in responses]))
"#)
        .arg(script)
        .output()
        .unwrap();
    assert!(fixture.status.success());
    let responses: Vec<String> = serde_json::from_slice(&fixture.stdout).unwrap();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = calls.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(8);
    let relay = relay::Relay::start_synthetic(
        relay::Policy::Research,
        deadline,
        stop.clone(),
        Arc::new(move |body| {
            let body = String::from_utf8_lossy(body);
            let index = observed.fetch_add(1, Ordering::AcqRel);
            match index {
                0 if body.contains("search_text") && !body.contains("BETA-KEY") => (),
                1 if body.contains("root-0/alpha.md") && body.contains("follow BETA-KEY") => (),
                2 if body.contains("root-0/beta.md")
                    && body.contains("BETA-KEY confirms 14 December") =>
                {
                    ()
                }
                _ => return Err(protocol_error()),
            }
            Ok(responses[index].as_bytes().to_vec())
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
    server.research = Some(grant.clone());
    let start = open_thread(&mut server, MODEL, Mode::Ask, true, false, false, false).unwrap();
    let thread = start["thread"]["id"].as_str().unwrap();
    server.send(json!({"id":3,"method":"turn/start","params":{
        "threadId":thread,
        "input":[{"type":"text","text":"Follow the clue in the launch note.","text_elements":[]}],
        "outputSchema":reply_schema(Mode::Ask)
    }})).unwrap();
    let answer = finish_turn(&mut server, thread, || {}).unwrap();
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
    let result = open_thread(&mut server, MODEL, Mode::Edit, false, false, false, false).unwrap();
    assert!(
        result
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .is_some()
    );
}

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
