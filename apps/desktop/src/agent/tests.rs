use super::*;
use crate::workspace::review::Acceptance;
use crate::workspaces::SavedWorkspace;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};

fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    crate::platform::test_symlink(target.as_ref(), link.as_ref());
    Ok(())
}

const PASSAGE: &str = "Keep the first release on the current schedule.";
const BRIEF: &str = "\u{feff}---\r\nstatus: draft\r\n---\r\n\r\nCafé 😀\r\nKeep the first release on the current schedule.\r\n";
const REF: &str = "The pilot date moves to 14 December. REF_PRIVATE_CONTENT.";
const CANARY: &str = "token=UNAPPROVED_CANARY";
const PROMPT: &str = "Revise the launch schedule.";

#[test]
fn expands_inline_passages_and_files_into_the_approved_provider_message() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    let selection = request.selection.take().unwrap();
    let base = selection.base.unwrap();
    request.mode = Mode::Ask;
    request.prompt = "Café: compare  with  and ".into();
    let first = "Café: compare ".len();
    let second = "Café: compare  with ".len();
    let last = request.prompt.len();
    let start = BRIEF.find("Café 😀").unwrap();
    let range = SourceMap::new(BRIEF)
        .unwrap()
        .editor_range(start..start + "Café 😀".len())
        .unwrap();
    request.inline = vec![
        InlineAttachment::Selection {
            at: first,
            path: selection.path.clone(),
            base: base.clone(),
            from: selection.from.unwrap(),
            to: selection.to.unwrap(),
        },
        InlineAttachment::Selection {
            at: second,
            path: selection.path.clone(),
            base,
            from: range.start,
            to: range.end,
        },
        InlineAttachment::File {
            at: last,
            path: "root-0/refs/assumptions.md".into(),
            directory: false,
        },
    ];
    let expected = format!(
        "Café: compare \"{PASSAGE}\" [pilot/brief.md l6] with \"Café 😀\" [pilot/brief.md l5] and [pilot/refs/assumptions.md]"
    );
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    assert_eq!(prepared.prompt, expected);
    assert!(prepared.selection.is_none());
    assert_eq!(prepared.files.len(), 2);
    assert_eq!(prepared.files[0].text, BRIEF);
    assert_eq!(prepared.files[0].label.as_deref(), Some("pilot/brief.md"));
    assert_eq!(prepared.files[1].text, REF);

    struct Verify<'a>(&'a str);
    impl Adapter for Verify<'_> {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            assert_eq!(context.prompt, self.0);
            assert_eq!(context.files[0].text, BRIEF);
            assert_eq!(context.files[1].text, REF);
            assert!(context.selection.is_none());
            Box::new(std::iter::empty())
        }
    }
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
            &Verify(&expected),
        )
        .unwrap();
}

#[test]
fn inline_passages_are_revalidated_before_approval() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    let selection = request.selection.take().unwrap();
    request.mode = Mode::Ask;
    request.inline = vec![InlineAttachment::Selection {
        at: 0,
        path: selection.path,
        base: selection.base.unwrap(),
        from: selection.from.unwrap(),
        to: selection.to.unwrap(),
    }];
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    fs::write(project.root().join("brief.md"), "changed").unwrap();
    let error = conversation
        .approve(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
        )
        .err()
        .expect("a changed attachment cannot be approved");
    assert!(error.to_string().contains("changed on disk"));
    assert!(project.history().load().unwrap().is_empty());
}

struct Project {
    temp: PathBuf,
    workspace: ActiveWorkspace,
    private: Vec<PathBuf>,
}

impl Project {
    fn new() -> Self {
        let serial = TURN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = crate::platform::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("offish-agent-{}-{serial}", std::process::id()));
        let root = temp.join("pilot");
        let private = root.join("private");
        fs::create_dir_all(root.join("refs")).unwrap();
        fs::create_dir(&private).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join("brief.md"), BRIEF).unwrap();
        fs::write(root.join("refs/assumptions.md"), REF).unwrap();
        fs::write(root.join("refs/large.txt"), "x".repeat(48 * 1024 + 1)).unwrap();
        fs::write(root.join("refs/blocked.txt"), CANARY).unwrap();
        fs::write(root.join("refs/local.ignore"), CANARY).unwrap();
        fs::write(root.join(".offishignore"), "refs/blocked.txt\n").unwrap();
        fs::write(root.join("refs/.gitignore"), "*.ignore\n").unwrap();
        fs::write(root.join(".git/config"), CANARY).unwrap();
        fs::write(private.join("token.txt"), CANARY).unwrap();
        fs::write(root.join(".env"), CANARY).unwrap();
        fs::write(temp.join("outside.txt"), CANARY).unwrap();
        symlink(temp.join("outside.txt"), root.join("refs/link.txt")).unwrap();
        fs::hard_link(temp.join("outside.txt"), root.join("refs/hardlink.txt")).unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![root],
                custom_name: None,
                retired_root_ids: Default::default(),
            },
            &temp.join("recovery"),
        );
        Self {
            temp,
            workspace,
            private: vec![private],
        }
    }

    fn root(&self) -> &Path {
        &self.workspace.record.roots[0]
    }

    fn history(&self) -> HistoryStore {
        HistoryStore::new(&self.temp.join("chat"), &self.workspace).unwrap()
    }

    fn request(&self, mentions: &[(&str, bool)]) -> Request {
        let (_, root, relative) = self.workspace.route("root-0/brief.md").unwrap();
        let offset = BRIEF.find(PASSAGE).unwrap();
        let range = SourceMap::new(BRIEF)
            .unwrap()
            .editor_range(offset..offset + PASSAGE.len())
            .unwrap();
        Request {
            inline: Vec::new(),
            provider: Provider::Offline,
            prompt: PROMPT.into(),
            mode: Mode::Edit,
            folder: None,
            settings: codex::Settings::default(),
            selection: Some(Selection {
                path: "root-0/brief.md".into(),
                base: Some(root.read(relative).unwrap().revision),
                from: Some(range.start),
                to: Some(range.end),
            }),
            mentions: mentions
                .iter()
                .map(|(path, directory)| Mention {
                    path: format!("root-0/{path}"),
                    directory: *directory,
                })
                .collect(),
            research: None,
        }
    }

    fn prepare(&self, conversation: &mut Conversation, mentions: &[(&str, bool)]) -> Prepared {
        conversation
            .prepare(&self.workspace, &self.private, self.request(mentions))
            .unwrap()
    }

    fn poll(&self, conversation: &mut Conversation, id: &str) -> Update {
        conversation
            .poll(id, &self.workspace, &self.private, &self.history())
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.temp).unwrap();
    }
}

#[test]
fn scoped_disclosure_refuses_canaries_even_as_explicit_mentions() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    for path in [
        "../outside.txt",
        "refs/link.txt",
        "refs/hardlink.txt",
        "refs/blocked.txt",
        "refs/local.ignore",
        ".git/config",
        ".env",
        "private/token.txt",
        "refs/large.txt",
    ] {
        let result = conversation.prepare(
            &project.workspace,
            &project.private,
            project.request(&[(path, false)]),
        );
        assert!(result.is_err(), "unexpected disclosure from {path}");
        let error = result.err().unwrap();
        assert!(!error.to_string().contains(CANARY));
        if path == "refs/large.txt" {
            assert!(error.to_string().contains("48 KiB"), "{error}");
        }
    }
    let prepared = project.prepare(
        &mut conversation,
        &[("refs", true), ("refs/assumptions.md", false)],
    );
    assert_eq!(prepared.selection.as_ref().unwrap().text, PASSAGE);
    assert!(prepared.limited);
    assert_eq!(prepared.files.len(), 1);
    assert_eq!(prepared.files[0].text, REF);
    assert!(!serde_json::to_string(&prepared).unwrap().contains(CANARY));
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Revoked
    ));
    assert!(project.history().load().unwrap().is_empty());
}

#[test]
fn an_explicit_markdown_mention_includes_a_document_over_4_kib() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let body = format!("# Note\n\n{}", "sentence ".repeat(2_000));
    assert!(body.len() > 4096 && body.len() < 48 * 1024);
    fs::write(project.root().join("refs/note.md"), &body).unwrap();
    let prepared = project.prepare(&mut conversation, &[("refs/note.md", false)]);
    let note = prepared
        .files
        .iter()
        .find(|file| file.path.ends_with("note.md"))
        .unwrap();
    assert_eq!(note.text, body);
    assert!(!prepared.limited);
}

#[test]
fn a_reference_to_the_active_document_preserves_the_captured_scope() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let prepared = project.prepare(
        &mut conversation,
        &[("brief.md", false), ("refs/assumptions.md", false)],
    );
    assert_eq!(prepared.selection.unwrap().text, PASSAGE);
    assert_eq!(prepared.files.len(), 1);
    assert_eq!(prepared.files[0].text, REF);
    assert!(!prepared.limited);

    let mut request = project.request(&[("brief.md", false)]);
    let selection = request.selection.as_mut().unwrap();
    selection.from = None;
    selection.to = None;
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    assert_eq!(
        prepared.selection.unwrap().text,
        BRIEF[front_matter_range(BRIEF).unwrap().end..]
    );
    assert!(prepared.files.is_empty());
    assert!(!prepared.limited);
}

#[test]
fn approved_snapshot_is_immutable_and_stages_an_exact_review_edit() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let prepared = project.prepare(&mut conversation, &[("refs/assumptions.md", false)]);
    fs::write(project.root().join("refs/assumptions.md"), CANARY).unwrap();
    let history = project.history();
    assert!(
        conversation
            .approve(
                "different id",
                &project.workspace,
                &project.private,
                &history
            )
            .is_err()
    );
    conversation
        .approve(&prepared.id, &project.workspace, &project.private, &history)
        .unwrap();
    let mut answer = String::new();
    let Update::Delta { text } = project.poll(&mut conversation, &prepared.id) else {
        panic!("expected the coalesced preview");
    };
    answer.push_str(&text);
    assert!(answer.contains("prepared a revision"));
    assert!(answer.contains("Checking the edit"));
    let Update::Done {
        message,
        staged:
            Some(Staged::Edit {
                path: staged_path,
                proposal,
                ..
            }),
    } = project.poll(&mut conversation, &prepared.id)
    else {
        panic!("expected a validated proposal");
    };
    assert_eq!(message.answer, answer);
    assert_eq!(
        proposal.hunks[0].edit.replacement,
        "Plan for the pilot on 14 December."
    );
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );
    let (_, root, path) = project.workspace.route(&staged_path).unwrap();
    let result = root
        .accept_proposal(&proposal, &["selection".into()])
        .unwrap();
    let Acceptance::Accepted {
        revision,
        checkpoint_id,
        ..
    } = result
    else {
        panic!("acceptance conflicted")
    };
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF.replace(PASSAGE, "Plan for the pilot on 14 December."),
    );
    root.restore_checkpoint(path, &revision, checkpoint_id)
        .unwrap();
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );

    let stored = fs::read_to_string(project.temp.join("chat/1.json")).unwrap();
    assert!(stored.contains(PROMPT));
    for private in [PASSAGE, REF, CANARY, "assumptions.md"] {
        assert!(!stored.contains(private));
    }
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(project.temp.join("chat/1.json"))
                .unwrap()
                .permissions()
        ) & 0o777,
        0o600
    );
    assert!(crate::platform::private_path(&project.temp.join("chat/1.json")).unwrap());
}

struct Instrumented<'a> {
    polled: &'a Cell<usize>,
    malicious: bool,
}

impl Adapter for Instrumented<'_> {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert_eq!(context.prompt, PROMPT);
        let selection = context.selection.unwrap();
        assert_eq!(selection.text, PASSAGE);
        assert_eq!(context.files.len(), 1);
        assert_eq!(context.files[0].text, REF);
        self.polled.set(self.polled.get() + 1);
        let from = if self.malicious { 0 } else { selection.from };
        let events = [
            Event::Text("A first delta.".into()),
            Event::Candidate(SourceEdit {
                from,
                to: selection.to,
                expected: selection.text.clone(),
                replacement: "Replace this.".into(),
            }),
        ];
        Box::new(events.into_iter())
    }
}

#[test]
fn revocation_and_stale_or_out_of_selection_candidates_produce_no_edits() {
    let project = Project::new();
    let history = project.history();
    let mut conversation = Conversation::default();
    let declines = project.prepare(&mut conversation, &[("refs/assumptions.md", false)]);
    conversation.cancel(&declines.id, &history).unwrap();
    let runs = Cell::new(0);
    let adapter = Instrumented {
        polled: &runs,
        malicious: true,
    };
    assert!(
        conversation
            .approve_with(
                &declines.id,
                &project.workspace,
                &project.private,
                &history,
                &adapter
            )
            .is_err()
    );
    assert_eq!(runs.get(), 0);

    for cancel in [true, false] {
        let prepared = project.prepare(&mut conversation, &[("refs/assumptions.md", false)]);
        conversation
            .approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                &history,
                &adapter,
            )
            .unwrap();
        assert!(matches!(
            project.poll(&mut conversation, &prepared.id),
            Update::Delta { .. }
        ));
        if cancel {
            conversation.cancel(&prepared.id, &history).unwrap();
            assert!(matches!(
                project.poll(&mut conversation, &prepared.id),
                Update::Revoked
            ));
            assert!(matches!(
                history.load().unwrap().last().unwrap().outcome,
                Outcome::Cancelled
            ));
        } else {
            assert!(matches!(
                project.poll(&mut conversation, &prepared.id),
                Update::Done { staged: None, .. }
            ));
        }
    }

    let prepared = project.prepare(&mut conversation, &[]);
    conversation
        .approve(&prepared.id, &project.workspace, &project.private, &history)
        .unwrap();
    let external = format!("{BRIEF}\r\nExternal update.\r\n");
    fs::write(project.root().join("brief.md"), &external).unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Delta { .. }
    ));
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { staged: None, .. }
    ));
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        external
    );
}

#[test]
fn history_caps_turns_and_deletion_cannot_be_undone_by_late_completion() {
    let project = Project::new();
    let history = project.history();
    let mut conversation = Conversation::default();
    for _ in 0..21 {
        let prepared = project.prepare(&mut conversation, &[]);
        conversation
            .approve(&prepared.id, &project.workspace, &project.private, &history)
            .unwrap();
        conversation.revoke();
    }
    let restored = project.history().load().unwrap();
    assert_eq!(restored.len(), 20);
    assert!(
        restored
            .iter()
            .all(|message| matches!(message.outcome, Outcome::Interrupted))
    );
    assert!(matches!(
        project.poll(&mut Conversation::default(), &restored[0].id),
        Update::Revoked
    ));
    assert!(HistoryStore::new(&project.root().join("private/chat"), &project.workspace).is_err());

    let prepared = project.prepare(&mut conversation, &[]);
    conversation
        .approve(&prepared.id, &project.workspace, &project.private, &history)
        .unwrap();
    history.clear().unwrap();
    conversation.cancel(&prepared.id, &history).unwrap();
    assert!(history.load().unwrap().is_empty());
    assert!(
        !fs::read_to_string(project.temp.join("chat/1.json"))
            .unwrap()
            .contains(PROMPT)
    );
}

#[test]
fn whole_document_ask_completes_without_proposal_or_write() {
    let project = Project::new();
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    let selection = request.selection.as_mut().unwrap();
    selection.from = None;
    selection.to = None;
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    let document = prepared.selection.as_ref().unwrap();
    assert!(document.whole);
    assert_eq!(document.text, BRIEF);
    conversation
        .approve(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Delta { .. }
    ));
    let Update::Done {
        message,
        staged: None,
    } = project.poll(&mut conversation, &prepared.id)
    else {
        panic!("Ask returned a proposal");
    };
    assert!(matches!(message.outcome, Outcome::Complete));
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );
}

#[test]
fn unselected_edit_stages_only_changed_body_bytes() {
    let project = Project::new();
    let mut request = project.request(&[]);
    let selection = request.selection.as_mut().unwrap();
    selection.from = None;
    selection.to = None;
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    let selection = prepared.selection.as_ref().unwrap();
    let metadata = front_matter_range(BRIEF).unwrap();
    assert_eq!(selection.from, metadata.end);
    assert_eq!(selection.text, BRIEF[metadata.end..]);
    let from = BRIEF.find("Café").unwrap();
    let staged = selection
        .stage(
            &prepared.id,
            SourceEdit {
                from: selection.from,
                to: selection.to,
                expected: selection.text.clone(),
                replacement: selection.text.replace("Café", "Cafè"),
            },
            &project.workspace,
            &project.private,
        )
        .unwrap();
    let Staged::Edit {
        path: staged_path,
        proposal,
        ..
    } = staged
    else {
        panic!("expected edit")
    };
    let edit = &proposal.hunks[0].edit;
    assert_eq!(edit.from, from + 3);
    assert_eq!(edit.expected, "é");
    assert_eq!(edit.replacement, "è");
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );
    let (_, root, path) = project.workspace.route(&staged_path).unwrap();
    assert!(matches!(
        root.accept_proposal(&proposal, &["document".into()])
            .unwrap(),
        Acceptance::Accepted { .. }
    ));
    assert_eq!(
        root.read(path).unwrap().text.unwrap(),
        BRIEF.replace("Café", "Cafè")
    );
}

fn create_turn(
    project: &Project,
    conversation: &mut Conversation,
    destination: &str,
) -> (String, Update) {
    let mut request = project.request(&[]);
    request.selection = None;
    request.folder = Some("root-0/refs".into());
    request.prompt = format!("Create Markdown file {destination}");
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    conversation
        .approve(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
        )
        .unwrap();
    assert!(matches!(
        project.poll(conversation, &prepared.id),
        Update::Delta { .. }
    ));
    let final_update = project.poll(conversation, &prepared.id);
    (prepared.id, final_update)
}

#[test]
fn creation_is_reviewed_exclusive_and_undoable_only_at_the_created_revision() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let path = "root-0/refs/happy.md";
    let file = project.root().join("refs/happy.md");
    let resolve = |conversation: &mut Conversation, id: &str, accept| {
        conversation.resolve_creation(id, accept, &project.workspace, &project.private)
    };

    let (id, update) = create_turn(&project, &mut conversation, "happy.md");
    let Update::Done {
        staged:
            Some(Staged::Create {
                id: preview_id,
                path: preview_path,
                text,
            }),
        ..
    } = update
    else {
        panic!("expected a creation preview");
    };
    assert_eq!(preview_path, path);
    assert_eq!(preview_id, id);
    assert_eq!(text.lines().count(), 3);
    assert!(!file.exists());
    assert!(resolve(&mut conversation, "unapproved", true).is_err());
    assert!(resolve(&mut conversation, &id, false).unwrap().is_none());
    assert!(!file.exists());
    assert!(resolve(&mut conversation, &id, true).is_err());

    let (id, _) = create_turn(&project, &mut conversation, "pilot/refs/happy.md");
    fs::write(&file, "Another writer").unwrap();
    assert_eq!(
        resolve(&mut conversation, &id, true).err().unwrap().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "Another writer");
    fs::remove_file(&file).unwrap();

    let (id, _) = create_turn(&project, &mut conversation, "pilot/refs/happy.md");
    assert_eq!(
        resolve(&mut conversation, &id, true).unwrap().unwrap().path,
        path
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    assert!(resolve(&mut conversation, &id, true).is_err());

    conversation.clear_turn();
    conversation
        .undo_creation(path, &project.workspace)
        .unwrap();
    assert!(!file.exists());
    let (_, root, _) = project.workspace.route(path).unwrap();
    let trash = root.list_trash().unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].path, "refs/happy.md");

    let (id, _) = create_turn(&project, &mut conversation, "happy.md");
    resolve(&mut conversation, &id, true).unwrap();
    fs::write(&file, "I edited this").unwrap();
    assert!(
        conversation
            .undo_creation(path, &project.workspace)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "I edited this");
}

#[test]
fn creation_rejects_excluded_targets_and_a_replaced_parent() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let root = project.root();
    symlink(&project.temp, root.join("outside")).unwrap();
    symlink(project.temp.join("missing"), root.join("refs/taken.md")).unwrap();
    fs::write(root.join(".offishignore"), "refs/excluded.md\n").unwrap();
    for name in [
        "/tmp/file.md",
        "../file.md",
        "pilot/../file.md",
        "pilot/outside/file.md",
        "pilot/private/file.md",
        "pilot/.git/file.md",
        "excluded.md",
        ".hidden.md",
        "taken.md",
        "brief.txt",
        "pilot/unknown/file.md",
        r"C:\file.md",
    ] {
        let (_, update) = create_turn(&project, &mut conversation, name);
        assert!(matches!(update, Update::Failed { .. }), "{name}");
    }

    let (id, _) = create_turn(&project, &mut conversation, "file.md");
    conversation.cancel(&id, &project.history()).unwrap();
    assert!(
        conversation
            .resolve_creation(&id, true, &project.workspace, &project.private)
            .is_err()
    );
    assert!(!root.join("refs/file.md").exists());

    let (id, _) = create_turn(&project, &mut conversation, "file.md");
    fs::rename(root.join("refs"), root.join("old-refs")).unwrap();
    fs::create_dir(root.join("refs")).unwrap();
    assert!(
        conversation
            .resolve_creation(&id, true, &project.workspace, &project.private)
            .is_err()
    );
    assert!(!root.join("refs/file.md").exists());
    assert!(!root.join("old-refs/file.md").exists());
}

#[test]
fn explicit_context_is_the_only_material_the_provider_receives() {
    let project = Project::new();
    let history = project.history();
    let brief = project.root().join("brief.md");
    let saved = fs::read(&brief).unwrap();
    let mut conversation = Conversation::default();

    let ask = Request {
        inline: Vec::new(),
        provider: Provider::Offline,
        prompt: "What is the schedule?".into(),
        mode: Mode::Ask,
        folder: None,
        settings: codex::Settings::default(),
        selection: None,
        mentions: vec![Mention {
            path: "root-0/brief.md".into(),
            directory: false,
        }],
        research: None,
    };
    let prepared = conversation
        .prepare(&project.workspace, &project.private, ask)
        .unwrap();
    assert!(prepared.selection.is_none());
    assert!(prepared.files.iter().any(|file| file.text.contains("Café")));
    conversation
        .approve(&prepared.id, &project.workspace, &project.private, &history)
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Delta { .. }
    ));
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done { message, staged } => {
            assert!(staged.is_none());
            assert_eq!(message.answer, "I received 1 text references.");
            assert!(!message.answer.contains(PASSAGE));
        }
        _ => panic!("expected the approved ask snapshot"),
    }
    assert_eq!(fs::read(&brief).unwrap(), saved);

    conversation.cancel("missing", &history).unwrap();
    let mut bare = project.request(&[]);
    bare.mode = Mode::Ask;
    bare.selection = None;
    bare.mentions.clear();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, bare)
        .unwrap();
    assert!(prepared.selection.is_none());
    assert!(prepared.files.is_empty());
    conversation.cancel(&prepared.id, &history).unwrap();
    assert_eq!(fs::read(&brief).unwrap(), saved);

    let mut creating = project.request(&[]);
    creating.selection = None;
    creating.folder = Some("root-0".into());
    creating.prompt = "Create Markdown file notes.md".into();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, creating)
        .unwrap();
    assert!(prepared.selection.is_none());
    assert!(prepared.creation_folder.is_some());
    conversation
        .approve(&prepared.id, &project.workspace, &project.private, &history)
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Delta { .. }
    ));
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done {
            staged: Some(Staged::Create { id, text, .. }),
            ..
        } => {
            assert!(!text.contains(PASSAGE));
            conversation.cancel(&id, &history).unwrap();
        }
        _ => panic!("expected a creation preview"),
    }
    assert!(!project.root().join("notes.md").exists());

    let mut closed = project.request(&[]);
    closed.selection = Some(Selection {
        path: "root-0/brief.md".into(),
        base: None,
        from: None,
        to: None,
    });
    closed.mentions.clear();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, closed)
        .unwrap();
    let captured = prepared.selection.unwrap();
    assert_eq!(
        captured.text,
        BRIEF[front_matter_range(BRIEF).unwrap().end..]
    );
    assert_eq!(
        captured.base,
        project
            .workspace
            .route("root-0/brief.md")
            .unwrap()
            .1
            .read("brief.md")
            .unwrap()
            .revision
    );
    fs::write(&brief, "A newer saved draft.\n").unwrap();
    assert!(
        conversation
            .approve(&prepared.id, &project.workspace, &project.private, &history)
            .is_err()
    );
    assert_eq!(fs::read(&brief).unwrap(), b"A newer saved draft.\n");
}

#[test]
fn edit_approval_rejects_the_other_candidate_and_an_unbound_range() {
    let project = Project::new();
    let history = project.history();
    let brief = project.root().join("brief.md");
    let saved = fs::read(&brief).unwrap();
    let mut conversation = Conversation::default();

    let mut ranged = project.request(&[]);
    ranged.selection.as_mut().unwrap().base = None;
    assert!(
        conversation
            .prepare(&project.workspace, &project.private, ranged)
            .is_err()
    );
    let mut stale = project.request(&[]);
    stale.selection.as_mut().unwrap().base = Some("stale-revision".into());
    assert!(
        conversation
            .prepare(&project.workspace, &project.private, stale)
            .is_err()
    );
    let mut both = project.request(&[]);
    both.folder = Some("root-0".into());
    assert!(
        conversation
            .prepare(&project.workspace, &project.private, both)
            .is_err()
    );
    assert_eq!(fs::read(&brief).unwrap(), saved);

    struct Crossed;
    impl Adapter for Crossed {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            if context.selection.is_some() {
                assert!(context.creation_folder.is_none());
                return Box::new(std::iter::once(Event::Create(creation::Candidate {
                    path: "notes.md".into(),
                    text: "unapproved\n".into(),
                })));
            }
            assert!(context.creation_folder.is_some());
            assert!(context.selection.is_none());
            Box::new(std::iter::once(Event::Candidate(SourceEdit {
                from: 0,
                to: 1,
                expected: "x".into(),
                replacement: "y".into(),
            })))
        }
    }

    let mut closed = project.request(&[]);
    closed.selection = Some(Selection {
        path: "root-0/brief.md".into(),
        base: None,
        from: None,
        to: None,
    });
    closed.folder = None;
    let prepared = conversation
        .prepare(&project.workspace, &project.private, closed)
        .unwrap();
    assert!(prepared.creation_folder.is_none());
    assert!(prepared.selection.is_some());
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Crossed,
        )
        .unwrap();
    match project.poll(&mut conversation, &prepared.id) {
        Update::Failed { error, .. } => {
            assert!(error.contains("existing-file"));
        }
        _ => panic!("expected the creation candidate to be rejected"),
    }
    assert!(!project.root().join("notes.md").exists());
    assert_eq!(fs::read(&brief).unwrap(), saved);

    let mut creating = project.request(&[]);
    creating.selection = None;
    creating.folder = Some("root-0".into());
    creating.prompt = "Describe a new note.".into();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, creating)
        .unwrap();
    assert!(prepared.selection.is_none());
    assert!(prepared.creation_folder.is_some());
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Crossed,
        )
        .unwrap();
    match project.poll(&mut conversation, &prepared.id) {
        Update::Failed { error, .. } => {
            assert!(error.contains("approved document"));
        }
        _ => panic!("expected the edit candidate to be rejected"),
    }
    assert!(!project.root().join("notes.md").exists());
    assert_eq!(fs::read(&brief).unwrap(), saved);
}

#[test]
fn research_grant_is_named_at_approval_and_denial_leaves_disk_unchanged() {
    let project = Project::new();
    let history = project.history();
    let brief = project.root().join("brief.md");
    let saved = fs::read(&brief).unwrap();
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    request.selection = None;
    request.prompt = "Where is the pilot date?".into();
    request.research = Some(ResearchChoice {
        scope: "folder".into(),
        folder: Some("root-0/refs".into()),
        find_target: false,
    });
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    let summary = prepared.research.unwrap().summary;
    assert!(summary.contains("refs"));
    assert!(summary.contains("offline test provider"));
    assert!(!summary.contains(project.root().to_string_lossy().as_ref()));
    conversation.cancel(&prepared.id, &history).unwrap();
    assert!(conversation.grant.is_none());
    assert_eq!(fs::read(&brief).unwrap(), saved);
    conversation
        .prepare(&project.workspace, &project.private, {
            let mut again = project.request(&[]);
            again.mode = Mode::Ask;
            again.selection = None;
            again.research = Some(ResearchChoice {
                scope: "workspace".into(),
                folder: None,
                find_target: false,
            });
            again
        })
        .unwrap();
    conversation.clear_turn();
    assert!(conversation.grant.is_none());
}

struct DiscoveredEdit;

impl Adapter for DiscoveredEdit {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let grant = context.research.clone().expect("grant");
        let stop = std::sync::atomic::AtomicBool::new(false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let frame = |call: &str, tool: &str, arguments: serde_json::Value| {
            serde_json::json!({
                "id": call,
                "method": "item/tool/call",
                "params": {
                    "threadId": "thread-1",
                    "turnId": "turn-1",
                    "callId": call,
                    "tool": tool,
                    "arguments": arguments,
                }
            })
        };
        assert!(
            codex::research_call(
                &grant,
                None,
                None,
                &frame(
                    "early",
                    "search_text",
                    serde_json::json!({"query": "SEE-BETA"})
                ),
                &stop,
                deadline,
            )
            .is_err()
        );
        let lead = codex::research_call(
            &grant,
            Some("thread-1"),
            Some("turn-1"),
            &frame(
                "lead",
                "search_text",
                serde_json::json!({"query": "SEE-BETA"}),
            ),
            &stop,
            deadline,
        )
        .unwrap();
        let lead_text = lead["result"]["contentItems"][0]["text"].as_str().unwrap();
        assert!(lead_text.contains("root-0/notes/alpha.md"));
        let body = codex::research_call(
            &grant,
            Some("thread-1"),
            Some("turn-1"),
            &frame(
                "body",
                "read_excerpt",
                serde_json::json!({"path": "root-0/notes/beta.md", "start_line": 1, "end_line": 400}),
            ),
            &stop,
            deadline,
        )
        .unwrap();
        let body_text = body["result"]["contentItems"][0]["text"].as_str().unwrap();
        let capture_id = body_text.rsplit("capture_id=").next().unwrap().to_owned();
        let capture = grant.lock().unwrap().capture.clone().unwrap();
        assert!(
            codex::candidate_event(
                Mode::Edit,
                None,
                Some("other\n".into()),
                None,
                Some(capture.clone()),
                Some("other-id".into()),
            )
            .is_err()
        );
        assert!(
            codex::candidate_event(
                Mode::Edit,
                None,
                None,
                Some(creation::Candidate {
                    path: "notes/new.md".into(),
                    text: "no\n".into(),
                }),
                Some(capture.clone()),
                Some(capture_id.clone()),
            )
            .is_err()
        );
        let event = codex::candidate_event(
            Mode::Edit,
            None,
            Some("Beta confirms the revised date.\n".into()),
            None,
            Some(capture),
            Some(capture_id),
        )
        .unwrap();
        Box::new(
            [
                Event::Text("The date is in root-0/notes/beta.md:1-1.".into()),
                event,
            ]
            .into_iter(),
        )
    }
}

#[test]
fn discovered_edit_follows_the_lead_and_writes_only_after_acceptance() {
    let project = Project::new();
    fs::create_dir(project.root().join("notes")).unwrap();
    let alpha = project.root().join("notes/alpha.md");
    let beta = project.root().join("notes/beta.md");
    fs::write(&alpha, "The lead says SEE-BETA.\n").unwrap();
    let original = "\u{feff}---\nowner: metadata\n---\nBeta confirms the pilot date.\n";
    fs::write(&beta, original).unwrap();
    let history = project.history();
    let mut conversation = Conversation::default();
    let mut ask = project.request(&[]);
    ask.mode = Mode::Ask;
    ask.selection = None;
    ask.research = Some(ResearchChoice {
        scope: "folder".into(),
        folder: Some("root-0/notes".into()),
        find_target: true,
    });
    assert!(
        conversation
            .prepare(&project.workspace, &project.private, ask)
            .is_err()
    );
    let mut request = project.request(&[]);
    request.mode = Mode::Edit;
    request.selection = None;
    request.folder = None;
    request.prompt = "Revise the date named by the lead.".into();
    request.research = Some(ResearchChoice {
        scope: "folder".into(),
        folder: Some("root-0/notes".into()),
        find_target: true,
    });
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    assert!(prepared.research.unwrap().find_target);
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &DiscoveredEdit,
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Delta { .. }
    ));
    let Update::Done { message, staged } = project.poll(&mut conversation, &prepared.id) else {
        panic!("expected a staged edit");
    };
    assert!(conversation.grant.is_none());
    assert!(
        message
            .sources
            .iter()
            .any(|source| source.path.ends_with("alpha.md"))
    );
    assert!(
        message
            .sources
            .iter()
            .any(|source| source.path.ends_with("beta.md"))
    );
    assert!(!message.answer.contains("SEE-BETA"));
    let Staged::Edit { path, proposal, .. } = staged.unwrap() else {
        panic!("expected an edit proposal");
    };
    fs::write(&beta, "changed underneath\n").unwrap();
    let (_, root, _) = project.workspace.route(&path).unwrap();
    assert!(matches!(
        root.accept_proposal(&proposal, &["document".into()])
            .unwrap(),
        Acceptance::Conflict { .. }
    ));
    assert_eq!(fs::read_to_string(&beta).unwrap(), "changed underneath\n");
    fs::remove_file(&beta).unwrap();
    assert!(
        root.accept_proposal(&proposal, &["document".into()])
            .is_err()
    );
    assert!(!beta.exists());
    fs::write(&beta, original).unwrap();
    let mut again = Conversation::default();
    let mut request = project.request(&[]);
    request.mode = Mode::Edit;
    request.selection = None;
    request.prompt = "Revise the date named by the lead.".into();
    request.research = Some(ResearchChoice {
        scope: "folder".into(),
        folder: Some("root-0/notes".into()),
        find_target: true,
    });
    let prepared = again
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    again
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &DiscoveredEdit,
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut again, &prepared.id),
        Update::Delta { .. }
    ));
    let Update::Done { staged, .. } = project.poll(&mut again, &prepared.id) else {
        panic!("expected a second staged edit");
    };
    let Staged::Edit { path, proposal, .. } = staged.unwrap() else {
        panic!("expected an edit proposal");
    };
    let (_, root, _) = project.workspace.route(&path).unwrap();
    root.accept_proposal(&proposal, &["document".into()])
        .unwrap();
    assert_eq!(
        fs::read_to_string(&beta).unwrap(),
        "\u{feff}---\nowner: metadata\n---\nBeta confirms the revised date.\n"
    );
    assert_eq!(
        fs::read_to_string(&alpha).unwrap(),
        "The lead says SEE-BETA.\n"
    );
}

struct Listed(Vec<Event>);

impl Adapter for Listed {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let _ = context;
        Box::new(
            self.0
                .clone()
                .into_iter()
                .chain(std::iter::repeat(Event::Pending)),
        )
    }
}

impl Clone for Event {
    fn clone(&self) -> Self {
        match self {
            Event::Pending => Event::Pending,
            Event::Complete => Event::Complete,
            Event::Text(text) => Event::Text(text.clone()),
            Event::Answer(text) => Event::Answer(text.clone()),
            Event::Candidate(edit) => Event::Candidate(SourceEdit {
                from: edit.from,
                to: edit.to,
                expected: edit.expected.clone(),
                replacement: edit.replacement.clone(),
            }),
            Event::Bound(handle) => Event::Bound(handle.clone()),
            Event::Create(_) | Event::Group(_) | Event::Failed(_) => Event::Pending,
        }
    }
}

#[test]
fn streamed_preview_is_replaced_by_one_final_answer_and_cancel_drops_the_rest() {
    let project = Project::new();
    let history = project.history();
    let saved = fs::read(project.root().join("brief.md")).unwrap();
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    request.selection = None;
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Listed(vec![
                Event::Text("Partial summary".into()),
                Event::Pending,
                Event::Answer(EDIT_MODE_GUIDANCE.into()),
                Event::Complete,
            ]),
        )
        .unwrap();
    match project.poll(&mut conversation, &prepared.id) {
        Update::Delta { text } => assert_eq!(text, "Partial summary"),
        _ => panic!("expected the preview before completion"),
    }
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done { message, staged } => {
            assert!(staged.is_none());
            assert_eq!(message.answer, EDIT_MODE_GUIDANCE);
            assert!(!message.answer.contains("Partial summary"));
            assert!(matches!(message.outcome, Outcome::Complete));
        }
        _ => panic!("expected the guidance to replace the preview"),
    }

    let prepared = project.prepare(&mut conversation, &[]);
    let selection = prepared.selection.as_ref().unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Listed(vec![
                Event::Text("Visible summary".into()),
                Event::Pending,
                Event::Answer("Visible summary".into()),
                Event::Candidate(SourceEdit {
                    from: selection.from,
                    to: selection.to,
                    expected: selection.text.clone(),
                    replacement: "STAGED-ONLY".into(),
                }),
            ]),
        )
        .unwrap();
    match project.poll(&mut conversation, &prepared.id) {
        Update::Delta { text } => assert!(!text.contains("STAGED-ONLY")),
        _ => panic!("expected a summary preview"),
    }
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done {
            message,
            staged: Some(Staged::Edit { proposal, .. }),
        } => {
            assert_eq!(message.answer, "Visible summary");
            assert_eq!(proposal.hunks[0].edit.replacement, "STAGED-ONLY");
            assert!(!message.answer.contains("STAGED-ONLY"));
        }
        _ => panic!("expected a staged edit from the final reply"),
    }
    assert_eq!(fs::read(project.root().join("brief.md")).unwrap(), saved);

    for early in [true, false] {
        let prepared = project.prepare(&mut conversation, &[]);
        let events = if early {
            vec![
                Event::Pending,
                Event::Text("late output".into()),
                Event::Complete,
            ]
        } else {
            vec![
                Event::Text("seen".into()),
                Event::Pending,
                Event::Text("late output".into()),
                Event::Candidate(SourceEdit {
                    from: 0,
                    to: 1,
                    expected: "x".into(),
                    replacement: "STAGED-ONLY".into(),
                }),
            ]
        };
        conversation
            .approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                &history,
                &Listed(events),
            )
            .unwrap();
        let first = project.poll(&mut conversation, &prepared.id);
        if early {
            assert!(matches!(first, Update::Waiting));
        } else {
            assert!(matches!(first, Update::Delta { text } if text == "seen"));
        }
        let cancelled = conversation
            .cancel(&prepared.id, &history)
            .unwrap()
            .unwrap();
        assert!(matches!(cancelled.outcome, Outcome::Cancelled));
        assert!(!cancelled.answer.contains("late output"));
        assert!(matches!(
            project.poll(&mut conversation, &prepared.id),
            Update::Revoked
        ));
        assert_eq!(fs::read(project.root().join("brief.md")).unwrap(), saved);
        let stored = history.load().unwrap();
        let saved_turn = stored
            .iter()
            .find(|message| message.id == prepared.id)
            .unwrap();
        assert!(matches!(saved_turn.outcome, Outcome::Cancelled));
        assert!(!saved_turn.answer.contains("late output"));
    }
}

#[test]
fn separate_chats_replay_only_their_approved_transcript() {
    use crate::workspace::context::history::ChatAction;

    let project = Project::new();
    let a = project.history();
    let second = a.change(None, ChatAction::New).unwrap().active.unwrap();
    let b = project.history().for_chat(second);
    let mut conversations = [Conversation::default(), Conversation::default()];

    for ((history, fact), conversation) in [
        (&a, "The project is called Alder."),
        (&b, "The project is called Birch."),
    ]
    .into_iter()
    .zip(&mut conversations)
    {
        let mut request = project.request(&[]);
        request.mode = Mode::Ask;
        let selection = request.selection.take().unwrap();
        request.prompt = fact.into();
        if fact.contains("Alder") {
            request.inline.push(InlineAttachment::Selection {
                at: fact.len(),
                path: selection.path,
                base: selection.base.unwrap(),
                from: selection.from.unwrap(),
                to: selection.to.unwrap(),
            });
        }
        let prepared = conversation
            .prepare_in_chat(&project.workspace, &project.private, request, history)
            .unwrap();
        assert!(prepared.followup.is_empty());
        conversation
            .approve(&prepared.id, &project.workspace, &project.private, history)
            .unwrap();
        loop {
            let update = conversation
                .poll(&prepared.id, &project.workspace, &project.private, history)
                .unwrap();
            if matches!(update, Update::Done { .. }) {
                break;
            }
            assert!(matches!(update, Update::Delta { .. } | Update::Waiting));
        }
    }

    for ((history, expected, other), conversation) in
        [(&a, "Alder", "Birch"), (&b, "Birch", "Alder")]
            .into_iter()
            .zip(&mut conversations)
    {
        let mut request = project.request(&[]);
        request.mode = Mode::Ask;
        request.selection = None;
        request.prompt = "What did I say in my previous message?".into();
        let prepared = conversation
            .prepare_in_chat(&project.workspace, &project.private, request, history)
            .unwrap();
        assert!(prepared.files.is_empty() && prepared.selection.is_none());
        assert_eq!(prepared.followup.len(), 1);
        assert!(prepared.followup[0].prompt.contains(expected));
        assert!(!prepared.followup[0].prompt.contains(other));
        assert!(!prepared.followup[0].prompt.contains(PASSAGE));
        assert!(
            !serde_json::to_string(&history.load().unwrap())
                .unwrap()
                .contains(PASSAGE)
        );
        conversation
            .approve(&prepared.id, &project.workspace, &project.private, history)
            .unwrap();
        loop {
            match conversation
                .poll(&prepared.id, &project.workspace, &project.private, history)
                .unwrap()
            {
                Update::Done {
                    message,
                    staged: None,
                } => {
                    assert!(message.answer.contains(expected));
                    assert!(!message.answer.contains(other));
                    break;
                }
                Update::Delta { .. } | Update::Waiting => {}
                _ => panic!("the follow-up should finish as an answer"),
            }
        }
    }

    let workspace_two = ActiveWorkspace::open(
        SavedWorkspace {
            id: 2,
            roots: vec![project.root().into()],
            custom_name: None,
            retired_root_ids: Default::default(),
        },
        &project.temp.join("recovery"),
    );
    let other = HistoryStore::new(&project.temp.join("chat"), &workspace_two).unwrap();
    assert!(other.followup().unwrap().1.is_empty());
    assert_eq!(
        a.change(Some(second), ChatAction::Close).unwrap().active,
        Some(1)
    );
    assert_eq!(project.history().list().unwrap().active, Some(1));
    assert_eq!(
        a.change(Some(second), ChatAction::Open).unwrap().active,
        Some(second)
    );
    assert_eq!(b.load().unwrap().len(), 2);

    let mut late = b.load().unwrap().pop().unwrap();
    late.answer = "Late output".into();
    a.change(Some(second), ChatAction::Delete).unwrap();
    assert!(b.finish(&late).is_err());
    assert!(b.append(late, None).is_err());
    let new_id = a.change(None, ChatAction::New).unwrap().active.unwrap();
    assert_ne!(new_id, second);
    assert_eq!(a.load().unwrap().len(), 2);
    assert!(
        !fs::read_to_string(project.temp.join("chat/1.json"))
            .unwrap()
            .contains("Birch")
    );
}

#[test]
fn legacy_history_migrates_but_is_excluded_from_followups() {
    let project = Project::new();
    let history = project.history();
    history.list().unwrap();
    let path = project.temp.join("chat/1.json");
    fs::write(&path, r#"[{"id":"old","prompt":"Legacy transcript text","answer":"Legacy answer","references":1,"outcome":"complete"}]"#).unwrap();
    crate::platform::test_private(&path);
    let list = history.list().unwrap();
    assert_eq!(list.active, Some(1));
    assert_eq!(list.chats.len(), 1);
    assert_eq!(history.load().unwrap()[0].answer, "Legacy answer");
    assert!(history.followup().unwrap().1.is_empty());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap()["version"],
        1
    );
}

#[test]
fn clearing_history_revokes_prepared_followup_approval() {
    let project = Project::new();
    let history = project.history();
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    request.selection = None;
    let prepared = conversation
        .prepare_in_chat(&project.workspace, &project.private, request, &history)
        .unwrap();
    history.clear().unwrap();
    assert!(
        conversation
            .approve(&prepared.id, &project.workspace, &project.private, &history)
            .is_err()
    );
    assert!(history.load().unwrap().is_empty());
}

struct NativeScript(Vec<Event>);

struct ScriptStream {
    events: std::vec::IntoIter<Event>,
    turn: Option<native::Turn>,
    bound: Option<String>,
}

impl Iterator for ScriptStream {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        if let Some(event) = self.events.next() {
            if let Event::Bound(handle) = &event {
                self.bound = Some(handle.clone());
            }
            return Some(event);
        }
        Some(Event::Pending)
    }
}

impl Drop for ScriptStream {
    fn drop(&mut self) {
        if let Some(turn) = self.turn.take() {
            let _ = native::release(&turn, self.bound.as_deref());
        }
    }
}

impl Adapter for NativeScript {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert!(context.native.is_some());
        assert!(context.mode == Mode::Ask);
        Box::new(ScriptStream {
            events: self.0.clone().into_iter(),
            turn: context.native.clone(),
            bound: None,
        })
    }
}

fn native_request(prompt: &str) -> Request {
    Request {
        provider: Provider::Codex,
        prompt: prompt.into(),
        selection: None,
        folder: None,
        mode: Mode::Ask,
        settings: codex::Settings::default(),
        mentions: Vec::new(),
        inline: Vec::new(),
        research: None,
    }
}

#[test]
fn native_ask_streams_and_cancel_does_not_complete_or_cross_chats() {
    let harness = native::Harness::provision(true);
    let workspace = harness.open();
    let private = vec![harness.app_data.clone()];
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Remember a synthetic fact."),
            &history,
        )
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &workspace,
            &private,
            &history,
            &NativeScript(vec![
                Event::Bound("thread-one".into()),
                Event::Text("Partial ".into()),
            ]),
        )
        .unwrap();
    assert!(matches!(
        conversation
            .poll(&prepared.id, &workspace, &private, &history)
            .unwrap(),
        Update::Delta { .. }
    ));
    let cancelled = conversation
        .cancel(&prepared.id, &history)
        .unwrap()
        .unwrap();
    assert!(matches!(cancelled.outcome, Outcome::Cancelled));
    assert!(matches!(
        conversation
            .poll(&prepared.id, &workspace, &private, &history)
            .unwrap(),
        Update::Revoked
    ));
    assert_eq!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref(),
        Some("thread-one")
    );

    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Continue the synthetic exercise."),
            &history,
        )
        .unwrap();
    let message = conversation
        .approve_with(
            &prepared.id,
            &workspace,
            &private,
            &history,
            &NativeScript(vec![
                Event::Bound("thread-two".into()),
                Event::Answer("Wrong chat".into()),
                Event::Complete,
            ]),
        )
        .unwrap();
    let update = conversation
        .poll(&message.id, &workspace, &private, &history)
        .unwrap();
    let Update::Failed { error, .. } = update else {
        panic!("a foreign thread must be rejected");
    };
    assert!(error.contains("did not match"), "{error}");
    assert_eq!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref(),
        Some("thread-one")
    );
    assert!(
        native::active_handle(&harness.app_data, &workspace, 2)
            .unwrap()
            .is_none()
    );
}

struct DrainAdapter {
    gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
    saved: std::sync::Arc<std::sync::Mutex<Option<native::Turn>>>,
}

#[test]
fn polling_an_uncertain_native_failure_does_not_release_the_chat() {
    struct UncertainAdapter;
    impl Adapter for UncertainAdapter {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            assert!(context.native.is_some());
            // The worker could not confirm what happened. It retains the reservation.
            Box::new(std::iter::once(Event::Failed(
                "Provider status unknown.".into(),
            )))
        }
    }

    let harness = native::Harness::provision(true);
    let workspace = harness.open();
    let private = vec![harness.app_data.clone()];
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let mut conversation = Conversation::default();
    let first = conversation
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Start the fixture."),
            &history,
        )
        .unwrap();
    conversation
        .approve_with(&first.id, &workspace, &private, &history, &UncertainAdapter)
        .unwrap();
    assert!(matches!(
        conversation.poll(&first.id, &workspace, &private, &history).unwrap(),
        Update::Failed { error, .. } if error == "Provider status unknown."
    ));
    let next = conversation
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Send another turn."),
            &history,
        )
        .unwrap();
    let result =
        conversation.approve_with(&next.id, &workspace, &private, &history, &UncertainAdapter);
    assert!(matches!(result, Err(error) if error.to_string().contains("interrupted native turn")));
    assert!(
        history
            .load()
            .unwrap()
            .iter()
            .all(|message| message.id != next.id)
    );
}

struct DrainStream {
    events: std::sync::mpsc::Receiver<Event>,
}

impl Iterator for DrainStream {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(std::sync::mpsc::TryRecvError::Empty) => Some(Event::Pending),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        }
    }
}

impl Adapter for DrainAdapter {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let turn = context.native.clone().expect("native turn");
        *self.saved.lock().expect("saved turn") = Some(turn.clone());
        let gate = self.gate.clone();
        let (send, events) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(Event::Bound("thread-drain".into()));
            let _ = send.send(Event::Text("Partial".into()));
            while !gate.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = native::release(&turn, Some("thread-drain"));
            let _ = send.send(Event::Answer("Late answer".into()));
            let _ = send.send(Event::Complete);
        });
        Box::new(DrainStream { events })
    }
}

#[test]
fn cancelled_native_turn_keeps_its_reservation_until_the_worker_drains() {
    let harness = native::Harness::provision(true);
    let workspace = harness.open();
    let private = vec![harness.app_data.clone()];
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saved = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Remember a synthetic fact."),
            &history,
        )
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &workspace,
            &private,
            &history,
            &DrainAdapter {
                gate: gate.clone(),
                saved: saved.clone(),
            },
        )
        .unwrap();
    let mut streamed = false;
    for _ in 0..50 {
        match conversation
            .poll(&prepared.id, &workspace, &private, &history)
            .unwrap()
        {
            Update::Delta { .. } => {
                streamed = true;
                break;
            }
            Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(10)),
            Update::Failed { error, .. } => panic!("{error}"),
            Update::Done { .. } | Update::Revoked => panic!("the draining turn ended early"),
        }
    }
    assert!(streamed);
    let started = std::time::Instant::now();
    let cancelled = conversation
        .cancel(&prepared.id, &history)
        .unwrap()
        .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(250));
    assert!(matches!(cancelled.outcome, Outcome::Cancelled));
    let mut again = Conversation::default();
    let retry = again
        .prepare_in_chat(
            &workspace,
            &private,
            native_request("Send this while the first worker is draining."),
            &history,
        )
        .unwrap();
    let error = match again.approve_with(
        &retry.id,
        &workspace,
        &private,
        &history,
        &NativeScript(vec![Event::Bound("thread-two".into()), Event::Complete]),
    ) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a draining reservation must reject resubmission"),
    };
    assert!(error.contains("interrupted native turn"), "{error}");
    assert!(
        history
            .load()
            .unwrap()
            .iter()
            .all(|message| message.id != retry.id)
    );
    gate.store(true, std::sync::atomic::Ordering::Release);
    let mut resumed = None;
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mut next = Conversation::default();
        let prepared = next
            .prepare_in_chat(
                &workspace,
                &private,
                native_request("Continue after drain."),
                &history,
            )
            .unwrap();
        if next
            .approve_with(
                &prepared.id,
                &workspace,
                &private,
                &history,
                &NativeScript(vec![
                    Event::Bound("thread-drain".into()),
                    Event::Answer("Ready".into()),
                    Event::Complete,
                ]),
            )
            .is_ok()
        {
            loop {
                match next
                    .poll(&prepared.id, &workspace, &private, &history)
                    .unwrap()
                {
                    Update::Waiting | Update::Delta { .. } => {}
                    Update::Done { .. } => break,
                    Update::Failed { error, .. } => panic!("{error}"),
                    Update::Revoked => panic!("revoked"),
                }
            }
            resumed = Some(prepared.id);
            break;
        }
    }
    let resumed = resumed.expect("the reservation clears after worker teardown");
    let stale = saved.lock().expect("saved").clone().expect("first turn");
    native::release(&stale, Some("thread-replaced")).unwrap();
    assert_eq!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref(),
        Some("thread-drain")
    );
    let saved = history.load().unwrap();
    assert!(saved.iter().any(|message| {
        message.id == cancelled.id && matches!(message.outcome, Outcome::Cancelled)
    }));
    assert!(saved.iter().all(|message| message.answer != "Late answer"));
    assert!(
        saved
            .iter()
            .any(|message| message.id == resumed && message.answer == "Ready")
    );
}

#[test]
#[ignore = "requires the pinned Codex binary, bubblewrap, and the simulated fixture transport"]
fn native_session_resumes_after_offish_restarts() {
    if std::env::var_os("OFFISH_NATIVE_SESSION_DRIVER").is_some() {
        std::process::exit(startup_driver().unwrap_or(1));
    }
    codex::check_runtime().expect("pinned Codex binary is unavailable");
    let harness = native::Harness::provision(false);
    let workspace = harness.open();
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    for role in ["start", "follow"] {
        let child = native_child(&harness, role);
        assert!(
            child.status.success(),
            "{role} stderr {}",
            String::from_utf8_lossy(&child.stderr)
        );
    }
    let started: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            harness
                .app_data
                .join("native-session-prototype/report-start.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let thread = started["thread"].as_str().unwrap().to_owned();
    assert_eq!(started["answer"], "Acknowledged.");
    assert!(!started["history_field"].as_bool().unwrap());
    assert!(!started["workspace_sentinel_reached"].as_bool().unwrap());
    for index in 0..4 {
        history
            .append(
                Message {
                    provider: Provider::Codex,
                    id: format!("filler-{index}"),
                    prompt: format!("{} filler {index}", harness.replay_marker),
                    answer: "filler answer".into(),
                    references: 0,
                    shareable: true,
                    outcome: Outcome::Complete,
                    sources: Vec::new(),
                },
                None,
            )
            .unwrap();
    }
    let child = native_child(&harness, "recall");
    assert!(
        child.status.success(),
        "recall stderr {}",
        String::from_utf8_lossy(&child.stderr)
    );
    let recall: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            harness
                .app_data
                .join("native-session-prototype/report-recall.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(recall["thread"], thread);
    assert_eq!(
        recall["answer"],
        format!("The approved term is {}.", harness.canary)
    );
    assert!(recall["canary_reached"].as_bool().unwrap());
    assert!(!recall["replay_marker_reached"].as_bool().unwrap());
    assert!(!recall["history_field"].as_bool().unwrap());
    assert!(!recall["workspace_sentinel_reached"].as_bool().unwrap());
    let child = native_child(&harness, "other");
    assert!(
        child.status.success(),
        "other stderr {}",
        String::from_utf8_lossy(&child.stderr)
    );
    let other: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(
            harness
                .app_data
                .join("native-session-prototype/report-other.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_ne!(other["thread"], thread);
    assert!(!other["canary_reached"].as_bool().unwrap());
    assert!(!other["replay_marker_reached"].as_bool().unwrap());
    assert!(!other["workspace_sentinel_reached"].as_bool().unwrap());
    let stored = fs::read_to_string(
        harness
            .app_data
            .join("native-session-prototype/bindings.json"),
    )
    .unwrap();
    assert!(!stored.contains("synthetic"));
    assert!(!stored.contains(&harness.canary));
    assert!(!stored.contains(&harness.sentinel));
}

#[test]
#[ignore = "requires the pinned Codex binary, bubblewrap, and the simulated fixture transport"]
fn native_editing_keeps_review_decisions_across_restarts() {
    let harness = native::Harness::provision(false);
    harness.enable_editing();
    let document = harness.workspace.join("draft.md");
    let initial = fs::read(&document).unwrap();
    let report = |role: &str| -> serde_json::Value {
        let child = native_child(&harness, role);
        assert!(
            child.status.success(),
            "{role}: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        let path = harness
            .app_data
            .join("native-session-prototype")
            .join(format!("report-{role}.json"));
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let started = report("start");
    let rejected = report("edit-reject");
    assert_eq!(fs::read(&document).unwrap(), initial);
    assert_eq!(rejected["thread"], started["thread"]);
    let maintenance = native_child(&harness, "edit-compact");
    assert!(
        maintenance.status.success(),
        "{}",
        String::from_utf8_lossy(&maintenance.stderr)
    );
    let accepted = report("edit-accept");
    assert_eq!(accepted["thread"], rejected["thread"]);
    assert_eq!(
        accepted["working_state"]["proposals"][0]["state"],
        "rejected"
    );
    assert_eq!(accepted["working_state"]["events"][0]["state"], "rejected");
    assert_ne!(fs::read(&document).unwrap(), initial);
    let applied = report("edit-read");
    assert_eq!(
        applied["working_state"]["proposals"][0]["state"],
        "accepted"
    );
    assert_eq!(applied["working_state"]["events"][0]["state"], "accepted");
    let workspace = harness.open();
    let (_, root, relative) = workspace.route("root-0/draft.md").unwrap();
    let checkpoint = root.review_history(relative).unwrap().checkpoints[0].id;
    root.delete_checkpoint(relative, checkpoint).unwrap();
    fs::write(&document, "A synthetic external change.\n").unwrap();
    let changed = report("edit-read");
    assert_ne!(
        changed["working_state"]["revision"],
        applied["working_state"]["revision"]
    );
    assert_eq!(
        changed["working_state"]["proposals"][0]["state"],
        "accepted"
    );
    assert_eq!(changed["working_state"]["events"], serde_json::json!([]));
    let revoke = native_child(&harness, "edit-revoke");
    assert!(
        revoke.status.success(),
        "{}",
        String::from_utf8_lossy(&revoke.stderr)
    );
    let blocked = native_child(&harness, "edit-read");
    assert!(!blocked.status.success());
    let ephemeral = report("edit-ephemeral");
    assert_eq!(ephemeral["working_state"]["retained"], false);
    assert!(ephemeral["thread"].is_null());
    assert!(!ephemeral["canary_reached"].as_bool().unwrap());
}

fn native_child(harness: &native::Harness, role: &str) -> std::process::Output {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "agent::tests::native_session_resumes_after_offish_restarts",
            "--nocapture",
        ])
        .env("OFFISH_NATIVE_SESSION_DRIVER", role)
        .env("OFFISH_NATIVE_SESSION_FIXTURE", "1")
        .env("OFFISH_NATIVE_SESSION_PROFILE", &harness.app_data)
        .output()
        .unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_sessions_stay_with_one_chat_through_restart_clear_and_delete() {
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!("offish-cursor-chats-{}", std::process::id()));
    let script = root.join("fake-cursor");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        &script,
        r#"#!/usr/bin/python3
import fcntl, json, sys, time
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
lock = open("owner", "a")
try:
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    open("overlap", "w").write("yes")
prompt = sys.stdin.read()
if "HOLD" in prompt:
    time.sleep(30)
summary = "resumed" if "--resume" in sys.argv else "fresh"
body = json.dumps({"summary": summary, "requires_edit": False})
print(json.dumps({"type": "result", "session_id": "sess-chat", "result": body}))
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                std::env::remove_var("OFFISH_CURSOR_BINARY");
                std::env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
            }
        }
    }
    let _restore = Restore;
    unsafe {
        std::env::set_var("OFFISH_CURSOR_BINARY", &script);
        std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
    }
    let project = Project::new();
    let history = project.history();
    history
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap();
    let store = cursor::auth::AccountStore::new(root.join("accounts"));
    let ask = |prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = Mode::Ask;
        request.selection = None;
        request.prompt = prompt.into();
        request
    };
    let finish = |conversation: &mut Conversation, id: &str, history: &HistoryStore| {
        for _ in 0..400 {
            match conversation
                .poll(id, &project.workspace, &project.private, history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Update::Done { message, .. } => return message,
                Update::Failed { error, .. } => panic!("{error}"),
                Update::Revoked => panic!("revoked"),
            }
        }
        panic!("cursor turn timed out");
    };
    let mut first = Conversation::default();
    let chat1 = history.clone().for_chat(1);
    let prepared = first
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Remember APPLE."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = first
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut first, &message.id, &chat1).answer, "fresh");
    let mut second = Conversation::default();
    let chat2 = history.clone().for_chat(2);
    let prepared = second
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Remember ORANGE."),
            &chat2,
            Some(&store),
        )
        .unwrap();
    let message = second
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat2,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut second, &message.id, &chat2).answer, "fresh");
    let mut restarted = Conversation::default();
    let prepared = restarted
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Again."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = restarted
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(
        finish(&mut restarted, &message.id, &chat1).answer,
        "resumed"
    );
    let place = cursor::Place {
        root: chat2.directory().to_owned(),
        workspace: project.workspace.record.id,
        chat: 2,
        generation: chat2.generation().unwrap(),
    };
    let drain = second.begin_cursor_drain(place).unwrap();
    drain.finish().unwrap();
    chat2.clear().unwrap();
    let mut cleared = Conversation::default();
    let prepared = cleared
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("After clear."),
            &chat2,
            Some(&store),
        )
        .unwrap();
    let message = cleared
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat2,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut cleared, &message.id, &chat2).answer, "fresh");
    let prepared = restarted
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Chat one still continues."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = restarted
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(
        finish(&mut restarted, &message.id, &chat1).answer,
        "resumed"
    );
    let mut held = Conversation::default();
    let prepared = held
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("HOLD this turn."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = held
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    held.cancel(&message.id, &chat1).unwrap();
    let mut other = Conversation::default();
    let prepared = other
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("After cancel."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = other
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut other, &message.id, &chat1).answer, "resumed");
    let mut running = Conversation::default();
    let prepared = running
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("HOLD this turn."),
            &chat2,
            Some(&store),
        )
        .unwrap();
    let _message = running
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat2,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let place = cursor::Place {
        root: chat2.directory().to_owned(),
        workspace: project.workspace.record.id,
        chat: 2,
        generation: chat2.generation().unwrap(),
    };
    let drain = running.begin_cursor_drain(place.clone()).unwrap();
    drain.finish().unwrap();
    chat2
        .change(
            Some(2),
            crate::workspace::context::history::ChatAction::Delete,
        )
        .unwrap();
    assert!(cursor::retired(&place));
    assert!(
        !chat2
            .directory()
            .join(format!(
                "cursor-bindings/{}/2/{}",
                project.workspace.record.id, place.generation
            ))
            .exists()
    );
    let prepared = restarted
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Chat one continues after chat two was cleared."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = restarted
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(
        finish(&mut restarted, &message.id, &chat1).answer,
        "resumed"
    );
    fn overlap(path: &std::path::Path) -> bool {
        let Ok(entries) = fs::read_dir(path) else {
            return false;
        };
        for entry in entries.flatten() {
            if entry.file_name() == "overlap" {
                return true;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && overlap(&entry.path()) {
                return true;
            }
        }
        false
    }
    assert!(!overlap(&chat1.directory()));
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_retirement_waits_for_cancel_and_an_independent_owner() {
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!("offish-cursor-retire-{}", std::process::id()));
    let script = root.join("fake-cursor");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        &script,
        r#"#!/usr/bin/python3
import json, sys, time
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
prompt = sys.stdin.read()
if "HOLD" in prompt:
    time.sleep(30)
summary = "resumed" if "--resume" in sys.argv else "fresh"
body = json.dumps({"summary": summary, "requires_edit": False})
print(json.dumps({"type":"result","session_id":"sess-retire","result": body}))
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                std::env::remove_var("OFFISH_CURSOR_BINARY");
                std::env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
            }
        }
    }
    let _restore = Restore;
    unsafe {
        std::env::set_var("OFFISH_CURSOR_BINARY", &script);
        std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
    }
    let project = Project::new();
    let history = project.history();
    history
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap();
    let store = cursor::auth::AccountStore::new(root.join("accounts"));
    let ask = |prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = Mode::Ask;
        request.selection = None;
        request.prompt = prompt.into();
        request
    };
    let finish = |conversation: &mut Conversation, id: &str, history: &HistoryStore| {
        for _ in 0..400 {
            match conversation
                .poll(id, &project.workspace, &project.private, history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Update::Done { message, .. } => return message,
                Update::Failed { error, .. } => panic!("{error}"),
                Update::Revoked => panic!("revoked"),
            }
        }
        panic!("cursor turn timed out");
    };
    let place_for = |history: &HistoryStore| cursor::Place {
        root: history.directory().to_owned(),
        workspace: project.workspace.record.id,
        chat: history.chat_id(),
        generation: history.generation().unwrap(),
    };
    let generation_dir = |place: &cursor::Place| {
        place.root.join(format!(
            "cursor-bindings/{}/{}/{}",
            place.workspace, place.chat, place.generation
        ))
    };
    let mut first = Conversation::default();
    let chat1 = history.clone().for_chat(1);
    let prepared = first
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Remember."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = first
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut first, &message.id, &chat1).answer, "fresh");
    let mut second = Conversation::default();
    let chat2 = history.clone().for_chat(2);
    let prepared = second
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Other chat."),
            &chat2,
            Some(&store),
        )
        .unwrap();
    let message = second
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat2,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut second, &message.id, &chat2).answer, "fresh");
    let mut held = Conversation::default();
    let prepared = held
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("HOLD this turn."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = held
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    held.cancel(&message.id, &chat1).unwrap();
    let place = place_for(&chat1);
    let started = std::time::Instant::now();
    let drain = held.begin_cursor_drain(place.clone()).unwrap();
    drain.finish().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(8));
    assert!(!generation_dir(&place).exists());
    chat1.clear().unwrap();
    let mut owner = Conversation::default();
    let prepared = owner
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("HOLD this turn."),
            &chat2,
            Some(&store),
        )
        .unwrap();
    let _message = owner
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat2,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    let independent = place_for(&chat2);
    let retiring = independent.clone();
    let retired = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut other = Conversation::default();
        let drain = other.begin_cursor_drain(retiring).unwrap();
        drain.finish().unwrap();
    });
    let mut continued = Conversation::default();
    let prepared = continued
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask("Chat one continues."),
            &chat1,
            Some(&store),
        )
        .unwrap();
    let message = continued
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat1,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    assert_eq!(finish(&mut continued, &message.id, &chat1).answer, "fresh");
    retired.join().unwrap();
    assert!(!generation_dir(&independent).exists());
}

#[test]
fn stale_chat_retirement_cannot_clear_or_delete_a_successor() {
    let project = Project::new();
    let stale = project.history();
    let current = project.history();
    let generation = stale.generation().unwrap();

    current.clear_at_generation(generation).unwrap();
    current
        .append(
            Message {
                id: "new-turn".into(),
                prompt: "Keep this turn.".into(),
                answer: "Saved.".into(),
                provider: Provider::Offline,
                references: 0,
                shareable: true,
                outcome: Outcome::Complete,
                sources: Vec::new(),
            },
            Some(generation + 1),
        )
        .unwrap();

    assert!(stale.clear_at_generation(generation).is_err());
    assert!(stale.delete_at_generation(generation).is_err());
    assert_eq!(current.generation().unwrap(), generation + 1);
    let messages = current.load().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, "new-turn");
    assert!(
        current
            .delete_at_generation(generation + 1)
            .unwrap()
            .chats
            .is_empty()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_failed_resume_requires_a_new_history_approval() {
    use std::time::Duration;

    crate::platform::bubblewrap_preflight().unwrap();
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let project = Project::new();
    let script = project.temp.join("fake-cursor");
    fs::write(
        &script,
        r#"#!/usr/bin/python3
import json, sys
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
payload = json.load(sys.stdin)
resume = "--resume" in sys.argv
with open("calls.jsonl", "a") as log:
    print(json.dumps({"resume": resume, "payload": payload}), file=log)
if resume:
    raise SystemExit(2)
reply = json.dumps({"summary": "Saved response.", "requires_edit": False})
print(json.dumps({"type": "result", "session_id": "test-session", "result": reply}))
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                std::env::remove_var("OFFISH_CURSOR_BINARY");
                std::env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
                std::env::remove_var("OFFISH_CURSOR_FIXTURE_SUBJECT");
            }
        }
    }
    let _restore = Restore;
    unsafe {
        std::env::set_var("OFFISH_CURSOR_BINARY", &script);
        std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
    }

    let history = project.history();
    let accounts = cursor::auth::AccountStore::new(project.temp.join("accounts"));
    let mut conversation = Conversation::default();
    let prepare = |conversation: &mut Conversation, prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = Mode::Ask;
        request.prompt = prompt.into();
        request.selection = None;
        conversation
            .prepare_in_chat_with_cursor(
                &project.workspace,
                &project.private,
                request,
                &history,
                Some(&accounts),
            )
            .unwrap()
    };
    let approve = |conversation: &mut Conversation, prepared: &Prepared| {
        conversation.approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            None,
            Some(&accounts),
            None,
        )
    };
    let poll = |conversation: &mut Conversation, message: Message| {
        for _ in 0..250 {
            match conversation
                .poll(&message.id, &project.workspace, &project.private, &history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                terminal => return terminal,
            }
        }
        panic!("fake Cursor turn timed out");
    };

    let first = prepare(&mut conversation, "Old question.");
    assert!(first.cursor_route == Some(cursor::Route::Fresh));
    let message = approve(&mut conversation, &first).unwrap();
    assert!(matches!(
        poll(&mut conversation, message),
        Update::Done { .. }
    ));
    let generation = history
        .directory()
        .join("cursor-bindings")
        .join(project.workspace.record.id.to_string())
        .join(history.chat_id().to_string())
        .join(history.generation().unwrap().to_string());
    let binding = fs::read_dir(generation)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let calls = || {
        fs::read_to_string(binding.join("home/work/calls.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    let outdated = prepare(&mut conversation, "Use your memory.");
    assert!(outdated.cursor_route == Some(cursor::Route::Resume));
    unsafe { std::env::set_var("OFFISH_CURSOR_FIXTURE_SUBJECT", "other-account") };
    assert!(approve(&mut conversation, &outdated).is_err());
    unsafe { std::env::remove_var("OFFISH_CURSOR_FIXTURE_SUBJECT") };
    assert_eq!(calls().len(), 1);

    let resumed = prepare(&mut conversation, "Use your memory.");
    let preview = serde_json::to_value(&resumed).unwrap();
    assert_eq!(preview["cursor_route"], "resume");
    assert!(preview.get("followup").is_none());
    assert!(!preview.to_string().contains("test-session"));
    let message = approve(&mut conversation, &resumed).unwrap();
    assert!(matches!(
        poll(&mut conversation, message),
        Update::Failed { .. }
    ));
    let logged = calls();
    assert_eq!(
        logged.len(),
        2,
        "a failed resume must send just one request"
    );
    assert_eq!(logged[1]["resume"], true);
    assert!(logged[1]["payload"].get("conversation_history").is_none());

    let retry = prepare(&mut conversation, "Use your memory.");
    let preview = serde_json::to_value(&retry).unwrap();
    assert_eq!(preview["cursor_route"], "fresh");
    assert_eq!(preview["followup"][0]["prompt"], "Old question.");
    assert_eq!(calls().len(), 2, "preparing recovery must not send");
    let message = approve(&mut conversation, &retry).unwrap();
    assert!(matches!(
        poll(&mut conversation, message),
        Update::Done { .. }
    ));
    let logged = calls();
    assert_eq!(logged.len(), 3);
    assert_eq!(logged[2]["resume"], false);
    assert_eq!(
        logged[2]["payload"]["conversation_history"],
        preview["followup"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_send_discovers_and_reviews_files_across_roots() {
    use std::{os::unix::fs::PermissionsExt, time::Duration};

    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let mut project = Project::new();
    let second = project.temp.join("second");
    fs::create_dir(&second).unwrap();
    let existing = second.join("agenda.md");
    fs::write(&existing, "# Agenda\n\nOriginal plan.\n").unwrap();
    fs::write(second.join(".offishignore"), "blocked.md\n").unwrap();
    fs::write(second.join("blocked.md"), "agenda.md PRIVATE-CANARY\n").unwrap();
    let mut record = project.workspace.record.clone();
    record.roots.push(second.clone());
    project
        .workspace
        .extend(record, &project.temp.join("recovery"));
    let script = project.temp.join("fake-cursor");
    fs::write(&script, r#"#!/usr/bin/python3
import json, sys, time
if '--version' in sys.argv:
    print('2026.12.04-3564be9')
    raise SystemExit(0)
payload = json.load(sys.stdin)
assert payload['references'] == []
assert payload['document'] is None
notes = payload.get('research_results', [])
assert 'PRIVATE-CANARY' not in str(notes)
request = payload['request']
if request == 'hold':
    time.sleep(30)
if request == 'route':
    result = {'summary': 'resumed' if '--resume' in sys.argv else 'fresh', 'requires_edit': False}
elif request == 'create':
    result = {'summary': 'Draft', 'create': {'path': 'root-1/new.md', 'text': '# New\n'}}
elif request == 'group':
    if len(notes) < 2:
        path = ['root-1/agenda.md', 'root-0/brief.md'][len(notes)]
        result = {'research': {'tool': 'read_excerpt', 'path': path, 'start_line': 1, 'end_line': 1000000}}
    else:
        assert 'capture_id=capture-1' in notes[0]
        assert 'capture_id=capture-2' in notes[1]
        result = {'summary': 'Dependent updates', 'changes': [
            {'capture_id': 'capture-1', 'replacement': '# Group agenda\n'},
            {'capture_id': 'capture-2', 'replacement': '# Group brief\n'},
            {'create': {'path': 'root-1/group.md', 'text': '# Group note\n'}},
        ]}
elif not notes:
    assert payload['workspace_routes'][1]['path'] == 'root-1'
    result = {'research': {'tool': 'search_text', 'query': 'agenda.md'}}
elif len(notes) == 1:
    assert 'root-1/agenda.md' in notes[0]
    result = {'research': {'tool': 'read_excerpt', 'path': 'root-1/agenda.md', 'start_line': 1,
                           'end_line': 1 if request == 'ask' else 1000000}}
elif request == 'ask':
    assert '# Agenda' in notes[1]
    result = {'summary': 'Found the agenda', 'requires_edit': False}
else:
    assert 'capture_id=capture-2' in notes[1]
    result = {'summary': 'Revision', 'replacement': '# Agenda\n\nUpdated plan.\n', 'capture_id': 'capture-2'}
print(json.dumps({'type': 'result', 'session_id': 'workspace-session', 'result': json.dumps(result)}))
"#).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                std::env::remove_var("OFFISH_CURSOR_BINARY");
                std::env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
            }
        }
    }
    let _restore = Restore;
    unsafe {
        std::env::set_var("OFFISH_CURSOR_BINARY", &script);
        std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
    }
    let codex = codex::auth::AccountStore::new(project.temp.join("codex-accounts"));
    let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
    let history = project.history();
    let send = |conversation: &mut Conversation, mode, prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = mode;
        request.selection = None;
        request.prompt = prompt.into();
        conversation
            .send_workspace_turn(
                &project.workspace,
                &project.private,
                request,
                &history,
                &codex,
                &cursor,
            )
            .unwrap()
    };
    let finish = |conversation: &mut Conversation, id: &str| {
        for _ in 0..400 {
            match project.poll(conversation, id) {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Update::Done { message, staged } => return (message, staged),
                Update::Failed { error, .. } => panic!("{error}"),
                Update::Revoked => panic!("revoked"),
            }
        }
        panic!("Cursor turn timed out");
    };
    let mut conversation = Conversation::default();
    let ask = send(&mut conversation, Mode::Ask, "ask");
    let (answer, proposal) = finish(&mut conversation, &ask.id);
    assert_eq!(answer.answer, "Found the agenda");
    assert!(
        answer
            .sources
            .iter()
            .all(|source| source.path == "root-1/agenda.md")
    );
    assert!(proposal.is_none());

    let edit = send(&mut conversation, Mode::Edit, "edit");
    let (_, Some(Staged::Edit { path, proposal, .. })) = finish(&mut conversation, &edit.id) else {
        panic!("expected a framed edit proposal");
    };
    assert_eq!(path, "root-1/agenda.md");
    assert!(
        fs::read_to_string(&existing)
            .unwrap()
            .contains("Original plan")
    );
    let (_, root, _) = project.workspace.route(&path).unwrap();
    fs::write(&existing, "Changed independently.\n").unwrap();
    assert!(matches!(
        root.accept_proposal(&proposal, &["document".into()])
            .unwrap(),
        Acceptance::Conflict { .. }
    ));
    assert_eq!(
        fs::read_to_string(&existing).unwrap(),
        "Changed independently.\n"
    );

    let create = send(&mut conversation, Mode::Edit, "create");
    let (_, Some(Staged::Create { id, path, .. })) = finish(&mut conversation, &create.id) else {
        panic!("expected a framed creation proposal");
    };
    assert_eq!(path, "root-1/new.md");
    assert!(!second.join("new.md").exists());
    assert!(
        conversation
            .resolve_creation(&id, false, &project.workspace, &project.private)
            .unwrap()
            .is_none()
    );
    assert!(!second.join("new.md").exists());

    let run_group = |conversation: &mut Conversation| {
        let pending = send(conversation, Mode::Edit, "group");
        let (_, Some(Staged::Group { group })) = finish(conversation, &pending.id) else {
            panic!("expected a framed changeset proposal");
        };
        assert_eq!(group.files.len(), 3);
        assert!(
            fs::read_to_string(project.root().join("brief.md"))
                .unwrap()
                .contains(PASSAGE)
        );
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "Changed independently.\n"
        );
        assert!(!second.join("group.md").exists());
        group.id
    };
    let recovery = project.temp.join("recovery");
    let rejected = run_group(&mut conversation);
    assert!(
        conversation
            .resolve_changeset(
                &rejected,
                false,
                &project.workspace,
                &project.private,
                &recovery
            )
            .unwrap()
            .is_none()
    );
    let accepted = run_group(&mut conversation);
    assert!(
        conversation
            .resolve_changeset(
                &accepted,
                true,
                &project.workspace,
                &project.private,
                &recovery
            )
            .unwrap()
            .unwrap()
            .can_undo
    );
    assert!(
        fs::read_to_string(project.root().join("brief.md"))
            .unwrap()
            .contains("# Group brief")
    );
    assert_eq!(fs::read_to_string(&existing).unwrap(), "# Group agenda\n");
    assert!(second.join("group.md").exists());

    let held = send(&mut conversation, Mode::Ask, "hold");
    assert!(matches!(
        conversation
            .cancel(&held.id, &history)
            .unwrap()
            .unwrap()
            .outcome,
        Outcome::Cancelled
    ));
    assert!(matches!(
        project.poll(&mut conversation, &held.id),
        Update::Revoked
    ));
}

#[test]
fn workspace_context_resumes_only_in_the_same_chat_provider_account_and_roots() {
    let mut project = Project::new();
    let extra = project.temp.join("extra");
    fs::create_dir(&extra).unwrap();
    let mut record = project.workspace.record.clone();
    record.roots.push(extra);
    project
        .workspace
        .extend(record, &project.temp.join("recovery"));
    let history = project.history();
    let (generation, followup) = history
        .workspace_followup(Provider::Codex, Some("a"))
        .unwrap();
    assert!(followup.is_empty());
    let message = Message {
        id: "turn".into(),
        provider: Provider::Codex,
        prompt: "Topic".into(),
        answer: "Previously visible".into(),
        references: 0,
        shareable: true,
        outcome: Outcome::Complete,
        sources: Vec::new(),
    };
    history.append(message.clone(), Some(generation)).unwrap();
    let restarted = project.history();
    let (same, followup) = restarted
        .workspace_followup(Provider::Codex, Some("a"))
        .unwrap();
    assert_eq!(same, generation);
    assert_eq!(followup[0].answer, "Previously visible");
    let (other_account, followup) = restarted
        .workspace_followup(Provider::Codex, Some("b"))
        .unwrap();
    assert!(other_account > same && followup.is_empty());
    assert_eq!(restarted.load().unwrap()[0].answer, "Previously visible");
    let (other_provider, followup) = restarted
        .workspace_followup(Provider::Cursor, None)
        .unwrap();
    assert!(other_provider > other_account && followup.is_empty());
    let mut trimmed = project.workspace.record.clone();
    trimmed.roots.pop();
    trimmed.retired_root_ids.insert(1);
    project.workspace.remove_root(trimmed, 1);
    let after_removal = project.history();
    let (removed, followup) = after_removal
        .workspace_followup(Provider::Cursor, None)
        .unwrap();
    assert!(removed > other_provider && followup.is_empty());
    assert!(after_removal.append(message, Some(other_provider)).is_err());
    after_removal.clear().unwrap();
    let (cleared, followup) = after_removal
        .workspace_followup(Provider::Cursor, None)
        .unwrap();
    assert!(cleared > removed && followup.is_empty());
    assert!(after_removal.load().unwrap().is_empty());
}
