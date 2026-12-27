use super::*;
use crate::{
    workspace::research::Grant,
    workspaces::{ActiveWorkspace, SavedWorkspace},
};
use std::{fs, path::PathBuf};
pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) workspace: ActiveWorkspace,
    pub(super) grant: Grant,
}
impl Fixture {
    pub(super) fn store(&self) -> crate::workspace::review::changesets::Store {
        crate::workspace::review::changesets::Store::open(
            &self.root.join("recovery"),
            &self.workspace,
        )
        .unwrap()
    }
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!("offish-pilot-{}", auth::random().unwrap()));
        crate::platform::create_private_dir(&root, false).unwrap();
        let roots = vec![root.join("primary"), root.join("other")];
        for path in &roots {
            fs::create_dir(path).unwrap();
        }
        fs::write(
            roots[0].join("contract.md"),
            format!(
                "# Contract\n{}\nNotice period is 41 days.\n",
                "ordinary paragraph.\n".repeat(53000)
            ),
        )
        .unwrap();
        fs::write(roots[1].join("contract.md"), "Imported terms.").unwrap();
        fs::write(roots[0].join(".hidden.md"), "hidden").unwrap();
        fs::write(roots[0].join(".offishignore"), "secret.md\n").unwrap();
        fs::write(roots[0].join("secret.md"), "ignored").unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots,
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
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

// Observe the flat fixture roots throughout each run, including failed writes
// and short-lived changes that would be missed by an end-of-turn comparison.
fn watch_originals(fixture: &Fixture) -> fs::File {
    use std::{
        ffi::CString,
        os::fd::{AsRawFd, FromRawFd},
    };
    // SAFETY: take unique ownership of a newly created inotify descriptor.
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(fd >= 0);
    let watch = unsafe { fs::File::from_raw_fd(fd) };
    for dir in ["primary", "other"] {
        let path = CString::new(fixture.root.join(dir).as_os_str().as_encoded_bytes()).unwrap();
        let mask = libc::IN_MODIFY
            | libc::IN_ATTRIB
            | libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_MOVE
            | libc::IN_CLOSE_WRITE
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF;
        // SAFETY: path is a NUL-terminated string valid through the call.
        assert!(unsafe { libc::inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), mask) } >= 0);
    }
    watch
}

fn assert_untouched(watch: &mut fs::File) {
    assert_eq!(
        watch.read(&mut [0u8; 4096]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scenario {
    Ask,
    Reject,
    Create,
    Amend,
    Group,
}

impl Scenario {
    fn prompt(self) -> &'static str {
        match self {
            Self::Ask => "What notice period applies in root-0/contract.md?",
            Self::Create | Self::Reject => "Write the notice period in root-0/Comments.md.",
            Self::Amend => "Increase the notice period by one day.",
            Self::Group => "Update the imported terms and write the notice period in a new file.",
        }
    }
    fn script(self) -> &'static str {
        match self {
            Self::Ask => {
                r#"test ! -e /app/responses.sock && test ! -e root-0/secret.md && test ! -e root-0/.hidden.md && test ! -e /tmp/codex && test -z "$ACCESS_TOKEN" && ! (echo no >root-0/bad.md) && rg -n 'Notice period' root-0/contract.md && cat root-1/contract.md"#
            }
            Self::Reject | Self::Create => {
                "rg 'Notice period' root-0/contract.md > root-0/Comments.md && cat root-0/Comments.md"
            }
            Self::Amend => {
                "rg 'Notice period' root-0/contract.md && sed -i 's/41 days/42 days/' root-0/contract.md && tail -1 root-0/contract.md"
            }
            Self::Group => {
                "echo Updated > root-1/contract.md && rg 'Notice period' root-0/contract.md > root-0/Comments.md && cat root-0/Comments.md"
            }
        }
    }
}

#[test]
#[ignore = "runs the installed Codex app-server offline with a sandboxed synthetic workspace"]
fn native_workspace_offline() {
    for scenario in [
        Scenario::Ask,
        Scenario::Reject,
        Scenario::Create,
        Scenario::Amend,
        Scenario::Group,
    ] {
        native_workspace_turn(&Fixture::new(), scenario);
    }
}

fn native_workspace_turn(fixture: &Fixture, scenario: Scenario) {
    let mut watch = watch_originals(fixture);
    let original = fixture.root.join("primary/Comments.md");
    let watched = original.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let deadline = started + Duration::from_secs(30);
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = count.clone();
    let respond = move |body: &[u8]| {
        let request: Value = serde_json::from_slice(body).unwrap();
        let input = request["input"].to_string();
        match seen.fetch_add(1, Ordering::AcqRel) {
            0 => {
                assert!(!input.contains("41 days") && !input.contains("read_document"));
                assert!(input.contains("exec_command"));
                let script = format!(
                    "text(await tools.exec_command({{cmd:{}}}))",
                    json!(scenario.script())
                );
                Ok(super::super::tests::code_mode_call("command", &script))
            }
            1 => {
                assert!(!watched.exists());
                let output =
                    request["input"].as_array().unwrap().last().unwrap()["output"].to_string();
                assert!(output.contains("41 days"));
                if scenario == Scenario::Ask {
                    assert!(output.contains("Imported terms."));
                }
                if scenario == Scenario::Amend {
                    assert!(output.contains("42 days"));
                }
                Ok(scripted_http(
                    json!({"summary":"41 days","requires_edit":false,"citations":[{"path":"root-0/contract.md","line":53003,"quote":"Notice period is 41 days."}]}),
                ))
            }
            _ => panic!("unexpected provider request"),
        }
    };
    let relay = relay::Relay::start_synthetic(
        relay::Policy::Research,
        deadline,
        stop.clone(),
        Arc::new(respond),
    )
    .unwrap();
    let cleanup = CopyCleanup::start(&relay.dir).unwrap();
    let (tx, rx) = mpsc::channel();
    let mode = if scenario == Scenario::Ask {
        Mode::Ask
    } else {
        Mode::Edit
    };
    let (reply, snapshot, quotes) = run(
        &relay,
        &fixture.grant,
        &stop,
        deadline,
        Task {
            mode,
            question: json!({"request":scenario.prompt()}),
            files: vec![],
            selection: None,
        },
        (MODEL.into(), None, "default".into()),
        tx,
    )
    .unwrap();
    assert_eq!(reply.summary, "41 days");
    let wrong = Quote {
        path: "root-0/contract.md".into(),
        line: 53003,
        quote: "Notice period is 14 days.".into(),
    };
    assert!(wrong.verify(&snapshot.manifest, 0).is_err());
    let result = snapshot
        .settle(
            &fixture.grant,
            &stop,
            deadline,
            mode,
            reply.summary.clone(),
            quotes,
            None,
        )
        .unwrap();
    assert_eq!(result.citations.len(), 1);
    let span = result.citations[0].evidence.as_ref().unwrap();
    assert_eq!(
        &result.manifest.files["root-0/contract.md"].text[span.start..span.end],
        "Notice period is 41 days."
    );
    assert_eq!(count.load(Ordering::Acquire), 2);
    let view = relay.dir.join("view");
    let bytes: usize = result
        .manifest
        .files
        .values()
        .map(|file| file.text.len())
        .sum();
    let pending = if scenario == Scenario::Ask {
        assert!(result.changes.is_empty());
        None
    } else {
        Some(
            review::Pending::stage(
                &fixture.workspace,
                &[],
                &fixture.grant,
                result.manifest,
                &view,
                &stop,
            )
            .unwrap(),
        )
    };
    let stopped = Instant::now();
    drop(cleanup);
    assert!(!view.exists());
    drop(relay);
    assert!(!original.exists());
    assert_untouched(&mut watch);
    let activity = rx
        .try_iter()
        .filter(|e| matches!(e, Event::Activity(_)))
        .count();
    assert!(activity >= 2);
    eprintln!(
        "{scenario:?} · {bytes} bytes · {activity} tool events · {:?} through preview · {:?} cleanup",
        stopped.duration_since(started),
        stopped.elapsed()
    );
    let Some(pending) = pending else {
        return;
    };
    if scenario == Scenario::Reject {
        drop(pending);
        assert_untouched(&mut watch);
        return;
    }
    let store = fixture.store();
    match (scenario, pending.accept(&stop, &store, 1).unwrap()) {
        (Scenario::Create, review::Published::Created(receipt)) => {
            assert_eq!(
                fs::read_to_string(&original).unwrap(),
                "Notice period is 41 days.\n"
            );
            receipt
                .undo(&fixture.workspace, "root-0/Comments.md")
                .unwrap();
        }
        (Scenario::Amend, review::Published::Edited(id, revision)) => {
            let (_, root, path) = fixture.workspace.route("root-0/contract.md").unwrap();
            assert!(
                root.read(path)
                    .unwrap()
                    .text
                    .unwrap()
                    .ends_with("42 days.\n")
            );
            root.restore_checkpoint(path, &revision, id).unwrap();
            assert!(
                root.read(path)
                    .unwrap()
                    .text
                    .unwrap()
                    .ends_with("41 days.\n")
            );
        }
        (Scenario::Group, review::Published::Group(id)) => {
            assert!(original.exists());
            let terms = fixture.root.join("other/contract.md");
            assert_eq!(fs::read_to_string(&terms).unwrap(), "Updated\n");
            store.undo(&fixture.workspace, &[], &id).unwrap();
            assert_eq!(fs::read_to_string(&terms).unwrap(), "Imported terms.");
        }
        _ => panic!("unexpected review"),
    }
    assert!(!original.exists());
}

#[test]
fn filters_private_inputs_and_rejects_revocation() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let live = f.root.join("primary");
    let private = live.join("private");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("secret.md"), "private").unwrap();
    fs::create_dir(live.join("nested")).unwrap();
    fs::write(live.join("nested/.offishignore"), "blocked.txt\n").unwrap();
    fs::write(live.join("nested/blocked.txt"), "secret").unwrap();
    fs::write(live.join("nested/notes.txt"), "public").unwrap();
    fs::write(live.join("AGENTS.md"), "provider instructions").unwrap();
    fs::write(live.join("extra.md"), "linked").unwrap();
    fs::hard_link(live.join("extra.md"), live.join("hardlink.md")).unwrap();
    symlink(live.join("contract.md"), live.join("alias.md")).unwrap();
    let grant = Grant::prepare(&f.workspace, &[private], "workspace", None, true).unwrap();
    let stop = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(10);
    let view = f.root.join("view");
    let (baseline, watch) = grant.project(&view, &stop, deadline).unwrap();
    assert_eq!(
        baseline
            .files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "root-0/contract.md",
            "root-0/nested/notes.txt",
            "root-1/contract.md"
        ]
    );
    assert!(!view.join("root-0/private").exists());
    assert!(
        grant
            .project(&live.join("invalid"), &stop, deadline)
            .is_err()
    );
    fs::write(live.join("nested/.offishignore"), "*.txt\n").unwrap();
    assert!(watch.check().is_err());
    assert!(baseline.verify(&grant, &stop, deadline).is_err());
    fs::write(live.join("nested/.offishignore"), "blocked.txt\n").unwrap();
    baseline.verify(&grant, &stop, deadline).unwrap();
    stop.store(true, Ordering::Release);
    assert!(baseline.verify(&grant, &stop, deadline).is_err());
    stop.store(false, Ordering::Release);
    drop(f);
    assert!(baseline.verify(&grant, &stop, deadline).is_err());
}

#[test]
#[ignore = "runs a cancellable offline command in a Linux namespace"]
fn cancelling_reaps_the_private_command() {
    use std::{net::Shutdown, os::unix::net::UnixStream};
    let f = Fixture::new();
    let mut watch = watch_originals(&f);
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(10);
    let view = f.root.join("view");
    f.grant.project(&view, &stop, deadline).unwrap();
    let mut worker = commands::Commands::start(&f.root, true, stop.clone(), deadline).unwrap();
    let mut socket = UnixStream::connect(f.root.join("commands.sock")).unwrap();
    socket
        .write_all(b"/workspace\0echo staged > root-0/private.md; while :; do :; done")
        .unwrap();
    socket.shutdown(Shutdown::Write).unwrap();
    while !view.join("root-0/private.md").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    stop.store(true, Ordering::Release);
    assert!(worker.finish().is_err());
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    // A shell startup warning can precede EOF. All descendants must close
    // the output descriptor on cancellation, even if bytes are queued.
    let mut drained = Vec::new();
    socket.read_to_end(&mut drained).unwrap();
    assert!(drained.is_empty(), "{}", String::from_utf8_lossy(&drained));
    assert_untouched(&mut watch);
}

// Exercise chat preparation, the actual App Server worker, and the same review
// handlers as the desktop. Replace only account/model lookup and the upstream.
struct Offline(Scenario);
impl Adapter for Offline {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert_eq!(
            context.workspace_route,
            crate::agent::connector::WorkspaceRoute::Native
        );
        assert!(
            context
                .state::<DispatchState>()
                .is_none_or(|state| state.session.is_none())
        );
        let scenario = self.0;
        start_with(context, move |_, settings, stop| {
            let count = std::sync::atomic::AtomicUsize::new(0);
            let respond = move |body: &[u8]| {
                let request: Value = serde_json::from_slice(body)?;
                let input = request["input"].to_string();
                let round = count.fetch_add(1, Ordering::AcqRel);
                if scenario == Scenario::Create {
                    // Read a >1 MiB document in full, then create the proposal
                    // with Codex's patch tool. A targeted grep misses the large
                    // command-completion event that previously aborted Edit.
                    if round == 0 {
                        assert!(!input.contains("ordinary paragraph."));
                        return Ok(super::super::tests::code_mode_call(
                            "read_all",
                            r#"text(await tools.exec_command({cmd:"cat root-0/contract.md"}))"#,
                        ));
                    }
                    if round == 1 {
                        assert!(input.contains("ordinary paragraph."));
                        let patch = "*** Begin Patch\n*** Add File: root-0/Comments.md\n+Notice period is 41 days.\n*** End Patch";
                        return Ok(super::super::tests::code_mode_call(
                            "make_file",
                            &format!("text(await tools.apply_patch({}))", json!(patch)),
                        ));
                    }
                    assert_eq!(round, 2);
                } else if round == 0 {
                    assert!(input.contains("root-0/contract.md"));
                    assert!(input.contains("attached_paths"));
                    assert!(
                        !input.contains("ordinary paragraph.") && !input.contains("read_document")
                    );
                    let script = format!(
                        "text(await tools.exec_command({{cmd:{}}}))",
                        json!(scenario.script())
                    );
                    return Ok(super::super::tests::code_mode_call("command", &script));
                }
                assert!(input.contains("41 days"));
                Ok(scripted_http(
                    json!({"summary":"41 days [[cite:1]]","chat_title":"Contract notice","requires_edit":false,"citations":[
                        {"path":"root-0/contract.md","line":53003,"quote":"Notice period is 41 days."}
                    ]}),
                ))
            };
            let deadline = Instant::now() + Duration::from_secs(30);
            Ok(Launch {
                relay: relay::Relay::start_synthetic(
                    relay::Policy::Research,
                    deadline,
                    stop.clone(),
                    Arc::new(respond),
                )?,
                settings: turn_settings_for_image(settings, &[], false)?,
                token: "synthetic-credential".into(),
                deadline,
            })
        })
    }
}

#[test]
#[ignore = "uses the installed Codex app-server with offline synthetic responses"]
fn native_workspace_chat_and_acceptance() {
    use crate::agent::{Conversation, Request, Staged, Update, accept_chat_hunk};
    use crate::workspace::context::history::HistoryStore;
    for scenario in [
        Scenario::Ask,
        Scenario::Create,
        Scenario::Reject,
        Scenario::Amend,
        Scenario::Group,
    ] {
        let fixture = Fixture::new();
        let mut watch = watch_originals(&fixture);
        let workspace = &fixture.workspace;
        let history = HistoryStore::new(&fixture.root.join("chat"), workspace).unwrap();
        let mut chat = Conversation::default();
        let document = "root-0/contract.md";
        let mut request: Request = serde_json::from_value(json!({
            "provider":"codex","mode":if scenario==Scenario::Ask {"ask"} else {"edit"},
            "prompt":scenario.prompt(),
            "mentions":if scenario == Scenario::Create {json!([])} else {json!([{"path":document,"directory":false}])},
            "selection":(scenario==Scenario::Amend).then(||json!({"path":document})),
        }))
        .unwrap();
        request.configure_workspace();
        let prepared = chat
            .prepare_in_chat_with_policy(
                workspace,
                &[],
                request,
                &history,
                None,
                true,
                Some("offline"),
            )
            .unwrap();
        let id = &prepared.id;
        assert!(id.starts_with("ws-"));
        chat.approve_with(id, workspace, &[], &history, &Offline(scenario))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(40);
        let mut command = false;
        let staged = loop {
            match chat.poll(id, workspace, &[], &history).unwrap() {
                Update::Waiting if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Update::Delta { activity, .. } => {
                    command |= activity.is_some_and(|s| s.contains("started"))
                }
                Update::Done {
                    message,
                    staged,
                    title,
                } => {
                    assert_eq!(title.as_deref(), Some("Contract notice"));
                    assert_eq!(message.answer, "41 days [Source 1]");
                    assert_eq!(message.sources[0].line, 53003);
                    break staged;
                }
                Update::Failed { error, .. } => panic!("{scenario:?}: {error}"),
                _ => panic!("turn expired"),
            }
        };
        assert!(command);
        assert_untouched(&mut watch);
        let comments = fixture.root.join("primary/Comments.md");
        assert!(!comments.exists());
        assert_eq!(history.filesystem_followup("offline").unwrap().1.len(), 1);
        let transfer = |account| {
            history
                .transfer_snapshot(
                    crate::agent::provider::Instance::new(
                        crate::agent::Provider::Codex,
                        Some(account),
                    )
                    .route(true),
                )
                .unwrap()
                .messages
        };
        assert_eq!(transfer("offline").len(), 1);
        assert!(transfer("other").is_empty());
        match (scenario, staged) {
            (Scenario::Ask, None) => {}
            (Scenario::Create, Some(Staged::Create { .. })) => {
                chat.resolve_creation(id, true, workspace, &[]).unwrap();
                assert_eq!(
                    fs::read_to_string(&comments).unwrap(),
                    "Notice period is 41 days.\n"
                );
            }
            (Scenario::Reject, Some(Staged::Create { .. })) => {
                fs::write(fixture.root.join("other/contract.md"), "Changed").unwrap();
                assert!(chat.resolve_creation(id, true, workspace, &[]).is_err());
                chat.resolve_creation(id, false, workspace, &[]).unwrap();
                assert!(!comments.exists());
            }
            (
                Scenario::Amend,
                Some(Staged::Edit {
                    path, mut proposal, ..
                }),
            ) => {
                assert_eq!(path, document);
                let (_, root, relative) = workspace.route(document).unwrap();
                let original = proposal.hunks[0].edit.replacement.clone();
                proposal.hunks[0].edit.replacement.push('!');
                assert!(
                    chat.verify_workspace_review(workspace, id, Some((document, &proposal)))
                        .is_err()
                );
                proposal.hunks[0].edit.replacement = original;
                chat.verify_workspace_review(workspace, id, Some((document, &proposal)))
                    .unwrap();
                accept_chat_hunk(&history, root, &proposal, &proposal.hunks[0].id, document)
                    .unwrap();
                assert!(
                    root.read(relative)
                        .unwrap()
                        .text
                        .unwrap()
                        .contains("42 days")
                );
            }
            (Scenario::Group, Some(Staged::Group { .. })) => {
                chat.resolve_changeset(
                    id,
                    true,
                    workspace,
                    &[],
                    &fixture.root.join("recovery"),
                    &history,
                )
                .unwrap();
                assert!(comments.exists());
                assert_eq!(
                    fs::read_to_string(fixture.root.join("other/contract.md")).unwrap(),
                    "Updated\n"
                );
            }
            _ => panic!("unexpected proposal for {scenario:?}"),
        }
        assert!(
            history
                .filesystem_followup("different")
                .unwrap()
                .1
                .is_empty()
        );
    }
}

#[test]
fn oversized_command_progress_discards_output_and_rejects_other_messages() {
    let output = "line with \"quotes\" and a newline\n".repeat(36_000);
    let mut event = json!({"method":"item/completed","emittedAtMs":1234567890,"params":{"threadId":"thread","turnId":"turn",
        "item":{"id":"call","type":"commandExecution","status":"completed","aggregatedOutput":output}}});
    let bytes = serde_json::to_vec(&event).unwrap();
    assert!(bytes.len() > MAX_FRAME);
    let progress = command_completion(&bytes).unwrap();
    assert_eq!(progress["params"]["threadId"], "thread");
    assert_eq!(progress["params"]["turnId"], "turn");
    assert_eq!(
        progress["params"]["item"],
        json!({"id":"call","type":"commandExecution","status":"completed"})
    );
    assert!(command_completion(&bytes[..bytes.len() - 1]).is_err());
    event["id"] = json!(7);
    assert!(command_completion(&serde_json::to_vec(&event).unwrap()).is_err());
    event.as_object_mut().unwrap().remove("id");
    event["params"]["item"]["type"] = json!("agentMessage");
    assert!(command_completion(&serde_json::to_vec(&event).unwrap()).is_err());
}
