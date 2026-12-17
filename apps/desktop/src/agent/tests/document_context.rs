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
    fail: bool,
}

impl Adapter for Recorder {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert!(context.research.is_some());
        self.calls.set(self.calls.get() + 1);
        self.prompt.set(context.prompt.into());
        self.files
            .set(context.files.iter().map(|file| file.text.clone()).collect());
        self.selection
            .set(context.selection.map(|s| s.text.clone()));
        if self.fail {
            Box::new(std::iter::once(Event::Failed(FAILURE.into())))
        } else {
            Box::new(std::iter::once(Event::Text("Recorded.".into())))
        }
    }
}

fn dispatch(project: &Project, request: Request, recorder: &Recorder) -> io::Result<Update> {
    let mut chat = Conversation::default();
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
    let first = project.poll(&mut chat, &prepared.id);
    Ok(if matches!(first, Update::Delta { .. }) {
        project.poll(&mut chat, &prepared.id)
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
            if bytes > LIMIT && !matches!(route, Route::Ask) {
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
                Route::Passage | Route::Mention => assert_eq!(files, [body.as_str()]),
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

// DC-02 executable specification. Only this test module models the future route.
// DC-03 and DC-04 replace these predictions with assertions on actual dispatch.
#[derive(Debug, PartialEq)]
enum Disclosure {
    Inline,
    Snapshot,
    Reference,
    Refuse,
}

fn disclosure(route: Route, bytes: usize, retrieval: bool) -> Disclosure {
    match route {
        Route::Passage => Disclosure::Inline,
        Route::Mention | Route::Edit if bytes <= DOCUMENT_BYTES => Disclosure::Snapshot,
        Route::Mention if retrieval => Disclosure::Reference,
        Route::Edit | Route::Mention => Disclosure::Refuse,
        Route::Ask => unreachable!("ordinary Ask has no explicit attachment"),
    }
}

#[test]
fn explicit_context_contract_by_size_and_capability() {
    use Disclosure::*;
    for (bytes, retrieval, named, edit) in [
        (49152, false, Snapshot, Snapshot),
        (49152, true, Snapshot, Snapshot),
        (49153, false, Refuse, Refuse),
        (49153, true, Reference, Refuse),
    ] {
        assert_eq!(disclosure(Route::Passage, bytes, retrieval), Inline);
        assert_eq!(disclosure(Route::Mention, bytes, retrieval), named);
        assert_eq!(disclosure(Route::Edit, bytes, retrieval), edit);
    }
}

#[test]
fn passage_contract_uses_exact_saved_range_and_citation_only_history() {
    let project = Project::new();
    for bytes in [49152, 49153, 1024 * 1024] {
        let body = contract(bytes);
        fs::write(project.root().join("brief.md"), &body).unwrap();
        let mut req = request(&project, Route::Passage, &body);
        let InlineAttachment::Selection {
            path,
            base,
            from,
            to,
            ..
        } = req.inline.pop().unwrap()
        else {
            unreachable!()
        };
        // Exercise the existing range validator independently of inline expansion.
        let captured = capture(
            &project.workspace,
            &mut ContextReader::new(&project.private),
            Selection {
                path,
                base: Some(base.clone()),
                from: Some(from),
                to: Some(to),
            },
            Mode::Ask,
        )
        .unwrap();
        assert_eq!(captured.path, "root-0/brief.md");
        assert_eq!(captured.base, base);
        assert_eq!(captured.text, NOTICE);
        assert_eq!(&body[captured.from..captured.to], NOTICE);
        let line = body[..captured.from].matches('\n').count() + 1;
        let citation = format!("[pilot/brief.md l{line}]");
        let prompt = format!("{QUESTION}\"{NOTICE}\" {citation}");
        let stored = format!("{QUESTION}{citation}");
        req.selection = Some(Selection {
            path: captured.path,
            base: Some(base),
            from: Some(from),
            to: Some(to),
        });
        let recorder = Recorder::default();
        assert!(matches!(
            dispatch(&project, req, &recorder).unwrap(),
            Update::Done { .. }
        ));
        assert_eq!(recorder.selection.take().as_deref(), Some(NOTICE));
        assert!(recorder.files.take().is_empty());
        assert!(!recorder.prompt.take().contains("Adjacent clause."));
        if bytes <= DOCUMENT_BYTES {
            let prepared = Conversation::default()
                .prepare(
                    &project.workspace,
                    &project.private,
                    request(&project, Route::Passage, &body),
                )
                .unwrap();
            assert_eq!(prepared.prompt, prompt);
            assert_eq!(prepared.stored_prompt, stored);
        }
    }
}

#[test]
fn reference_requires_current_root_revision_and_access() {
    use crate::workspace::research::Grant;
    let project = Project::new();
    let body = contract(49153);
    let path = project.root().join("brief.md");
    fs::write(&path, &body).unwrap();
    let grant = Grant::prepare(
        &project.workspace,
        &project.private,
        "workspace",
        None,
        false,
    )
    .unwrap();
    let target = project.request(&[]).selection.unwrap();
    let base = target.base.unwrap();
    // Model a host-held binding with existing production guards. Never expose
    // the local revision (which includes device and inode) as a provider ID.
    let resolve = |workspace: &ActiveWorkspace| -> io::Result<usize> {
        grant.revalidate(workspace)?;
        let (_, root, relative) = workspace.route(&target.path)?;
        let (source, _) = checked_source(
            &mut ContextReader::new(&project.private),
            root,
            relative,
            Some(&base),
        )?;
        Ok(source.len())
    };
    assert_eq!(resolve(&project.workspace).unwrap(), body.len());
    let other = Project::new();
    fs::write(other.root().join("brief.md"), &body).unwrap();
    assert!(grant.revalidate(&other.workspace).is_err());
    fs::write(project.root().join(".offishignore"), "brief.md\n").unwrap();
    assert!(resolve(&project.workspace).is_err());
    fs::write(project.root().join(".offishignore"), "").unwrap();
    assert_eq!(resolve(&project.workspace).unwrap(), body.len());
    fs::write(&path, body.replace("30 days", "90 days")).unwrap();
    assert!(resolve(&project.workspace).is_err());
    fs::remove_file(&path).unwrap();
    assert!(resolve(&project.workspace).is_err());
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
    assert_eq!(recorder.calls.get(), 0);
    assert!(project.history().load().unwrap().is_empty());
}
