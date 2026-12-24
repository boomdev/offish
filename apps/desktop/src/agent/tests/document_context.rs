mod sections;
use super::*;
use std::time::Instant;

const NOTICE: &str = "Give 30 days’ notice.";
const QUESTION: &str = "What notice is required?";
const FAILURE: &str = "Synthetic provider refusal.";

#[cfg(target_os = "linux")]
#[test]
#[ignore = "uses the signed-in ChatGPT account with two synthetic documents"]
fn signed_in_codex_two_document_creation() {
    assert_eq!(std::env::var("OFFISH_TEST_LIVE_CODEX").as_deref(), Ok("1"));
    let project = Project::new();
    let mut req = project.request(&[("a.md", false), ("b.md", false)]);
    let first = contract(55000);
    let second = first.replace("30 days", "90 days");
    fs::write(project.root().join("a.md"), &first).unwrap();
    fs::write(project.root().join("b.md"), &second).unwrap();
    req.provider = Provider::Codex;
    req.settings.model = Some("gpt-6.1-terra".into());
    req.settings.effort = Some("medium".into());
    req.selection = None;
    req.folder = Some("root-0".into());
    req.prompt = "Review both attached contracts. Compare their Annex A notice periods, quote both numbers and explain the consequences in a new separate Markdown file analysis.md in the workspace root.".into();
    let mut chat = Conversation::default();
    let history = project.history();
    let message = chat
        .send_workspace_turn(
            &project.workspace,
            &project.private,
            req,
            &history,
            &codex::auth::AccountStore::new(project.temp.join("siwc")),
            &cursor::auth::AccountStore::new(project.temp.join("cursor")),
        )
        .unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(125);
    loop {
        match chat
            .poll(&message.id, &project.workspace, &project.private, &history)
            .unwrap()
        {
            Update::Waiting | Update::Delta { .. } if Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Update::Done {
                staged: Some(Staged::Create { path, text, .. }),
                ..
            } => {
                assert_eq!(path, "root-0/analysis.md");
                assert!(text.contains("30") && text.contains("90"));
                break;
            }
            Update::Failed { error, .. } => panic!("{error}"),
            _ => panic!("expected a creation preview"),
        }
    }
    assert!(!project.root().join("analysis.md").exists());
    assert_eq!(
        fs::read_to_string(project.root().join("a.md")).unwrap(),
        first
    );
    assert_eq!(
        fs::read_to_string(project.root().join("b.md")).unwrap(),
        second
    );
}

fn contract(bytes: usize) -> String {
    let head = "# Café supply agreement 😀\r\n\r\n## Terms\r\n";
    let tail = format!("\r\n## Annex A\r\n{NOTICE}\r\nAdjacent clause.\r\n");
    let filler = "Goods are inspected on delivery.\r\n";
    let room = bytes - head.len() - tail.len();
    let body = format!(
        "{head}{}{}{tail}",
        filler.repeat(room / filler.len()),
        "x".repeat(room % filler.len())
    );
    assert_eq!(body.len(), bytes);
    body
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Ask,
    Passage,
    Mention,
    Edit,
}

fn request(project: &Project, route: Route, body: &str) -> Request {
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    request.prompt = QUESTION.into();
    // Mirror send_workspace_turn's research policy without binding a live account.
    request.research = Some(ResearchChoice {
        scope: "workspace".into(),
        folder: None,
        find_target: false,
    });
    let target = request.selection.take().unwrap();
    match route {
        Route::Ask => {}
        Route::Passage => {
            let start = body.find(NOTICE).unwrap();
            let range = SourceMap::new(body)
                .unwrap()
                .editor_range(start..start + NOTICE.len())
                .unwrap();
            request.inline.push(InlineAttachment::Selection {
                at: QUESTION.len(),
                path: target.path,
                base: target.base.unwrap(),
                from: range.start,
                to: range.end,
            });
        }
        Route::Mention => request.inline.push(InlineAttachment::File {
            at: QUESTION.len(),
            path: target.path,
            directory: false,
        }),
        Route::Edit => {
            request.mode = Mode::Edit;
            request.selection = Some(Selection {
                from: None,
                to: None,
                ..target
            });
        }
    }
    request
}

#[derive(Default)]
struct Recorder {
    calls: Cell<usize>,
    prompt: Cell<String>,
    files: Cell<Vec<String>>,
    selection: Cell<Option<String>>,
    documents: Cell<serde_json::Value>,
    fail: bool,
}

impl Adapter for Recorder {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let grant = context.research.as_ref().unwrap().lock().unwrap();
        self.documents
            .set(serde_json::to_value(&grant.documents).unwrap());
        self.calls.set(self.calls.get() + 1);
        self.prompt.set(context.prompt.into());
        self.files
            .set(context.files.iter().map(|file| file.text.clone()).collect());
        self.selection
            .set(context.selection.map(|s| s.text.clone()));
        if self.fail {
            Box::new(std::iter::once(Event::Failed(FAILURE.into())))
        } else {
            Box::new([Event::Text("Recorded.".into()), Event::Complete].into_iter())
        }
    }
}

fn dispatch(project: &Project, request: Request, recorder: &Recorder) -> io::Result<Update> {
    dispatch_with(&mut Conversation::default(), project, request, recorder)
}

fn dispatch_with(
    chat: &mut Conversation,
    project: &Project,
    request: Request,
    recorder: &dyn Adapter,
) -> io::Result<Update> {
    let prepared =
        chat.prepare_with_history(&project.workspace, &project.private, request, None, true)?;
    chat.approve_with(
        &prepared.id,
        &project.workspace,
        &project.private,
        &project.history(),
        recorder,
    )
    .unwrap();
    let first = project.poll(chat, &prepared.id);
    Ok(if matches!(first, Update::Delta { .. }) {
        project.poll(chat, &prepared.id)
    } else {
        first
    })
}

#[test]
fn first_turn_document_boundaries() {
    const LIMIT: usize = 48 * 1024;
    for bytes in [LIMIT, LIMIT + 1, 50 * 1024, 250 * 1024, 1024 * 1024] {
        let body = contract(bytes);
        for route in [Route::Ask, Route::Passage, Route::Mention, Route::Edit] {
            let project = Project::new();
            fs::write(project.root().join("brief.md"), &body).unwrap();
            let request = request(&project, route, &body);
            let recorder = Recorder::default();
            let start = Instant::now();
            let result = dispatch(&project, request, &recorder);
            let elapsed = start.elapsed();
            let prompt = recorder.prompt.take();
            let files = recorder.files.take();
            let selection = recorder.selection.take();
            let source_bytes = files.iter().map(String::len).sum::<usize>()
                + selection.as_ref().map_or(0, String::len);
            eprintln!(
                "{route:?} {bytes} B: {elapsed:?}, {} calls, {} prompt bytes, {source_bytes} file/target bytes",
                recorder.calls.get(),
                prompt.len()
            );
            if bytes > LIMIT && matches!(route, Route::Mention | Route::Edit) {
                let error = result.err().expect("expected local preparation refusal");
                assert!(error.to_string().contains("48 KiB"), "{route:?}: {error}");
                assert_eq!(recorder.calls.get(), 0);
                assert!(project.history().load().unwrap().is_empty());
                continue;
            }
            assert!(matches!(result.unwrap(), Update::Done { staged: None, .. }));
            assert_eq!(recorder.calls.get(), 1);
            assert_eq!(prompt.contains(NOTICE), matches!(route, Route::Passage));
            match route {
                Route::Mention => assert_eq!(files, [body.as_str()]),
                _ => assert!(files.is_empty()),
            }
            assert_eq!(
                selection.as_ref(),
                matches!(route, Route::Edit).then_some(&body)
            );
        }
    }
}

#[test]
fn provider_refusal_occurs_after_dispatch() {
    let project = Project::new();
    let body = contract(48 * 1024 + 1);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    let recorder = Recorder {
        fail: true,
        ..Default::default()
    };
    let update = dispatch(&project, request(&project, Route::Ask, &body), &recorder).unwrap();
    assert!(matches!(update, Update::Failed { error, .. } if error == FAILURE));
    assert_eq!(recorder.calls.get(), 1);
}

fn retrieval_chat() -> Conversation {
    Conversation {
        test_document_retrieval: true,
        ..Default::default()
    }
}

#[test]
fn explicit_context_contract_by_size_and_capability() {
    for bytes in [49152, 49153, 1024 * 1024] {
        let project = Project::new();
        let body = contract(bytes);
        fs::write(project.root().join("brief.md"), &body).unwrap();
        let recorder = Recorder::default();
        let mut chat = retrieval_chat();
        let req = request(&project, Route::Mention, &body);
        let update = dispatch_with(&mut chat, &project, req, &recorder).unwrap();
        assert!(matches!(update, Update::Done { .. }));
        assert_eq!(recorder.calls.get(), 1);
        assert_eq!(
            recorder.prompt.take(),
            format!("{QUESTION}[pilot/brief.md]")
        );
        assert!(recorder.selection.take().is_none());
        assert_eq!(project.history().load().unwrap()[0].references, 1);
        let refs = recorder.documents.take();
        if bytes == 49152 {
            assert_eq!(refs, serde_json::json!([]));
            assert_eq!(recorder.files.take(), [body.as_str()]);
        } else {
            assert!(recorder.files.take().is_empty());
            let id = refs[0]["id"].as_str().unwrap();
            assert_eq!(id.len(), 32);
            assert_eq!(
                refs,
                serde_json::json!([{"id":id,"label":"pilot/brief.md","bytes":bytes}])
            );
            let stored = serde_json::to_string(&project.history().load().unwrap()).unwrap();
            assert!(!stored.contains(id) && !stored.contains(NOTICE));
            let edit = request(&project, Route::Edit, &body);
            assert!(
                chat.prepare_with_history(&project.workspace, &project.private, edit, None, true)
                    .is_err()
            );
        }
    }
}

#[test]
fn mixed_mentions_deduplicate_by_routed_path_and_issue_new_handles_per_turn() {
    let mut project = Project::new();
    let second = project.temp.join("second/pilot");
    fs::create_dir_all(&second).unwrap();
    fs::write(project.root().join("brief.md"), contract(49153)).unwrap();
    fs::write(second.join("brief.md"), contract(49154)).unwrap();
    let mut record = project.workspace.record.clone();
    record.roots.push(second);
    project
        .workspace
        .extend(record, &project.temp.join("recovery"));
    let mut chat = retrieval_chat();
    let mut handles = std::collections::HashSet::new();
    for _ in 0..2 {
        let mut req = request(&project, Route::Mention, "");
        for path in [
            "root-0/refs/assumptions.md",
            "root-1/brief.md",
            "root-0/brief.md",
        ] {
            req.inline.push(InlineAttachment::File {
                at: QUESTION.len(),
                path: path.into(),
                directory: false,
            });
        }
        let recorder = Recorder::default();
        dispatch_with(&mut chat, &project, req, &recorder).unwrap();
        assert_eq!(recorder.files.take(), [REF]);
        let refs = recorder.documents.take();
        assert_eq!(refs.as_array().unwrap().len(), 2);
        for i in 0..2 {
            assert_eq!(refs[i]["label"], format!("pilot (root-{i})/brief.md"));
            assert_eq!(refs[i]["bytes"], 49153 + i);
            assert!(handles.insert(refs[i]["id"].as_str().unwrap().to_owned()));
        }
    }
}

#[test]
fn passage_contract_uses_exact_saved_range_and_citation_only_history() {
    for bytes in [49152, 49153, 1024 * 1024] {
        let project = Project::new();
        let body = contract(bytes);
        fs::write(project.root().join("brief.md"), &body).unwrap();
        let line = body[..body.find(NOTICE).unwrap()].matches('\n').count() + 1;
        let citation = format!("[pilot/brief.md l{line}]");
        let recorder = Recorder::default();
        let req = request(&project, Route::Passage, &body);
        assert!(matches!(
            dispatch(&project, req, &recorder).unwrap(),
            Update::Done { .. }
        ));
        assert_eq!(
            recorder.prompt.take(),
            format!("{QUESTION}\"{NOTICE}\" {citation}")
        );
        assert!(recorder.files.take().is_empty());
        assert!(recorder.selection.take().is_none());

        let history = project.history();
        let saved = history.load().unwrap();
        assert_eq!(saved.len(), 1);
        assert!(matches!(saved[0].outcome, Outcome::Complete));
        assert_eq!(saved[0].prompt, format!("{QUESTION}{citation}"));
        let serialized = serde_json::to_string(&saved).unwrap();
        assert!(!serialized.contains(NOTICE));
        assert!(!serialized.contains("Adjacent clause."));
        let next = Conversation::default()
            .prepare_in_chat(
                &project.workspace,
                &project.private,
                request(&project, Route::Ask, &body),
                &history,
            )
            .unwrap();
        assert_eq!(next.followup.len(), 1);
        assert_eq!(next.followup[0].prompt, saved[0].prompt);
        assert!(next.files.is_empty() && next.selection.is_none());
    }
}

#[test]
fn repeated_passages_validate_every_base_without_retrieval() {
    let project = Project::new();
    let body = contract(49153);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    let pair = || {
        let mut req = request(&project, Route::Passage, &body);
        req.research = None;
        req.inline
            .extend(request(&project, Route::Passage, &body).inline);
        req
    };
    let mut chat = Conversation::default();
    let prepared = chat
        .prepare(&project.workspace, &project.private, pair())
        .unwrap();
    assert_eq!(prepared.prompt.matches(NOTICE).count(), 2);
    assert_eq!(prepared.inline_revisions.len(), 1);
    assert!(prepared.files.is_empty());
    let mut stale = pair();
    let InlineAttachment::Selection { base, .. } = &mut stale.inline[1] else {
        unreachable!()
    };
    base.push('x');
    let err = chat
        .prepare(&project.workspace, &project.private, stale)
        .err()
        .unwrap();
    assert!(err.to_string().contains("changed on disk"));
}

#[test]
fn reference_requires_current_root_revision_and_access() {
    for change in ["workspace", "root", "excluded", "rewrite", "removed"] {
        let mut project = Project::new();
        let body = contract(49153);
        let path = project.root().join("brief.md");
        fs::write(&path, &body).unwrap();
        let mut chat = retrieval_chat();
        let req = request(&project, Route::Mention, &body);
        let prepared = chat
            .prepare_with_history(&project.workspace, &project.private, req, None, true)
            .unwrap();
        let history = project.history();
        let other = Project::new();
        fs::write(other.root().join("brief.md"), &body).unwrap();
        match change {
            "workspace" => project.workspace.record.id += 1,
            "root" => {
                project.workspace = ActiveWorkspace::open(
                    other.workspace.record.clone(),
                    &other.temp.join("recovery"),
                )
            }
            "excluded" => fs::write(project.root().join(".offishignore"), "brief.md\n").unwrap(),
            "rewrite" => fs::write(&path, body.replace("30 days", "90 days")).unwrap(),
            "removed" => fs::remove_file(&path).unwrap(),
            _ => unreachable!(),
        }
        let recorder = Recorder::default();
        assert!(
            chat.approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                &history,
                &recorder
            )
            .is_err(),
            "{change}"
        );
        assert_eq!(recorder.calls.get(), 0);
        assert!(history.load().unwrap().is_empty());
    }
}

#[test]
fn retrieval_does_not_override_file_or_scope_restrictions() {
    let project = Project::new();
    let body = contract(49153);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    fs::write(project.root().join("private/secret.md"), &body).unwrap();
    fs::write(project.root().join("ignored.md"), &body).unwrap();
    fs::write(project.root().join(".offishignore"), "ignored.md\n").unwrap();
    fs::write(project.root().join("bad.md"), vec![0xff; 49153]).unwrap();
    fs::write(project.root().join("nul.md"), vec![0; 49153]).unwrap();
    for path in [
        "private/secret.md",
        "ignored.md",
        "bad.md",
        "nul.md",
        "brief.md",
    ] {
        let mut req = request(&project, Route::Ask, "");
        req.mentions.push(Mention {
            path: format!("root-0/{path}"),
            directory: false,
        });
        if path == "brief.md" {
            req.research = Some(ResearchChoice {
                scope: "folder".into(),
                folder: Some("root-0/refs".into()),
                find_target: false,
            });
        }
        let recorder = Recorder::default();
        assert!(
            dispatch_with(&mut retrieval_chat(), &project, req, &recorder).is_err(),
            "{path}"
        );
        assert_eq!(recorder.calls.get(), 0);
    }
}

#[test]
fn workspace_mentions_spill_to_text_references_without_a_file_count_quota() {
    let project = Project::new();
    let mut req = request(&project, Route::Ask, "");
    for i in 0..14 {
        let name = format!("doc-{i}.md");
        fs::write(project.root().join(&name), "Short text").unwrap();
        req.mentions.push(Mention {
            path: format!("root-0/{name}"),
            directory: false,
        });
    }
    req.mentions.push(Mention {
        path: "root-0/refs/large.txt".into(),
        directory: false,
    });
    let recorder = Recorder::default();
    dispatch_with(&mut retrieval_chat(), &project, req, &recorder).unwrap();
    let documents = recorder.documents.take();
    assert_eq!(
        recorder.files.take().len() + documents.as_array().unwrap().len(),
        15
    );
    assert_eq!(
        documents.as_array().unwrap().last().unwrap()["label"],
        "pilot/refs/large.txt"
    );
}

#[test]
fn unavailable_retrieval_never_sends_a_truncated_mention() {
    let project = Project::new();
    let body = contract(49153);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    let mut req = request(&project, Route::Mention, &body);
    req.research = None;
    let recorder = Recorder::default();
    let err = dispatch(&project, req, &recorder)
        .err()
        .expect("explicit refusal");
    assert!(err.to_string().contains("48 KiB"));
    assert!(err.to_string().contains("Attach a shorter passage"));
    assert_eq!(recorder.calls.get(), 0);
    assert!(project.history().load().unwrap().is_empty());
}

mod range_reads {
    use super::*;
    use crate::workspace::research::Grant;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    pub(super) fn start(
        project: &Project,
        body: &str,
    ) -> (Conversation, Arc<Mutex<Grant>>, String) {
        fs::write(project.root().join("brief.md"), body).unwrap();
        let mut chat = retrieval_chat();
        let prepared = chat
            .prepare_with_history(
                &project.workspace,
                &project.private,
                request(project, Route::Mention, body),
                None,
                true,
            )
            .unwrap();
        chat.approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
            &Recorder::default(),
        )
        .unwrap();
        let grant = chat.grant.clone().unwrap();
        let id = grant.lock().unwrap().documents[0].id.clone();
        (chat, grant, id)
    }

    fn read(
        grant: &Mutex<Grant>,
        call: &str,
        id: &str,
        range: std::ops::Range<usize>,
    ) -> io::Result<serde_json::Value> {
        let reply = grant.lock().unwrap().read_document(
            call,
            id,
            range,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(5),
        )?;
        assert!(reply.len() <= 8192);
        let value: serde_json::Value = serde_json::from_str(&reply)?;
        assert_eq!(value["id"], id);
        Ok(value)
    }

    #[test]
    fn edit_reads_comments_and_full_contract_before_staging_new_file() {
        struct Reviewer;
        impl Adapter for Reviewer {
            fn start(
                &self,
                context: ProviderContext<'_>,
            ) -> Box<dyn Iterator<Item = Event> + Send> {
                let grant = context.research.as_ref().unwrap();
                let input = codex::provider_input(&context);
                let doc = &input["document_references"][0];
                assert_eq!(doc["text"], contract(63_921));
                assert_eq!(doc["bytes"], 63_921);
                assert!(!input.to_string().contains(CANARY));
                let comments = grant
                    .lock()
                    .unwrap()
                    .read(
                        "comments",
                        "root-0/comments.md",
                        1,
                        1,
                        &AtomicBool::new(false),
                        Instant::now() + Duration::from_secs(5),
                    )
                    .unwrap();
                assert!(comments.ends_with("Prefer 60 days."));
                Box::new(std::iter::once(Event::Create(creation::Candidate {
                    path: "review.md".into(),
                    text: "Notice is 30 days. Comments propose 60 days.".into(),
                })))
            }
        }

        let project = Project::new();
        let body = contract(63_921);
        let comments = format!(
            "{}Prefer 60 days.",
            "x".repeat(7_853 - "Prefer 60 days.".len())
        );
        fs::write(project.root().join("brief.md"), &body).unwrap();
        fs::write(project.root().join("comments.md"), &comments).unwrap();
        let mut req = project.request(&[]);
        req.provider = Provider::Codex;
        req.prompt = "Review the contract with comments.md in a new review.md.".into();
        req.inline.push(InlineAttachment::File {
            at: req.prompt.len(),
            path: "root-0/brief.md".into(),
            directory: false,
        });
        req.selection = None;
        req.folder = Some("root-0".into());
        req.research = Some(ResearchChoice {
            scope: "workspace".into(),
            folder: None,
            find_target: true,
        });
        let update = dispatch_with(&mut retrieval_chat(), &project, req, &Reviewer).unwrap();
        assert!(matches!(update, Update::Done {
            staged: Some(Staged::Create { path, .. }), ..
        } if path == "root-0/review.md"));
        let history = project.history().load().unwrap();
        assert_eq!(history[0].references, 1);
        assert!(!serde_json::to_string(&history).unwrap().contains(NOTICE));
        assert!(!project.root().join("review.md").exists());
        assert_eq!(
            fs::read_to_string(project.root().join("brief.md")).unwrap(),
            body
        );
        assert_eq!(
            fs::read_to_string(project.root().join("comments.md")).unwrap(),
            comments
        );
    }

    #[test]
    fn codex_refuses_unbound_and_duplicate_calls_but_allows_repeated_reads() {
        use serde_json::json;
        let project = Project::new();
        let (_chat, grant, id) = start(&project, &contract(50000));
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        let call = |turn: &str, key: &str, arguments: serde_json::Value| {
            codex::research_call(
                &grant,
                Some("thread"),
                Some("turn"),
                &json!({
                    "id":key,"method":"item/tool/call","params":{
                        "threadId":"thread","turnId":turn,"callId":key,"tool":"read_document","arguments":arguments
                    }
                }),
                &stop,
                deadline,
            )
        };
        let valid = json!({"id":id,"start":0,"end":1});
        assert!(call("foreign", "bad", valid.clone()).is_err());
        assert!(
            call(
                "turn",
                "bad",
                json!({"id":id,"start":0,"end":1,"path":"root-0/brief.md"})
            )
            .is_err()
        );
        assert!(call("turn", "bad", json!({"id":id,"start":-1,"end":1})).is_err());
        assert!(
            call(
                "turn",
                "fake",
                json!({"id":"root-0/brief.md","start":0,"end":1})
            )
            .is_err()
        );
        assert!(grant.lock().unwrap().sources.is_empty());
        for key in ["a", "b", "c", "d"] {
            let frame = call("turn", key, valid.clone()).unwrap();
            assert_eq!(frame["result"]["success"], true);
        }
        assert!(
            call("turn", "d", valid.clone())
                .unwrap_err()
                .to_string()
                .contains("repeated")
        );
        for i in 0..300 {
            call("turn", &format!("more-{i}"), valid.clone()).unwrap();
        }
        assert_eq!(grant.lock().unwrap().sources.len(), 304);
    }

    #[test]
    fn large_reads_keep_revision_and_cancellation_checks() {
        let project = Project::new();
        let limit = 8 * 1024 * 1024;
        let body = "a".repeat(limit);
        let (_chat, grant, id) = start(&project, &body);
        let last = read(&grant, "last", &id, limit - 1..limit).unwrap();
        assert_eq!(last["text"], "a");
        // Eight distinct reads formerly required 64 MiB of disk allowance.
        for i in 0..7 {
            assert_eq!(
                read(&grant, &format!("page-{i}"), &id, i..i + 1).unwrap()["text"],
                "a"
            );
        }
        let stop = AtomicBool::new(true);
        assert!(
            grant
                .lock()
                .unwrap()
                .read_document(
                    "stop",
                    &id,
                    0..1,
                    &stop,
                    Instant::now() + Duration::from_secs(2)
                )
                .is_err()
        );
        fs::write(project.root().join("brief.md"), "b".repeat(limit)).unwrap();
        assert!(read(&grant, "changed", &id, 0..1).is_err());
        assert!(grant.lock().unwrap().documents.is_empty());

        let other = Project::new();
        let oversized = "a".repeat(limit + 1);
        let (_chat, grant, id) = start(&other, &oversized);
        assert_eq!(
            read(&grant, "tail", &id, limit..limit + 1).unwrap()["text"],
            "a"
        );
    }

    #[test]
    fn pages_reconstruct_a_large_attachment_without_aggregate_cutoff() {
        let project = Project::new();
        let body = contract(256 * 1024);
        let (_chat, grant, id) = start(&project, &body);
        let mut joined = String::new();
        loop {
            let at = joined.len();
            let reply = read(&grant, &format!("page-{at}"), &id, at..body.len()).unwrap();
            joined.push_str(reply["text"].as_str().unwrap());
            if reply["next"].is_null() {
                break;
            }
            assert_eq!(reply["next"], joined.len());
        }
        assert_eq!(joined, body);
    }

    #[test]
    fn citations_bind_to_this_turn_and_survive_serialization() {
        let project = Project::new();
        let body = format!("😀{}", "a".repeat(50000));
        let (_chat, g, id) = start(&project, &body);
        let r = read(&g, "one", &id, 0..4).unwrap();
        let marker = format!("[[cite:{}]]", r["evidence"].as_str().unwrap());
        let mut grant = g.lock().unwrap();
        assert_eq!(grant.resolve_citations(&marker), "[Source 1]");
        assert_eq!(
            grant.resolve_citations("[[cite:fake]]"),
            "[unverified citation]"
        );
        let saved = serde_json::to_string(&grant.sources).unwrap();
        let loaded: Vec<crate::workspace::research::SourceRef> =
            serde_json::from_str(&saved).unwrap();
        let ev = loaded[0].evidence.as_ref().unwrap();
        assert!(ev.cited && !ev.revision.is_empty());
        assert_eq!((ev.start, ev.end), (0, 4));
        let other = Project::new();
        let (_chat, g, id) = start(&other, &body);
        read(&g, "one", &id, 0..4).unwrap();
        assert_eq!(
            g.lock().unwrap().resolve_citations(&marker),
            "[unverified citation]"
        );
    }

    #[test]
    fn json_escaping_alone_can_require_continuation() {
        let project = Project::new();
        let body = format!("{}{}", "\t".repeat(6000), "a".repeat(50000));
        let (_chat, grant, id) = start(&project, &body);
        let first = read(&grant, "first", &id, 0..6000).unwrap();
        assert_eq!(first["truncated"], true);
        let next = first["next"].as_u64().unwrap() as usize;
        assert!(next > 0 && next < 6000);
        let second = read(&grant, "second", &id, next..6000).unwrap();
        assert_eq!(second["truncated"], false);
        assert_eq!(second["next"], 6000);
        assert_eq!(first["text"], &body[..next]);
        assert_eq!(second["text"], &body[next..6000]);
    }

    #[test]
    fn long_line_continues_exactly_through_escapes_and_eof() {
        let project = Project::new();
        let body = format!(
            "{}\r\n{}{}",
            "a".repeat(50000),
            "😀".repeat(2200),
            "\t".repeat(1000)
        );
        let (_chat, grant, id) = start(&project, &body);
        let mut at = 50002;
        let mut joined = String::new();
        for call in ["one", "two", "three", "four"] {
            let value = read(&grant, call, &id, at..body.len()).unwrap();
            assert_eq!(value["start"], at);
            let end = value["end"].as_u64().unwrap() as usize;
            assert!(end > at);
            assert_eq!(value["text"], &body[at..end]);
            joined.push_str(value["text"].as_str().unwrap());
            assert_eq!(value["truncated"], end < body.len());
            if end == body.len() {
                assert!(value["next"].is_null());
                break;
            }
            assert_eq!(value["next"], end);
            at = end;
        }
        assert_eq!(joined, &body[50002..]);
        let eof = read(&grant, "eof", &id, body.len()..body.len()).unwrap();
        assert_eq!(eof["text"], "");
        assert!(eof["next"].is_null());
        assert_eq!(eof["truncated"], false);
        let guard = grant.lock().unwrap();
        assert!(guard.sources.len() >= 2);
        assert!(
            guard
                .sources
                .iter()
                .all(|s| s.line == 2 && s.end_line == 2 && s.path == "root-0/brief.md")
        );
    }

    #[test]
    fn rejects_paths_split_characters_crlf_and_invalid_offsets() {
        let project = Project::new();
        let body = format!("😀\r\n{}", "x".repeat(50000));
        let (_chat, grant, id) = start(&project, &body);
        assert!(read(&grant, "path", "root-0/brief.md", 0..4).is_err());
        assert!(read(&grant, "split", &id, 1..4).is_err());
        assert!(read(&grant, "cr", &id, 0..5).is_err());
        assert!(read(&grant, "overflow", &id, 0..usize::MAX).is_err());
        let reply = read(&grant, "valid", &id, 0..6).unwrap();
        assert_eq!(reply["text"], "😀\r\n");
        assert_eq!(reply["next"], 6);
        assert_eq!(reply["truncated"], false);
        for i in 6..13 {
            read(&grant, &format!("more-{i}"), &id, i..i + 1).unwrap();
        }
        assert!(read(&grant, "next", &id, 13..14).is_ok());
        assert_eq!(grant.lock().unwrap().sources.len(), 9);
    }

    #[test]
    fn replacement_exclusion_and_removed_root_revoke_retained_handles() {
        for change in ["rewrite", "replace", "exclude", "remove", "revoke"] {
            let mut project = Project::new();
            let body = contract(50000);
            let path = project.root().join("brief.md");
            let (mut chat, grant, id) = start(&project, &body);
            read(&grant, "before", &id, 0..1).unwrap();
            match change {
                "rewrite" => fs::write(&path, body.replace("30 days", "90 days")).unwrap(),
                "replace" => {
                    fs::rename(&path, project.root().join("prior.md")).unwrap();
                    fs::write(&path, &body).unwrap();
                }
                "exclude" => fs::write(project.root().join(".offishignore"), "brief.md\n").unwrap(),
                "remove" => {
                    let mut record = project.workspace.record.clone();
                    record.roots.remove(0);
                    record.retired_root_ids.insert(0);
                    project.workspace.remove_root(record, 0);
                }
                "revoke" => chat.revoke(),
                _ => unreachable!(),
            }
            assert!(read(&grant, "after", &id, 0..1).is_err(), "{change}");
            if change == "rewrite" {
                fs::write(path, &body).unwrap();
                assert!(read(&grant, "restored", &id, 0..1).is_err());
            }
            assert_eq!(grant.lock().unwrap().sources.len(), 1);
        }
    }

    #[test]
    fn cancellation_timeout_and_foreign_handles_return_no_source() {
        let project = Project::new();
        let other = Project::new();
        let body = contract(50000);
        let (_chat, grant, id) = start(&project, &body);
        let (_other, _, foreign) = start(&other, &body);
        assert!(read(&grant, "foreign", &foreign, 0..1).is_err());
        let mut guard = grant.lock().unwrap();
        let now = Instant::now();
        assert!(
            guard
                .read_document("timeout", &id, 0..1, &AtomicBool::new(false), now)
                .is_err()
        );
        assert!(
            guard
                .read_document(
                    "cancel",
                    &id,
                    0..1,
                    &AtomicBool::new(true),
                    now + Duration::from_secs(5)
                )
                .is_err()
        );
        assert!(guard.sources.is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn codex_reads_the_late_clause_after_a_corrected_range() {
    let project = Project::new();
    let body = contract(1024 * 1024);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    codex_first_ask(
        &project,
        request(&project, Route::Mention, &body),
        body.len(),
        Some("root-0/brief.md"),
        10000,
    );
}

#[cfg(target_os = "linux")]
fn codex_first_ask(
    project: &Project,
    req: Request,
    bytes: usize,
    source: Option<&str>,
    minimum_line: usize,
) {
    let mut chat = retrieval_chat();
    let prepared = chat
        .prepare_with_history(&project.workspace, &project.private, req, None, true)
        .unwrap();
    chat.approve_with(
        &prepared.id,
        &project.workspace,
        &project.private,
        &project.history(),
        &codex::ScriptedDocument(bytes),
    )
    .unwrap();
    loop {
        match project.poll(&mut chat, &prepared.id) {
            Update::Delta { .. } | Update::Waiting => continue,
            Update::Done {
                message,
                staged: None,
            } => {
                assert_eq!(message.answer, NOTICE);
                assert_eq!(message.sources.len(), usize::from(source.is_some()));
                if let Some(path) = source {
                    assert_eq!(message.sources[0].path, path);
                    assert!(message.sources[0].line > minimum_line);
                }
                break;
            }
            _ => panic!("expected an answer without edits"),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_workspace_includes_explicit_attachments_once_and_preserves_research() {
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let project = Project::new();
    let path = project.root().join("brief.md");
    let body = contract(1024 * 1024);
    fs::write(&path, &body).unwrap();
    let _fixture = cursor_fixture(&project, &path, body.len());
    fs::write(
        project.root().join("short.md"),
        format!("# Notice\n\n{NOTICE}\n"),
    )
    .unwrap();
    let mut short = request(&project, Route::Ask, "");
    short.provider = Provider::Cursor;
    short.prompt = "short".into();
    short.inline.push(InlineAttachment::File {
        at: short.prompt.len(),
        path: "root-0/short.md".into(),
        directory: false,
    });
    let mut inline = request(&project, Route::Ask, "");
    inline.provider = Provider::Cursor;
    inline.prompt = "inline".into();
    inline.inline.push(InlineAttachment::File {
        at: 6,
        path: "root-0/brief.md".into(),
        directory: false,
    });
    cursor_ask(&project, inline, "", None);
    cursor_ask(&project, short, "", None);
    for (prompt, expected) in [
        ("conflict", "conflicting final"),
        ("ask", ""),
        ("sections", ""),
        ("unlisted", "This model is unavailable"),
        ("extra", "outside this conversation"),
        ("foreign", "Unknown document reference"),
        ("many", ""),
        ("context", "Cursor reached its context limit"),
        ("direct", "tried to use a tool"),
        ("combined", "multiple JSON values"),
        ("combined-prefixed", "multiple JSON values"),
        ("partial-only", "before it returned a final reply"),
        ("stdout-total", "more than 64 MiB"),
    ] {
        let mut req = request(&project, Route::Ask, "");
        req.provider = Provider::Cursor;
        req.prompt = prompt.into();
        if prompt == "sections" || prompt == "unlisted" {
            req.settings.model = Some(
                if prompt == "sections" {
                    "sample-model"
                } else {
                    "missing-model"
                }
                .into(),
            );
        }
        req.inline.push(InlineAttachment::File {
            at: prompt.len(),
            path: "root-0/brief.md".into(),
            directory: false,
        });
        cursor_ask(&project, req, expected, Some("root-0/brief.md"));
    }
    let log = fs::read_to_string(
        project
            .history()
            .directory()
            .join("provider-sessions.debug.ndjson"),
    )
    .unwrap();
    for secret in [
        NOTICE,
        "fixture-session",
        "brief.md",
        "private diagnostic",
        "Adjacent clause.",
    ] {
        assert!(!log.contains(secret));
    }
    let rows = log
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(
        rows.iter().any(|r| r["result_frames"] == 2
            && r["inline_documents"] == 1
            && r["conflict"] == false)
    );
    assert!(rows.iter().any(|r| r["conflict"] == true));
    assert!(rows.iter().any(|r| r["dispatch"]["end"] == body.len()));
    for row in rows.iter().filter(|r| r["values"] == 2) {
        assert!(
            !rows
                .iter()
                .any(|r| r["attempt"] == row["attempt"] && r["event"] == "research")
        );
    }
    assert!(rows.iter().any(|r| r["values"] == 2));
    assert_eq!(fs::read_to_string(&path).unwrap(), body);
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_comments_require_acceptance_and_current_attachment() {
    use std::time::Duration;
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    for decision in ["reject", "accept", "stale"] {
        let project = Project::new();
        let path = project.root().join("brief.md");
        let body = contract(1024 * 1024);
        fs::write(&path, &body).unwrap();
        let _fixture = cursor_fixture(&project, &path, body.len());
        let mut req = request(&project, Route::Ask, "");
        req.provider = Provider::Cursor;
        req.mode = Mode::Edit;
        req.prompt = "comments".into();
        req.inline.push(InlineAttachment::File {
            at: req.prompt.len(),
            path: "root-0/brief.md".into(),
            directory: false,
        });
        let mut chat = Conversation::default();
        let message = chat
            .send_workspace_turn(
                &project.workspace,
                &project.private,
                req,
                &project.history(),
                &codex::auth::AccountStore::new(project.temp.join("codex-accounts")),
                &cursor::auth::AccountStore::new(project.temp.join("cursor-accounts")),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        let comments = project.root().join("Comments.md");
        let mut sent = false;
        loop {
            assert!(Instant::now() < deadline);
            assert!(!comments.exists());
            match project.poll(&mut chat, &message.id) {
                Update::Waiting => std::thread::sleep(Duration::from_millis(10)),
                Update::Delta { activity, .. } => {
                    sent |= activity.is_some_and(|s| s.contains("Sending 1 of 1"))
                }
                Update::Done {
                    staged: Some(Staged::Create { path, text, .. }),
                    ..
                } => {
                    assert_eq!(path, "root-0/Comments.md");
                    assert_eq!(text, NOTICE);
                    break;
                }
                Update::Failed { error, .. } => panic!("{error}"),
                _ => panic!("expected a creation preview"),
            }
        }
        assert!(sent);
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
        if decision == "stale" {
            fs::write(&path, "Changed by the user").unwrap();
        }
        let result = chat.resolve_creation(
            &message.id,
            decision != "reject",
            &project.workspace,
            &project.private,
        );
        if decision == "stale" {
            assert!(
                result
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("referenced document changed")
            );
            chat.resolve_creation(&message.id, false, &project.workspace, &project.private)
                .unwrap();
        } else {
            assert_eq!(result.unwrap().is_some(), decision == "accept");
        }
        assert_eq!(comments.exists(), decision == "accept");
        if comments.exists() {
            assert_eq!(fs::read_to_string(comments).unwrap(), NOTICE);
        }
    }
}

#[cfg(target_os = "linux")]
fn cursor_fixture(project: &Project, path: &std::path::Path, bytes: usize) -> impl Drop {
    use std::os::unix::fs::PermissionsExt;
    let script = project.temp.join("fixture-cursor");
    fs::write(&script, r###"#!/usr/bin/python3
import json, os, sys
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit
if "--list-models" in sys.argv:
    print("sample-model - Sample (default)")
    raise SystemExit
if "--model" in sys.argv:
    assert sys.argv[sys.argv.index("--model")+1] == "sample-model"
payload = json.load(sys.stdin)
assert not os.path.exists("WORKSPACE_FILE")
permissions = json.load(open(".cursor/cli.json"))["permissions"]
assert permissions["allow"] == []
assert {"Read(*)","Write(*)","Shell(*)","Mcp(*:*)"} <= set(permissions["deny"])
if payload["request"].startswith("short"):
    assert "document_references" not in payload and "research_results" not in payload
    ref, = payload["references"]
    clause = ref["text"].splitlines()[-1]
    print(json.dumps({"type":"result","session_id":"fixture-session","result":clause}))
    raise SystemExit
if payload["request"].startswith("Amend contract pair"):
    assert payload["document"] == "Alpha" and "Private sentinel" not in str(payload)
    ref, = payload["references"]
    assert ref["path"] == "review.json" and "Bravo" in ref["text"]
    answer = {"summary":"Two changes", "replacement":json.dumps(["First","Second"]), "create":None}
    print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps(answer)}))
    raise SystemExit
if payload["request"].startswith("Review batch "):
    import time
    assert "--resume" not in sys.argv and not payload.get("conversation_history")
    before,core = payload["references"]
    assert len(before["text"].encode()) <= 512 and len(core["text"].encode()) <= 16384
    i = int(payload["request"].split()[2])
    if i: assert "FIRST-ONLY" not in str(payload)
    time.sleep(0.35)
    result = {"batch":i,"findings":[{"quote":"aaa","note":"check"}]}
    print(json.dumps({"type":"result","session_id":"disposable","result":json.dumps({"summary":json.dumps(result),"requires_edit":False})}))
    raise SystemExit
assert payload["references"] == [] and payload["document"] is None
if "document_references" not in payload:
    assert "Adjacent clause." not in str(payload) and "Goods are inspected" not in str(payload)
    clause = payload["request"].split('"')[1]
    print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps({"summary":clause,"requires_edit":False})}))
    raise SystemExit
doc, = payload["document_references"]
text = doc.pop("text", None)
if payload.get("research_results") or "--resume" in sys.argv:
    assert text is None
if payload["request"].startswith("comments"):
    assert "--resume" not in sys.argv and not payload.get("research_results")
    assert len(text.encode()) == EXPECTED_BYTES and "Adjacent clause." in text
    clause = text.split("Annex A")[1].strip().splitlines()[0]
    reply = {"summary":"Comments ready","create":{"path":"Comments.md","text":clause},"replacement":None}
    print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps(reply)}))
    raise SystemExit
if payload["request"].startswith("inline"):
    assert len(text.encode()) == EXPECTED_BYTES and "Adjacent clause." in text
    clause = text.split("Annex A")[1].strip().splitlines()[0]
    frame = json.dumps({"type":"result","session_id":"fixture-session","result":clause})
    print(frame)
    print(frame)
    raise SystemExit
if payload["request"].startswith("conflict"):
    for v in ("one","two"):
        print(json.dumps({"type":"result","session_id":"fixture-session","result":v}))
    raise SystemExit
assert set(doc) == {"label","bytes","id"} and doc["bytes"] == EXPECTED_BYTES
assert "read_document" in payload["instructions"]
assert "Goods are inspected" not in str({k:v for k,v in payload.items() if k != "research_results"})
notes = payload.get("research_results", [])
assert len(notes) <= 1
mode = payload["request"].split("[")[0]
args = {"tool":"read_document","id":doc["id"],"start":doc["bytes"]-256,"end":doc["bytes"]}
if mode == "sections":
    assert all(t in payload["instructions"] for t in ("document_outline","lookup_reference","read_section"))
    args = {"id":doc["id"]}
    if not notes:
        args.update(tool="document_outline")
    elif json.loads(notes[0]).get("status") == "outline":
        outline = json.loads(notes[0])
        assert outline["status"] == "outline" and outline["sections"][-1]["title"] == "Annex A"
        assert "notice." not in notes[0]
        args.update(tool="lookup_reference",target="annex a")
    elif json.loads(notes[0]).get("status") == "resolved":
        lookup = json.loads(notes[0])
        assert lookup["status"] == "resolved" and lookup["count"] == 1
        args.update(tool="read_section",start=lookup["sections"][0]["start"])
    else:
        section = json.loads(notes[0])
        assert section["next"] is None and section["text"].startswith("## Annex A")
        clause = section["text"].splitlines()[1]
        answer = json.dumps({"summary":clause,"requires_edit":False})
        print(json.dumps({"type":"system","subtype":"init","session_id":"fixture-session"}))
        thinking = json.dumps({"type":"thinking","subtype":"delta","text":"Thinking"})
        for _ in range(12000):
            print(thinking)
        for text in (answer[:20], answer[20:], answer):
            print(json.dumps({"type":"assistant","message":{"content":[{"type":"text","text":text}]}}))
        print(json.dumps({"type":"result","result":answer}))
        raise SystemExit
elif mode == "context":
    print(json.dumps({"type":"result","is_error":True,"result":"context_length_exceeded private diagnostic"}))
    raise SystemExit
elif mode == "direct":
    print(json.dumps({"type":"tool_call","tool":"Shell"}))
elif mode in ("combined", "combined-prefixed"):
    result = "Here are the requested details: " if mode == "combined-prefixed" else ""
    result += json.dumps({"research":args}) + json.dumps({"summary":"Do not display","requires_edit":False})
    print(json.dumps({"type":"result","session_id":"fixture-session","result":result}))
    raise SystemExit
elif mode == "partial-only":
    print(json.dumps({"type":"assistant","message":{"content":[{"type":"text","text":"Do not display"}]}}))
    raise SystemExit
elif mode == "stdout-total":
    for _ in range(65):
        print(" " * (1024 * 1024 - 1))
    raise SystemExit
elif mode == "foreign":
    args["id"] = "root-0/brief.md"
elif mode == "extra":
    args["path"] = "root-0/brief.md"
elif mode == "many":
    step = int(json.loads(notes[0])["evidence"].split("-")[-1]) if notes else 0
    if step < 14:
        args.update(start=0,end=1)
    elif step == 15:
        clause = json.loads(notes[-1])["text"].split("Annex A")[1].strip().splitlines()[0]
        print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps({"summary":clause,"requires_edit":False})}))
        raise SystemExit
elif not notes:
    assert "notice." not in str(payload)
    args["start"] = doc["bytes"]+1
elif "Invalid byte range" in notes[0]:
    assert "Invalid byte range" in notes[0]
else:
    excerpt = json.loads(notes[0])
    assert excerpt["id"] == doc["id"] and excerpt["next"] is None
    assert len(excerpt["text"].encode()) == 256
    clause = excerpt["text"].split("Annex A")[1].strip().splitlines()[0]
    print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps({"summary":clause,"requires_edit":False})}))
    raise SystemExit
print(json.dumps({"type":"result","session_id":"fixture-session","result":json.dumps({"research":args})}))
"###.replace("EXPECTED_BYTES",&bytes.to_string()).replace("WORKSPACE_FILE",path.to_str().unwrap())).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    struct Restore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(key, value),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }
    let mut restore = Restore(vec![]);
    for (key, value) in [
        ("OFFISH_CURSOR_BINARY", script.as_os_str()),
        (
            "OFFISH_CURSOR_FIXTURE_TOKEN",
            std::ffi::OsStr::new("fixture-token"),
        ),
    ] {
        restore.0.push((key, std::env::var_os(key)));
        unsafe {
            std::env::set_var(key, value);
        }
    }
    restore
}

#[cfg(target_os = "linux")]
fn cursor_ask(project: &Project, req: Request, expected: &str, source: Option<&str>) {
    use std::time::Duration;
    let prompt = req.prompt.clone();
    let mut chat = Conversation::default();
    let accounts = codex::auth::AccountStore::new(project.temp.join("codex-accounts"));
    let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
    let history = project.history();
    let message = chat
        .send_workspace_turn(
            &project.workspace,
            &project.private,
            req,
            &history,
            &accounts,
            &cursor,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        assert!(Instant::now() < deadline, "{prompt} timed out");
        match project.poll(&mut chat, &message.id) {
            Update::Waiting | Update::Delta { .. } => std::thread::sleep(Duration::from_millis(10)),
            Update::Done {
                message,
                staged: None,
            } if expected.is_empty() => {
                assert_eq!(message.answer, NOTICE);
                let expected_sources = if prompt == "many" {
                    15
                } else if prompt == "sections" {
                    5
                } else {
                    usize::from(source.is_some())
                };
                assert_eq!(message.sources.len(), expected_sources);
                if let Some(path) = source {
                    assert!(message.sources.iter().all(|item| item.path == path));
                    assert!(message.sources.last().unwrap().line > 1000);
                }
                break;
            }
            Update::Failed { error, message } => {
                assert!(!error.contains("private diagnostic"));
                assert!(message.answer.is_empty());
                assert!(
                    !expected.is_empty() && error.contains(expected),
                    "{prompt}: {error}"
                );
                break;
            }
            _ => panic!("unexpected outcome for {prompt}"),
        }
    }
}

#[test]
fn codex_legacy_session_needs_a_new_chat_only_for_oversized_mentions() {
    let project = Project::new();
    let history = project.history();
    let account = "native:fixture-account";
    let (generation, _) = history
        .workspace_followup(Provider::Codex, Some(account))
        .unwrap();
    let lease = history
        .dispatch_turn(Provider::Codex, account, "ordinary", Some(generation))
        .unwrap();
    let mut message = owned_message("ordinary");
    message.provider = Provider::Codex;
    history.append(message.clone(), Some(generation)).unwrap();
    history
        .note_provider_handle(
            Provider::Codex,
            account,
            generation,
            "ordinary",
            "saved-thread",
        )
        .unwrap();
    message.outcome = Outcome::Complete;
    history.finish_turn(&message, false).unwrap();
    drop(lease);
    let body = contract(49153);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    let prepare = |route| {
        let mut req = request(&project, route, &body);
        req.provider = Provider::Codex;
        Conversation::default().prepare_in_chat_with_policy(
            &project.workspace,
            &project.private,
            req,
            &history,
            None,
            true,
            Some("fixture-account"),
        )
    };
    if std::env::var("OFFISH_DISABLE_CODEX_NATIVE_SESSIONS").as_deref() != Ok("1") {
        assert!(
            prepare(Route::Mention)
                .err()
                .unwrap()
                .to_string()
                .contains("new chat")
        );
    }
    assert_eq!(prepare(Route::Passage).unwrap().document_count, 0);
    let state = |resume| {
        session_state::prepare(
            history.directory(),
            1,
            history.chat_id(),
            generation,
            resume,
        )
        .unwrap()
    };
    let dir = state(false);
    assert_eq!(state(true), dir);
    assert_eq!(prepare(Route::Mention).unwrap().document_count, 1);
    assert_eq!(history.load().unwrap().len(), 1);
}

fn active_request(project: &Project) -> Request {
    let mut req = request(project, Route::Ask, "");
    let target = project.request(&[]).selection.unwrap();
    req.inline.push(
        serde_json::from_value(serde_json::json!({
            "kind": "active_document", "path": target.path, "base": target.base,
        }))
        .unwrap(),
    );
    req
}

#[test]
fn only_explicit_codex_mentions_include_the_large_body() {
    struct Inspect(bool);
    impl Adapter for Inspect {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let input = codex::provider_input(&context);
            let doc = &input["document_references"][0];
            assert_eq!(doc["bytes"], 55_000);
            assert_eq!(doc.get("text").is_some(), self.0);
            assert_eq!(input.to_string().contains(NOTICE), self.0);
            Box::new([Event::Text("Checked.".into()), Event::Complete].into_iter())
        }
    }
    for (provider, active) in [
        (Provider::Codex, true),
        (Provider::Codex, false),
        (Provider::Cursor, false),
        (Provider::Opencode, false),
    ] {
        let project = Project::new();
        let body = contract(55_000);
        fs::write(project.root().join("brief.md"), &body).unwrap();
        let mut req = if active {
            active_request(&project)
        } else {
            request(&project, Route::Mention, &body)
        };
        req.provider = provider;
        dispatch_with(
            &mut Conversation::default(),
            &project,
            req,
            &Inspect(provider == Provider::Codex && !active),
        )
        .unwrap();
    }
}

#[test]
fn active_document_uses_one_revision_bound_snapshot_or_reference() {
    for bytes in [49152, 49153] {
        let project = Project::new();
        let body = contract(bytes);
        fs::write(project.root().join("brief.md"), &body).unwrap();
        let recorder = Recorder::default();
        dispatch_with(
            &mut retrieval_chat(),
            &project,
            active_request(&project),
            &recorder,
        )
        .unwrap();
        assert_eq!(
            recorder.prompt.take(),
            format!("[pilot/brief.md] {QUESTION}")
        );
        assert!(recorder.selection.take().is_none());
        assert_eq!(project.history().load().unwrap()[0].references, 1);
        assert_eq!(
            recorder.documents.take().as_array().unwrap().len(),
            usize::from(bytes > 49152)
        );
        assert_eq!(
            recorder.files.take(),
            if bytes <= 49152 { vec![body] } else { vec![] }
        );
    }
}

#[test]
fn active_document_rejects_external_changes_before_preparation_and_dispatch() {
    for bytes in [49152, 49153] {
        let project = Project::new();
        let path = project.root().join("brief.md");
        let body = contract(bytes);
        fs::write(&path, &body).unwrap();
        let mut chat = retrieval_chat();
        let stale = active_request(&project);
        let prepared = chat
            .prepare_with_history(
                &project.workspace,
                &project.private,
                active_request(&project),
                None,
                true,
            )
            .unwrap();
        fs::write(&path, body.replace("30 days", "90 days")).unwrap();
        let recorder = Recorder::default();
        assert!(
            chat.approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                &project.history(),
                &recorder
            )
            .is_err()
        );
        assert!(
            dispatch_with(&mut chat, &project, stale, &recorder)
                .err()
                .unwrap()
                .to_string()
                .contains("changed on disk")
        );
        assert_eq!(recorder.calls.get(), 0);
        assert!(project.history().load().unwrap().is_empty());
    }
}

#[test]
fn active_document_requires_ordinary_ask_without_explicit_attachments() {
    let project = Project::new();
    for case in ["edit", "override", "blank", "no research"] {
        let mut req = active_request(&project);
        match case {
            "edit" => req.mode = Mode::Edit,
            "override" => req.inline.push(InlineAttachment::File {
                at: 0,
                path: "root-0/brief.md".into(),
                directory: false,
            }),
            "blank" => req.prompt.clear(),
            _ => req.research = None,
        }
        let recorder = Recorder::default();
        assert!(
            dispatch_with(&mut retrieval_chat(), &project, req, &recorder).is_err(),
            "{case}"
        );
        assert_eq!(recorder.calls.get(), 0);
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Omarchy integration requires isolated Pandoc, bubblewrap and the host user bus"]
fn imported_docx_first_ask() {
    use crate::docx::{self, ImportControl};
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let original = docx::tests::contract_docx(NOTICE);
    for provider in [Provider::Codex, Provider::Cursor] {
        for route in [Route::Ask, Route::Passage, Route::Mention] {
            let project = Project::new();
            let source = project.root().join("contract.docx");
            fs::write(&source, &original).unwrap();
            let (_, root, _) = project.workspace.route("root-0/contract.docx").unwrap();
            let imported =
                docx::import_docx(root, "contract.docx", "", "review", &ImportControl::new())
                    .unwrap();
            let path = format!("root-0/{}", imported.markdown_path);
            let saved = root.read(&imported.markdown_path).unwrap();
            let body = saved.text.unwrap();
            assert!(body.len() > 49152 && body.find(NOTICE).unwrap() > 49152);
            let mut req = request(&project, Route::Ask, "");
            req.inline.push(match route {
                Route::Ask => InlineAttachment::ActiveDocument {
                    path: path.clone(),
                    base: saved.revision,
                },
                Route::Mention => InlineAttachment::File {
                    at: QUESTION.len(),
                    path: path.clone(),
                    directory: false,
                },
                Route::Passage => {
                    let start = body.find(NOTICE).unwrap();
                    let range = SourceMap::new(&body)
                        .unwrap()
                        .editor_range(start..start + NOTICE.len())
                        .unwrap();
                    InlineAttachment::Selection {
                        at: QUESTION.len(),
                        path: path.clone(),
                        base: saved.revision,
                        from: range.start,
                        to: range.end,
                    }
                }
                _ => unreachable!(),
            });
            assert!(project.history().load().unwrap().is_empty());
            let expected = (!matches!(route, Route::Passage)).then_some(path.as_str());
            let file = project.root().join(&imported.markdown_path);
            if provider == Provider::Codex {
                codex_first_ask(&project, req, body.len(), expected, 1000);
            } else {
                let _fixture = cursor_fixture(&project, &file, body.len());
                req.provider = provider;
                cursor_ask(&project, req, "", expected);
            }
            let history = project.history().load().unwrap();
            assert_eq!(history.len(), 1);
            assert!(history[0].prompt.contains("review/contract.md"));
            assert!(!history[0].prompt.contains(NOTICE));
            assert_eq!(fs::read(source).unwrap(), original);
            assert_eq!(fs::read_to_string(file).unwrap(), body);
            eprintln!(
                "{} {route:?} {} bytes",
                serde_json::json!(provider),
                body.len()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_document_review_restarts_after_interruption() {
    use crate::agent::document_review::transport::{Action, Request, Task};
    use std::sync::atomic::{AtomicBool, Ordering};
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let project = Project::new();
    let path = project.root().join("brief.md");
    let body = format!("FIRST-ONLY{}", "a".repeat(20000));
    fs::write(&path, &body).unwrap();
    let _fixture = cursor_fixture(&project, &path, body.len());
    let accounts = codex::auth::AccountStore::new(project.temp.join("codex-accounts"));
    let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
    let (_, root, relative) = project.workspace.route("root-0/brief.md").unwrap();
    let revision = root.read(relative).unwrap().revision;
    let stop = AtomicBool::new(false);
    let send = |action, binding| {
        Task::prepare(
            &project.workspace,
            &project.private,
            &project.history(),
            Request {
                action,
                model: None,
                binding,
                path: "root-0/brief.md".into(),
                revision: revision.clone(),
                provider: "cursor".into(),
            },
        )
        .unwrap()
        .run(&accounts, &cursor, &stop)
    };
    let preview = send(Action::Inspect, None).unwrap();
    let key = Some(preview.binding);
    assert!(!preview.saved);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(180));
            stop.store(true, Ordering::Release);
        });
        assert!(send(Action::Start, key.clone()).is_err());
    });
    stop.store(false, Ordering::Release);
    assert_eq!(
        send(Action::Resume, key.clone()).unwrap().summary.completed,
        1
    );
    let summary = send(Action::Resume, key).unwrap().summary;
    assert!(!summary.partial);
    assert_eq!(summary.completed, 2);
    assert_eq!(summary.findings[0].batches, [0, 1]);
}

mod collaboration;

#[cfg(all(feature = "acp-prototype", target_os = "linux"))]
#[test]
#[ignore = "requires Linux bubblewrap and Python"]
fn opencode_document_access_and_review() {
    use crate::agent::document_review::transport::{Action, Request as Batch, Task};
    let project = Project::new();
    let body = contract(52 * 1024);
    fs::write(project.root().join("brief.md"), &body).unwrap();
    let h = project.history();
    let mut req = request(&project, Route::Mention, &body);
    req.provider = Provider::Opencode;
    let mut chat = Conversation::default();
    let prepared = chat
        .prepare_in_chat_with_policy(
            &project.workspace,
            &project.private,
            req,
            &h,
            None,
            true,
            Some("fixture"),
        )
        .unwrap();
    chat.approve_with(
        &prepared.id,
        &project.workspace,
        &project.private,
        &h,
        &acp::scripted(false),
    )
    .unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(12);
    loop {
        assert!(Instant::now() < deadline);
        match project.poll(&mut chat, &prepared.id) {
            Update::Waiting | Update::Delta { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            Update::Done {
                message,
                staged: None,
            } => {
                assert_eq!(message.answer, NOTICE);
                assert_eq!(message.sources.len(), 16);
                assert!(message.sources.last().unwrap().line > 1000);
                assert_eq!(message.usage.unwrap().context, Some(420));
                break;
            }
            Update::Failed { error, .. } => panic!("{error}"),
            _ => panic!("Unexpected proposal"),
        }
    }
    let (_, root, path) = project.workspace.route("root-0/brief.md").unwrap();
    let revision = root.read(path).unwrap().revision;
    let batch = |action, binding| {
        let task = Task::prepare(
            &project.workspace,
            &project.private,
            &h,
            Batch {
                path: "root-0/brief.md".into(),
                revision: revision.clone(),
                provider: "opencode".into(),
                model: Some("fixture/model".into()),
                action,
                binding,
            },
        )
        .unwrap();
        task.process(
            "fixture",
            &acp::scripted(true),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap()
    };
    let inspect = batch(Action::Inspect, None);
    let mut progress = batch(Action::Start, Some(inspect.binding));
    for _ in 0..progress.summary.total {
        if !progress.summary.resumable {
            break;
        }
        progress = batch(Action::Resume, Some(progress.binding));
    }
    assert!(progress.summary.total > 1);
    assert_eq!(progress.summary.total, progress.summary.completed);
    assert_eq!(progress.summary.findings.len(), 1);
    assert!(h.saved_review("opencode", "fixture").is_ok());
    assert!(h.saved_review("opencode", "foreign").is_err());
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        body
    );
}
