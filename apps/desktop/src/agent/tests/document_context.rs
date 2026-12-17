use super::*;
use std::time::Instant;

const NOTICE: &str = "Give 30 days’ notice.";
const QUESTION: &str = "What notice is required?";
const FAILURE: &str = "Synthetic provider refusal.";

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
    recorder: &Recorder,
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
        "refs/large.txt",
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
