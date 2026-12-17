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
