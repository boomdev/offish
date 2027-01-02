mod document_context;
mod search_pages;
mod sheets;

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
    assert_eq!(prepared.files.len(), 1);
    assert_eq!(prepared.files[0].text, REF);
    assert_eq!(
        prepared.files[0].label.as_deref(),
        Some("pilot/refs/assumptions.md")
    );
    assert_eq!(prepared.inline_revisions.len(), 1);

    struct Verify<'a>(&'a str);
    impl Adapter for Verify<'_> {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            assert_eq!(context.prompt, self.0);
            assert_eq!(context.files.len(), 1);
            assert_eq!(context.files[0].text, REF);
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
                open_documents: Vec::new(),
                active_document: None,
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
            review: Vec::new(),
            provider: Provider::Offline,
            prompt: PROMPT.into(),
            mode: Mode::Edit,
            folder: None,
            settings: crate::agent::provider::Settings::default(),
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
            pdf_correction: None,
            ordinary_workspace: false,
            resolved_route: None,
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
    let Update::Delta { text, .. } = project.poll(&mut conversation, &prepared.id) else {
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
        ..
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
    polled: &'a std::sync::atomic::AtomicUsize,
    malicious: bool,
}

impl Adapter for Instrumented<'_> {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert_eq!(context.prompt, PROMPT);
        let selection = context.selection.unwrap();
        assert_eq!(selection.text, PASSAGE);
        assert_eq!(context.files.len(), 1);
        assert_eq!(context.files[0].text, REF);
        self.polled
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
    let runs = std::sync::atomic::AtomicUsize::new(0);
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
    assert_eq!(runs.load(std::sync::atomic::Ordering::Relaxed), 0);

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
        drop(
            history
                .acquire_turn_lease()
                .expect("an offline turn must release its lease before revoke returns"),
        );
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
        ..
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
        review: Vec::new(),
        provider: Provider::Offline,
        prompt: "What is the schedule?".into(),
        mode: Mode::Ask,
        folder: None,
        settings: crate::agent::provider::Settings::default(),
        selection: None,
        mentions: vec![Mention {
            path: "root-0/brief.md".into(),
            directory: false,
        }],
        research: None,
        pdf_correction: None,
        ordinary_workspace: false,
        resolved_route: None,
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
        Update::Done {
            message, staged, ..
        } => {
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
    let Update::Done {
        message, staged, ..
    } = project.poll(&mut conversation, &prepared.id)
    else {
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
            Event::Title(title) => Event::Title(title.clone()),
            Event::Usage(usage) => Event::Usage(*usage),
            Event::Pending => Event::Pending,
            Event::Complete => Event::Complete,
            Event::Text(text) => Event::Text(text.clone()),
            Event::Preview(text) => Event::Preview(text.clone()),
            Event::Answer(text) => Event::Answer(text.clone()),
            Event::Candidate(edit) => Event::Candidate(SourceEdit {
                from: edit.from,
                to: edit.to,
                expected: edit.expected.clone(),
                replacement: edit.replacement.clone(),
            }),
            Event::Bound(handle) => Event::Bound(handle.clone()),
            Event::Workspace(_) => Event::Pending,
            #[cfg(target_os = "linux")]
            Event::PdfPageImage { .. } => Event::Pending,
            Event::Activity(label) => Event::Activity(label.clone()),
            Event::Create(_) | Event::Group(_) | Event::Failed(_) => Event::Pending,
        }
    }
}

#[test]
fn first_reply_titles_are_local_to_the_chat_and_survive_history_trimming() {
    struct Titled(bool);
    impl Adapter for Titled {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            assert_eq!(context.request_title, self.0);
            let input = codex::provider_input(&context);
            assert_eq!(input.get("title_instructions").is_some(), self.0);
            let question = workspace::Task::new(&context).question;
            assert_eq!(question.get("title_instructions").is_some(), self.0);
            #[cfg(target_os = "linux")]
            {
                let (tx, rx) = std::sync::mpsc::channel();
                let (text, _) = cursor::TurnInput::from_context(&context).exchange(
                    &std::sync::atomic::AtomicBool::new(false),
                    std::time::Instant::now() + std::time::Duration::from_secs(5), &tx,
                    |prompt| {
                        assert_eq!(prompt.contains("chat_title"), self.0);
                        Ok(r#"{"summary":"Done.","requires_edit":false,"chat_title":"Schedule"}"#.into())
                    }).unwrap();
                assert_eq!(text, "Done.");
                assert!(matches!(rx.try_recv(),Ok(Event::Title(title)) if title=="Schedule"));
            }
            Listed(vec![
                Event::Title(
                    if self.0 {
                        "  Autumn  schedule  "
                    } else {
                        "Later topic"
                    }
                    .into(),
                ),
                Event::Answer("Done.".into()),
                Event::Complete,
            ])
            .start(context)
        }
    }
    let project = Project::new();
    let history = project.history();
    let mut conversation = Conversation::default();
    for first in [true, false] {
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
                &Titled(first),
            )
            .unwrap();
        let Update::Done { title, message, .. } = project.poll(&mut conversation, &prepared.id)
        else {
            panic!("expected completion")
        };
        assert_eq!(title.as_deref(), first.then_some("Autumn schedule"));
        assert_eq!(message.answer, "Done.");
    }
    for i in 0..21 {
        history
            .append(owned_message(&format!("later-{i}")), None)
            .unwrap();
    }
    assert_eq!(
        project.history().list().unwrap().chats[0].title,
        "Autumn schedule"
    );
    history.clear().unwrap();
    assert_eq!(project.history().list().unwrap().chats[0].title, "Chat 1");
    assert!(history.append(owned_message("fresh"), None).unwrap());
    assert!(chat_title("  ").is_none());
    assert!(chat_title(&"a".repeat(49)).is_none());
    assert!(chat_title("hidden\u{202e}text").is_none());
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
                Event::Preview("Partial summary".into()),
                Event::Pending,
                Event::Answer(EDIT_MODE_GUIDANCE.into()),
                Event::Complete,
            ]),
        )
        .unwrap();
    match project.poll(&mut conversation, &prepared.id) {
        Update::Delta { text, .. } => assert_eq!(text, "Partial summary"),
        _ => panic!("expected the preview before completion"),
    }
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done {
            message, staged, ..
        } => {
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
                Event::Preview("Visible summary".into()),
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
        Update::Delta { text, .. } => assert!(!text.contains("STAGED-ONLY")),
        _ => panic!("expected a summary preview"),
    }
    match project.poll(&mut conversation, &prepared.id) {
        Update::Done {
            message,
            staged: Some(Staged::Edit { proposal, .. }),
            ..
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
                Event::Preview("late output".into()),
                Event::Complete,
            ]
        } else {
            vec![
                Event::Preview("seen".into()),
                Event::Pending,
                Event::Preview("late output".into()),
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
            assert!(matches!(first, Update::Delta { text, .. } if text == "seen"));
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
        assert!(saved_turn.answer.is_empty());
    }
}

#[test]
fn reordering_only_moves_open_chats_and_preserves_settings_and_active_chat() {
    use crate::workspace::context::history::{ChatAction, ChatSettings};
    let project = Project::new();
    let history = project.history();
    let first = history.chat_id();
    let second = history
        .change(None, ChatAction::New)
        .unwrap()
        .active
        .unwrap();
    let third = history
        .change(None, ChatAction::New)
        .unwrap()
        .active
        .unwrap();
    let settings = ChatSettings {
        mode: "edit".into(),
        ..Default::default()
    };
    history.save_settings(settings.clone()).unwrap();
    assert!(
        history
            .save_settings(ChatSettings {
                model: "unknown".into(),
                ..settings.clone()
            })
            .is_err()
    );
    let list = history
        .change(Some(third), ChatAction::MoveBefore(first))
        .unwrap();
    assert_eq!(list.active, Some(third));
    assert_eq!(
        project
            .history()
            .list()
            .unwrap()
            .chats
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        [third, first, second]
    );
    let list = history
        .change(Some(first), ChatAction::MoveAfter(second))
        .unwrap();
    assert_eq!(
        list.chats.iter().map(|c| c.id).collect::<Vec<_>>(),
        [third, second, first]
    );
    assert_eq!(history.settings().unwrap(), settings);
    history.change(Some(second), ChatAction::Close).unwrap();
    assert!(
        history
            .change(Some(first), ChatAction::MoveBefore(second))
            .is_err()
    );
    assert!(
        history
            .change(Some(second), ChatAction::MoveAfter(third))
            .is_err()
    );
    assert_eq!(
        history
            .change(Some(third), ChatAction::Close)
            .unwrap()
            .active,
        Some(first)
    );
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
                    ..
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
            open_documents: Vec::new(),
            active_document: None,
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
        settings: crate::agent::provider::Settings::default(),
        mentions: Vec::new(),
        inline: Vec::new(),
        review: Vec::new(),
        research: None,
        pdf_correction: None,
        ordinary_workspace: false,
        resolved_route: None,
    }
}

#[test]
fn native_fixture_switch_stays_on_the_provisioning_thread() {
    let harness = native::Harness::provision(true);
    let workspace = harness.open();
    let private = vec![harness.app_data.clone()];
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let worker = std::thread::spawn(|| {
        let project = Project::new();
        let history = project.history();
        let mut conversation = Conversation::default();
        let mut request = project.request(&[]);
        request.mode = Mode::Ask;
        request.selection = None;
        request.prompt = "Independent of the fixture.".into();
        let prepared = conversation
            .prepare_in_chat(&project.workspace, &project.private, request, &history)
            .unwrap();
        assert!(prepared.fixture_access.is_none());
        conversation
            .approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                &history,
                &Listed(vec![
                    Event::Text("ok".into()),
                    Event::Answer("Independent answer".into()),
                    Event::Complete,
                ]),
            )
            .unwrap();
        loop {
            match conversation
                .poll(&prepared.id, &project.workspace, &project.private, &history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {}
                Update::Done { .. } => break,
                Update::Failed { error, .. } => panic!("{error}"),
                Update::Revoked => panic!("revoked"),
            }
        }
    });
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
    worker.join().unwrap();
}

#[test]
fn unsigned_native_fixture_approves_through_production_entry_points() {
    let harness = native::Harness::provision(true);
    let workspace = harness.open();
    let private = vec![harness.app_data.clone()];
    let history = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let accounts = crate::agent::codex::auth::AccountStore::new(harness.app_data.join("unsigned"));
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat_with_cursor(
            &workspace,
            &private,
            native_request("Remember a synthetic fact."),
            &history,
            None,
        )
        .unwrap();
    let message = conversation
        .approve_with_fixture_access(
            &prepared.id,
            &workspace,
            &private,
            &history,
            Some(&accounts),
            None,
            None,
        )
        .expect("unsigned fixture approval should not require a ChatGPT account");
    let _ = conversation.cancel(&message.id, &history);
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
    assert!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .is_none(),
        "a cancelled native session is not resumed"
    );
    let (_, followup) = history.followup().unwrap();
    assert!(
        followup
            .iter()
            .all(|turn| !turn.prompt.contains("Remember a synthetic fact."))
    );
    assert!(!history.load().unwrap()[0].shareable);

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
                Event::Answer("Fresh session".into()),
                Event::Complete,
            ]),
        )
        .unwrap();
    loop {
        match conversation
            .poll(&message.id, &workspace, &private, &history)
            .unwrap()
        {
            Update::Waiting | Update::Delta { .. } => {}
            Update::Done { .. } => break,
            Update::Failed { error, .. } => panic!("{error}"),
            Update::Revoked => panic!("revoked"),
        }
    }
    assert_eq!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref(),
        Some("thread-two")
    );
    assert!(
        native::active_handle(&harness.app_data, &workspace, 2)
            .unwrap()
            .is_none()
    );
    let restarted = HistoryStore::new(&harness.app_data.join("chat"), &workspace).unwrap();
    let (_, followup) = restarted.followup().unwrap();
    assert!(
        followup
            .iter()
            .all(|turn| !turn.prompt.contains("Remember a synthetic fact."))
    );
    assert!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref()
            == Some("thread-two")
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
                    Event::Bound("thread-fresh".into()),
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
    let _ = native::release(&stale, Some("thread-replaced"));
    assert_eq!(
        native::active_handle(&harness.app_data, &workspace, 1)
            .unwrap()
            .as_deref(),
        Some("thread-fresh")
    );
    let (_, followup) = history.followup().unwrap();
    assert!(
        followup
            .iter()
            .all(|turn| !turn.prompt.contains("Remember a synthetic fact."))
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
                    usage: None,
                    provider: Provider::Codex,
                    id: format!("filler-{index}"),
                    prompt: format!("{} filler {index}", harness.replay_marker),
                    answer: "filler answer".into(),
                    references: 0,
                    shareable: true,
                    outcome: Outcome::Complete,
                    sources: Vec::new(),
                    workspace_route: None,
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
    let debug =
        fs::read_to_string(history.directory().join("provider-sessions.debug.ndjson")).unwrap();
    let launches: Vec<_> = debug
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| row["event"] == "launched")
        .collect();
    assert_eq!(launches.len(), 3);
    assert_eq!(launches[0]["route"], "fresh");
    assert_eq!(launches[1]["route"], "fresh");
    assert_eq!(launches[2]["route"], "resume");
    assert!(launches[2]["history_entries"].is_null());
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
    assert_eq!(finish(&mut other, &message.id, &chat1).answer, "fresh");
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
    assert!(!overlap(chat1.directory()));
}

#[cfg(target_os = "linux")]
#[test]
fn cancelled_cursor_session_is_not_resumed() {
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!("offish-cursor-cancel-{}", std::process::id()));
    let script = root.join("fake-cursor");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        &script,
        r#"#!/usr/bin/python3
import json, os, sys, time
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
prompt = sys.stdin.read()
resume = None
if "--resume" in sys.argv:
    resume = sys.argv[sys.argv.index("--resume") + 1]
sid = resume if resume else "sess-" + os.urandom(4).hex()
mode = "resumed" if resume else "fresh"
with open("seen-prompts", "a") as handle:
    handle.write("MODE %s ID %s\n%s\n---\n" % (mode, sid, prompt))
    handle.flush()
if "HOLD" in prompt:
    time.sleep(30)
body = json.dumps({"summary": mode, "requires_edit": False})
print(json.dumps({"type": "result", "session_id": sid, "result": body}))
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
    let chat = history.clone().for_chat(1);
    let ask = |prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = Mode::Ask;
        request.selection = None;
        request.prompt = prompt.into();
        request
    };
    let logs = || {
        fn walk(path: &std::path::Path, found: &mut String) {
            let Ok(entries) = fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                if entry.file_name() == "seen-prompts" {
                    found.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
                } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(&entry.path(), found);
                }
            }
        }
        let mut found = String::new();
        walk(chat.directory(), &mut found);
        found
    };
    let finish = |conversation: &mut Conversation, id: &str| {
        for _ in 0..400 {
            match conversation
                .poll(id, &project.workspace, &project.private, &chat)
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
    let send = |conversation: &mut Conversation, prompt: &str| {
        let prepared = conversation
            .prepare_in_chat_with_cursor(
                &project.workspace,
                &project.private,
                ask(prompt),
                &chat,
                Some(&store),
            )
            .unwrap();
        let message = conversation
            .approve_with_fixture_access(
                &prepared.id,
                &project.workspace,
                &project.private,
                &chat,
                None,
                Some(&store),
                None,
            )
            .unwrap();
        (prepared, message)
    };
    let hold = |conversation: &mut Conversation, prompt: &str| {
        let (_prepared, message) = send(conversation, prompt);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !logs().contains(prompt) {
            assert!(
                std::time::Instant::now() < deadline,
                "Cursor did not receive the held prompt"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        message
    };
    let mut conversation = Conversation::default();
    let message = hold(&mut conversation, "HOLD-FRESH unique-alpha");
    conversation.cancel(&message.id, &chat).unwrap();
    let (prepared, message) = send(&mut conversation, "AFTER-FRESH");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut conversation, &message.id).answer, "fresh");
    let after_fresh = logs();
    let fresh_block = after_fresh
        .split("---\n")
        .find(|block| block.contains("AFTER-FRESH"))
        .expect("fresh follow-up");
    assert!(fresh_block.contains("MODE fresh"));
    assert!(!fresh_block.contains("unique-alpha"));

    let (_prepared, message) = send(&mut conversation, "KEEP-THIS");
    assert_eq!(finish(&mut conversation, &message.id).answer, "resumed");
    let message = hold(&mut conversation, "HOLD-RESUME secret-beta");
    conversation.cancel(&message.id, &chat).unwrap();
    let mut restarted = Conversation::default();
    let (prepared, message) = send(&mut restarted, "AFTER-RESUME");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(prepared.session.continuity.as_deref(), Some("new_session"));
    assert_eq!(finish(&mut restarted, &message.id).answer, "fresh");
    let after_resume = logs();
    let resume_block = after_resume
        .split("---\n")
        .find(|block| block.contains("AFTER-RESUME"))
        .expect("resumed follow-up");
    assert!(resume_block.contains("MODE fresh"));
    assert!(!resume_block.contains("secret-beta"));
    assert!(!resume_block.contains("--resume"));
    let debug =
        fs::read_to_string(chat.directory().join("provider-sessions.debug.ndjson")).unwrap();
    let events: Vec<serde_json::Value> = debug
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let cancelled = events
        .iter()
        .find(|row| row["event"] == "cancelled" && row["route"] == "resume")
        .unwrap();
    assert!(
        events
            .iter()
            .any(|row| row["event"] == "launched" && row["attempt"] == cancelled["attempt"])
    );
    let next = events
        .iter()
        .rev()
        .find(|row| row["event"] == "launched")
        .unwrap();
    assert_eq!(next["route"], "fresh");
    assert_ne!(next["attempt"], cancelled["attempt"]);

    let mut failing = Conversation::default();
    let message = hold(&mut failing, "HOLD-FAULT secret-gamma");
    cursor::fail_next_cursor_retirement();
    let error = match failing.cancel(&message.id, &chat) {
        Err(error) => error,
        Ok(_) => panic!("retirement should fail"),
    };
    assert!(error.to_string().contains("could not be retired"));
    let (prepared, message) = send(&mut failing, "AFTER-FAULT");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut failing, &message.id).answer, "fresh");
    let fault_block = logs()
        .split("---\n")
        .find(|block| block.contains("AFTER-FAULT"))
        .expect("fault follow-up")
        .to_owned();
    assert!(fault_block.contains("MODE fresh"));
    assert!(!fault_block.contains("secret-gamma"));

    let mut blocked = Conversation::default();
    let message = hold(&mut blocked, "HOLD-BLOCK secret-block");
    let _markers = cursor::block_cursor_markers();
    let error = match blocked.cancel(&message.id, &chat) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a marker that cannot be created must not report success"),
    };
    assert!(error.contains("marked uncertain"), "{error}");
    drop(_markers);
    let (prepared, message) = send(&mut blocked, "AFTER-BLOCK");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut blocked, &message.id).answer, "fresh");
    let block = logs()
        .split("---\n")
        .find(|block| block.contains("AFTER-BLOCK"))
        .expect("blocked follow-up")
        .to_owned();
    assert!(block.contains("MODE fresh"));
    assert!(!block.contains("secret-block"));

    let mut unsynced = Conversation::default();
    let message = hold(&mut unsynced, "HOLD-SYNC secret-sync");
    let _sync = cursor::block_cursor_marker_sync();
    let error = match unsynced.cancel(&message.id, &chat) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a marker that cannot be synced must not report success"),
    };
    assert!(error.contains("could not be synced"), "{error}");
    drop(_sync);
    let (prepared, message) = send(&mut unsynced, "AFTER-SYNC");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut unsynced, &message.id).answer, "fresh");
    let synced = logs()
        .split("---\n")
        .find(|block| block.contains("AFTER-SYNC"))
        .expect("sync follow-up")
        .to_owned();
    assert!(synced.contains("MODE fresh"));
    assert!(!synced.contains("secret-sync"));

    let mut deleting = Conversation::default();
    let message = hold(&mut deleting, "HOLD-DELETE secret-delete");
    cursor::fail_next_cursor_session_delete();
    let error = match deleting.cancel(&message.id, &chat) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("session cleanup must surface a delete failure"),
    };
    assert!(error.contains("could not be retired"), "{error}");
    let (prepared, message) = send(&mut deleting, "AFTER-DELETE");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut deleting, &message.id).answer, "fresh");
    let deleted = logs()
        .split("---\n")
        .find(|block| block.contains("AFTER-DELETE"))
        .expect("delete follow-up")
        .to_owned();
    assert!(deleted.contains("MODE fresh"));
    assert!(!deleted.contains("secret-delete"));

    let mut cleaning = Conversation::default();
    let message = hold(&mut cleaning, "HOLD-CLEAN secret-clean");
    let started = cleaning.begin_cancel(&message.id, &chat).unwrap();
    let super::CancelStart::Draining(drain) = started else {
        panic!("the held turn should drain");
    };
    cursor::fail_next_cursor_cleanup();
    drop(drain);
    let mut cleaned = Conversation::default();
    let (prepared, message) = send(&mut cleaned, "AFTER-CLEAN");
    assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
    assert_eq!(finish(&mut cleaned, &message.id).answer, "fresh");
    let cleaned_log = logs()
        .split("---\n")
        .find(|block| block.contains("AFTER-CLEAN"))
        .expect("cleanup follow-up")
        .to_owned();
    assert!(cleaned_log.contains("MODE fresh"));
    assert!(!cleaned_log.contains("secret-clean"));
}

#[cfg(target_os = "linux")]
#[test]
fn cursor_cancel_survives_exit_before_the_marker() {
    if std::env::var("OFFISH_CURSOR_CRASH_ROLE").ok().as_deref() == Some("child") {
        cursor_crash_child();
        return;
    }
    for mode in ["before", "sync"] {
        let dir =
            std::env::temp_dir().join(format!("offish-cursor-exit-{}-{mode}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "agent::tests::cursor_cancel_survives_exit_before_the_marker",
                "--nocapture",
            ])
            .env("OFFISH_CURSOR_CRASH_ROLE", "child")
            .env("OFFISH_CURSOR_CRASH_DIR", &dir)
            .env("OFFISH_CURSOR_MARKER_EXIT", mode)
            .env("OFFISH_CURSOR_FIXTURE_SUBJECT", "fixture")
            .output()
            .unwrap();
        assert_eq!(
            child.status.code(),
            Some(7),
            "{mode} stderr {}",
            String::from_utf8_lossy(&child.stderr)
        );
        let temp = PathBuf::from(fs::read_to_string(dir.join("project")).unwrap().trim());
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![temp.join("pilot")],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
        let private = vec![temp.join("pilot/private")];
        let _guard = cursor::ENV_LOCK.lock().unwrap();
        unsafe {
            std::env::set_var("OFFISH_CURSOR_BINARY", dir.join("fake-cursor"));
            std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
        }
        let store = cursor::auth::AccountStore::new(dir.join("accounts"));
        let mut conversation = Conversation::default();
        let mut ask = project_cursor_request();
        ask.prompt = format!("AFTER-EXIT-{mode}");
        let prepared = conversation
            .prepare_in_chat_with_cursor(&workspace, &private, ask, &history, Some(&store))
            .unwrap();
        assert!(prepared.session.cursor_route == Some(cursor::Route::Fresh));
        assert_eq!(prepared.session.continuity.as_deref(), Some("new_session"));
        let message = conversation
            .approve_with_fixture_access(
                &prepared.id,
                &workspace,
                &private,
                &history,
                None,
                Some(&store),
                None,
            )
            .unwrap();
        let mut answered = false;
        for _ in 0..400 {
            match conversation
                .poll(&message.id, &workspace, &private, &history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Update::Done { message, .. } => {
                    assert_eq!(message.answer, "fresh");
                    answered = true;
                    break;
                }
                Update::Failed { error, .. } => panic!("{error}"),
                Update::Revoked => panic!("revoked"),
            }
        }
        assert!(answered, "{mode} follow-up did not finish");
        let mut seen = String::new();
        fn walk(path: &std::path::Path, found: &mut String) {
            let Ok(entries) = fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                if entry.file_name() == "seen-prompts" {
                    found.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
                } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(&entry.path(), found);
                }
            }
        }
        walk(history.directory(), &mut seen);
        let block = seen
            .split("---\n")
            .find(|block| block.contains(&format!("AFTER-EXIT-{mode}")))
            .unwrap_or("");
        assert!(block.contains("MODE fresh"), "{mode} {block}");
        assert!(!block.contains("secret-exit"), "{mode} {block}");
        unsafe {
            std::env::remove_var("OFFISH_CURSOR_BINARY");
            std::env::remove_var("OFFISH_CURSOR_FIXTURE_TOKEN");
        }
        drop(_guard);
        let _ = fs::remove_dir_all(&temp);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(target_os = "linux")]
fn project_cursor_request() -> Request {
    Request {
        inline: Vec::new(),
        review: Vec::new(),
        provider: Provider::Cursor,
        prompt: String::new(),
        mode: Mode::Ask,
        folder: None,
        settings: crate::agent::provider::Settings::default(),
        selection: None,
        mentions: Vec::new(),
        research: None,
        pdf_correction: None,
        ordinary_workspace: false,
        resolved_route: None,
    }
}

#[cfg(target_os = "linux")]
fn cursor_crash_child() {
    let dir = PathBuf::from(std::env::var("OFFISH_CURSOR_CRASH_DIR").unwrap());
    let script = dir.join("fake-cursor");
    fs::write(
        &script,
        r#"#!/usr/bin/python3
import json, os, sys, time
if "--version" in sys.argv:
    print("2026.12.04-3564be9")
    raise SystemExit(0)
prompt = sys.stdin.read()
resume = None
if "--resume" in sys.argv:
    resume = sys.argv[sys.argv.index("--resume") + 1]
sid = resume if resume else "sess-" + os.urandom(4).hex()
mode = "resumed" if resume else "fresh"
with open("seen-prompts", "a") as handle:
    handle.write("MODE %s ID %s\n%s\n---\n" % (mode, sid, prompt))
    handle.flush()
if "HOLD" in prompt:
    time.sleep(30)
body = json.dumps({"summary": mode, "requires_edit": False})
print(json.dumps({"type": "result", "session_id": sid, "result": body}))
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    unsafe {
        std::env::set_var("OFFISH_CURSOR_BINARY", &script);
        std::env::set_var("OFFISH_CURSOR_FIXTURE_TOKEN", "fixture-token");
    }
    let project = Project::new();
    fs::write(dir.join("project"), project.temp.to_str().unwrap()).unwrap();
    let history = project.history();
    history
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap();
    let store = cursor::auth::AccountStore::new(dir.join("accounts"));
    let chat = history.clone().for_chat(1);
    let mut conversation = Conversation::default();
    let mut ask = project_cursor_request();
    ask.prompt = "KEEP-EXIT".into();
    let prepared = conversation
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask,
            &chat,
            Some(&store),
        )
        .unwrap();
    let message = conversation
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    for _ in 0..400 {
        match conversation
            .poll(&message.id, &project.workspace, &project.private, &chat)
            .unwrap()
        {
            Update::Waiting | Update::Delta { .. } => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Update::Done { .. } => break,
            Update::Failed { error, .. } => panic!("{error}"),
            Update::Revoked => panic!("revoked"),
        }
    }
    let mut again = Conversation::default();
    let mut ask = project_cursor_request();
    ask.prompt = "HOLD secret-exit".into();
    let prepared = again
        .prepare_in_chat_with_cursor(
            &project.workspace,
            &project.private,
            ask,
            &chat,
            Some(&store),
        )
        .unwrap();
    let message = again
        .approve_with_fixture_access(
            &prepared.id,
            &project.workspace,
            &project.private,
            &chat,
            None,
            Some(&store),
            None,
        )
        .unwrap();
    for _ in 0..50 {
        if logs_under(chat.directory()).contains("secret-exit") {
            break;
        }
        let _ = again.poll(&message.id, &project.workspace, &project.private, &chat);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        logs_under(chat.directory()).contains("secret-exit"),
        "the provider did not see the cancelled prompt"
    );
    let _ = again.begin_cancel(&message.id, &chat);
    panic!("the marker hook should have exited");
}

#[cfg(target_os = "linux")]
fn logs_under(path: &std::path::Path) -> String {
    fn walk(path: &std::path::Path, found: &mut String) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name() == "seen-prompts" {
                found.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
            } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                walk(&entry.path(), found);
            }
        }
    }
    let mut found = String::new();
    walk(path, &mut found);
    found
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
                usage: None,
                id: "new-turn".into(),
                prompt: "Keep this turn.".into(),
                answer: "Saved.".into(),
                provider: Provider::Offline,
                references: 0,
                shareable: true,
                outcome: Outcome::Complete,
                sources: Vec::new(),
                workspace_route: None,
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
    print(json.dumps({"type": "result", "session_id": "sess-old", "result": "Do not display"}))
    print("x" * (1024 * 1024 + 1))
    raise SystemExit
reply = json.dumps({"summary": "Saved response.", "requires_edit": False})
session = "sess-new" if payload.get("request") == "Use your memory." else "sess-old"
print(json.dumps({"type": "result", "session_id": session, "result": reply}))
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
    assert!(first.session.cursor_route == Some(cursor::Route::Fresh));
    let message = approve(&mut conversation, &first).unwrap();
    assert!(matches!(
        poll(&mut conversation, message),
        Update::Done { .. }
    ));
    let chat_bindings = history
        .directory()
        .join("cursor-bindings")
        .join(project.workspace.record.id.to_string())
        .join(history.chat_id().to_string());
    let calls = || {
        let mut generations: Vec<_> = fs::read_dir(&chat_bindings)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect();
        generations.sort();
        let mut logged = Vec::new();
        for generation in generations {
            for account in fs::read_dir(generation).unwrap() {
                let path = account.unwrap().path().join("home/work/calls.jsonl");
                let Ok(text) = fs::read_to_string(path) else {
                    continue;
                };
                logged.extend(
                    text.lines()
                        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()),
                );
            }
        }
        logged
    };
    let outdated = prepare(&mut conversation, "Use your memory.");
    assert!(outdated.session.cursor_route == Some(cursor::Route::Resume));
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
        Update::Failed { error, message }
            if error.contains("output line over 1 MiB") && message.answer.is_empty()
    ));
    let logged = calls();
    assert_eq!(
        logged.len(),
        2,
        "a failed resume must send just one request"
    );
    assert_eq!(logged[1]["resume"], true);
    assert!(logged[1]["payload"].get("conversation_history").is_none());

    history
        .record_review(
            Provider::Offline,
            "",
            "edit-1",
            "abc123",
            "rejected",
            &[],
            "",
        )
        .unwrap();
    let retry = prepare(&mut conversation, "Use your memory.");
    let preview = serde_json::to_value(&retry).unwrap();
    assert_eq!(preview["cursor_route"], "fresh");
    assert_eq!(preview["continuity"], "new_session");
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
        logged[2]["payload"]["offish_working_state"]["decisions"][0]["state"],
        "rejected"
    );
    assert_eq!(
        logged[2]["payload"]["conversation_history"],
        preview["followup"]
    );
    let debug =
        fs::read_to_string(history.directory().join("provider-sessions.debug.ndjson")).unwrap();
    let events: Vec<serde_json::Value> = debug
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let launches: Vec<_> = events
        .iter()
        .filter(|row| row["event"] == "launched")
        .collect();
    assert_eq!(launches.len(), 3);
    assert_eq!(launches[0]["route"], "fresh");
    assert_eq!(launches[1]["route"], "resume");
    assert!(launches[1]["history_entries"].is_null());
    assert_eq!(launches[2]["route"], "fresh");
    assert_eq!(launches[2]["history_entries"], 1);
    assert_ne!(launches[1]["attempt"], launches[2]["attempt"]);
    assert!(
        events
            .iter()
            .any(|row| row["attempt"] == launches[1]["attempt"] && row["event"] == "failed")
    );
    for secret in [
        "Old question.",
        "Saved response.",
        "sess-old",
        "sess-new",
        "fixture-token",
    ] {
        assert!(!debug.contains(secret));
    }
    let mut saved = Vec::new();
    for generation in fs::read_dir(&chat_bindings).unwrap() {
        let generation = generation.unwrap().path();
        if !generation.is_dir() {
            continue;
        }
        for account in fs::read_dir(generation).unwrap() {
            let path = account.unwrap().path().join("session.json");
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            saved.push(value["session"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(saved, vec!["sess-new".to_owned()]);
    assert_eq!(
        history.session_resume(Provider::Cursor, "fixture").unwrap(),
        crate::workspace::context::history::SessionResume::Continue
    );
}

// Exercise the mediated contract that remains in use on Windows.
#[cfg(target_os = "linux")]
fn send_mediated_cursor(
    chat: &mut Conversation,
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    mut request: Request,
    history: &HistoryStore,
    store: &cursor::auth::AccountStore,
) -> Message {
    request.configure_workspace();
    crate::agent::connector::force_runner(Some(false));
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::agent::connector::force_runner(None);
        }
    }
    let _restore = Restore;
    let subject = cursor::verified_account(store).unwrap();
    let prepared = chat
        .prepare_in_chat_with_policy(
            workspace,
            private,
            request,
            history,
            Some(store),
            true,
            subject.as_deref(),
        )
        .unwrap();
    chat.approve_with_fixture_access(
        &prepared.id,
        workspace,
        private,
        history,
        None,
        Some(store),
        None,
    )
    .unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_send_discovers_and_reviews_files_across_roots() {
    use std::{os::unix::fs::PermissionsExt, time::Duration};

    let _guard = cursor::ENV_LOCK.lock().unwrap();
    let mut project = Project::new();
    let second = project.temp.join("second");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("terms.md"), "Grace Period\n".repeat(9)).unwrap();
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
assert len(notes) <= 1
assert 'PRIVATE-CANARY' not in str(notes)
request = payload['request']
if request == 'hold':
    time.sleep(30)
if request == 'route':
    result = {'summary': 'resumed' if '--resume' in sys.argv else 'fresh', 'requires_edit': False}
elif request == 'pages':
    assert 'case_sensitive' in payload['instructions']
    args = {'tool':'search_text','query':'grace period','case_sensitive':False}
    if not notes:
        result = {'research':args}
    elif 'next cursor' in notes[0]:
        assert notes[0].count('Grace Period') == 8
        args['cursor'] = notes[0].split('[next cursor=')[1].split(']')[0]
        result = {'research':args}
    else:
        assert 'root-1/terms.md:9-9' in notes[0] and 'next cursor' not in notes[0]
        result = {'summary':'Nine matches','requires_edit':False}
elif request == 'review':
    read = dict(tool='read_excerpt', path='root-1/contract.md', start_line=1, end_line=2)
    if not notes:
        result = {'research': dict(tool='search_text', query='contract.md')}
    elif '[path match]' in notes[0]:
        assert read['path'] in notes[0]
        result = {'research': read}
    elif '[next offset=' in notes[0]:
        read['offset'] = int(notes[0].rsplit('[next offset=', 1)[1][:-1])
        result = {'research': read}
    else:
        assert notes[0].endswith('Notice is 60 days.')
        result = {'summary':'Report ready', 'create':{'path':'root-0/review.md', 'text':'# Review\n\n'+notes[0].splitlines()[-1]+'\n'}}
elif request == 'create':
    result = {'summary': 'Draft', 'create': {'path': 'root-1/new.md', 'text': '# New\n'}}
elif request == 'group':
    if not notes or "capture_id=capture-1" in notes[0]:
        path = ['root-1/agenda.md', 'root-0/brief.md'][len(notes)]
        result = {'research': {'tool': 'read_excerpt', 'path': path, 'start_line': 1, 'end_line': 1000000}}
    else:
        assert 'capture_id=capture-2' in notes[0]
        result = {'summary': 'Dependent updates', 'changes': [
            {'capture_id': 'capture-1', 'replacement': '# Group agenda\n'},
            {'capture_id': 'capture-2', 'replacement': '# Group brief\n'},
            {'create': {'path': 'root-1/group.md', 'text': '# Group note\n'}},
        ]}
elif not notes:
    assert payload['workspace_routes'][1]['path'] == 'root-1'
    result = {'research': {'tool': 'search_text', 'query': 'agenda.md'}}
elif '[path match]' in notes[0]:
    assert 'root-1/agenda.md' in notes[0]
    result = {'research': {'tool': 'read_excerpt', 'path': 'root-1/agenda.md', 'start_line': 1,
                           'end_line': 1 if request == 'ask' else 1000000}}
elif request == 'ask':
    assert '# Agenda' in notes[0]
    result = {'summary': 'Found the agenda', 'requires_edit': False}
else:
    assert 'capture_id=capture-2' in notes[0]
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
    let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
    let history = project.history();
    let send = |conversation: &mut Conversation, mode, prompt: &str| {
        let mut request = project.request(&[]);
        request.provider = Provider::Cursor;
        request.mode = mode;
        request.selection = None;
        request.prompt = prompt.into();
        send_mediated_cursor(
            conversation,
            &project.workspace,
            &project.private,
            request,
            &history,
            &cursor,
        )
    };
    let finish = |conversation: &mut Conversation, id: &str| {
        for _ in 0..400 {
            match project.poll(conversation, id) {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Update::Done {
                    message, staged, ..
                } => return (message, staged),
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

    let pages = send(&mut conversation, Mode::Ask, "pages");
    let (answer, proposal) = finish(&mut conversation, &pages.id);
    assert_eq!(answer.answer, "Nine matches");
    assert_eq!(answer.sources.len(), 9);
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
                &recovery,
                &history,
            )
            .unwrap()
            .is_none()
    );
    assert_eq!(
        history.review_state(&rejected).unwrap().as_deref(),
        Some("rejected")
    );
    let accepted = run_group(&mut conversation);
    assert!(
        conversation
            .resolve_changeset(
                &accepted,
                true,
                &project.workspace,
                &project.private,
                &recovery,
                &history,
            )
            .unwrap()
            .unwrap()
            .can_undo
    );
    assert_eq!(
        history.review_state(&accepted).unwrap().as_deref(),
        Some("accepted")
    );
    assert!(
        fs::read_to_string(project.root().join("brief.md"))
            .unwrap()
            .contains("# Group brief")
    );
    assert_eq!(fs::read_to_string(&existing).unwrap(), "# Group agenda\n");
    assert!(second.join("group.md").exists());

    // Discover the unmentioned contract and page through its long first line.
    let contract = format!("{}\nNotice is 60 days.", "x".repeat(128 * 1024));
    let source = second.join("contract.md");
    let report = project.root().join("review.md");
    fs::write(&source, &contract).unwrap();
    let review = send(&mut conversation, Mode::Edit, "review");
    let (answer, Some(Staged::Create { id, path, .. })) = finish(&mut conversation, &review.id)
    else {
        panic!("expected a report proposal");
    };
    assert!(answer.sources.len() > 16);
    assert_eq!(path, "root-0/review.md");
    assert!(!report.exists());
    conversation
        .resolve_creation(&id, true, &project.workspace, &project.private)
        .unwrap()
        .unwrap();
    assert_eq!(
        fs::read_to_string(&report).unwrap(),
        "# Review\n\nNotice is 60 days.\n"
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), contract);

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
        usage: None,
        id: "turn".into(),
        provider: Provider::Codex,
        prompt: "Topic".into(),
        answer: "Previously visible".into(),
        references: 0,
        shareable: true,
        outcome: Outcome::Complete,
        sources: Vec::new(),
        workspace_route: None,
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

#[test]
fn codex_folder_rechecks_only_use_completed_prompts_in_the_current_generation() {
    let project = Project::new();
    let history = project.history();
    let (generation, _) = history
        .workspace_followup(Provider::Codex, Some("native:alpha"))
        .unwrap();
    for (id, provider, prompt, outcome) in [
        (
            "one",
            Provider::Codex,
            "Is there a todo list?",
            Outcome::Complete,
        ),
        (
            "two",
            Provider::Cursor,
            "Find the other list",
            Outcome::Complete,
        ),
        ("three", Provider::Codex, "Check now", Outcome::Interrupted),
    ] {
        history
            .append(
                Message {
                    usage: None,
                    id: id.into(),
                    provider,
                    prompt: prompt.into(),
                    answer: String::new(),
                    references: 0,
                    shareable: false,
                    outcome,
                    sources: Vec::new(),
                    workspace_route: None,
                },
                Some(generation),
            )
            .unwrap();
    }
    assert_eq!(
        history.recent_codex_research_prompts(generation).unwrap(),
        ["Is there a todo list?"]
    );
    let (changed, _) = history
        .workspace_followup(Provider::Codex, Some("native:beta"))
        .unwrap();
    assert!(history.recent_codex_research_prompts(generation).is_err());
    assert!(
        project
            .history()
            .recent_codex_research_prompts(changed)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn provider_session_ledger_blocks_replay_and_rollback_keeps_chats() {
    use crate::workspace::context::history::{ChatAction, SessionResume};
    let project = Project::new();
    let history = project.history();
    let (generation, followup) = history
        .workspace_followup(Provider::Cursor, Some("alpha"))
        .unwrap();
    assert!(followup.is_empty());
    history
        .append(
            Message {
                usage: None,
                id: "turn-one".into(),
                provider: Provider::Cursor,
                prompt: "Visible question".into(),
                answer: String::new(),
                references: 0,
                shareable: true,
                outcome: Outcome::Interrupted,
                sources: Vec::new(),
                workspace_route: None,
            },
            Some(generation),
        )
        .unwrap();
    let lease = history
        .dispatch_turn(Provider::Cursor, "alpha", "turn-one", Some(generation))
        .unwrap();
    history
        .note_provider_handle(
            Provider::Cursor,
            "alpha",
            generation,
            "turn-one",
            "sess-alpha",
        )
        .unwrap();
    drop(lease);
    assert_eq!(
        history.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Continue
    );
    let second_id = history
        .change(None, ChatAction::New)
        .unwrap()
        .active
        .unwrap();
    let second = project.history().for_chat(second_id);
    assert_eq!(
        second.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Fresh
    );
    assert!(
        second
            .note_provider_handle(
                Provider::Cursor,
                "alpha",
                generation,
                "turn-one",
                "sess-alpha"
            )
            .is_err()
    );
    assert_eq!(
        history.session_resume(Provider::Cursor, "beta").unwrap(),
        SessionResume::Fresh
    );
    let restarted = project.history();
    assert_eq!(
        restarted.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Continue
    );
    assert_eq!(restarted.load().unwrap()[0].prompt, "Visible question");
    restarted.reconcile_interrupted().unwrap();
    let saved = restarted.load().unwrap();
    assert!(matches!(saved[0].outcome, Outcome::Interrupted));
    assert!(!saved[0].shareable);
    assert!(saved.len() == 1);
    let (_, followup) = restarted
        .workspace_followup(Provider::Cursor, Some("alpha"))
        .unwrap();
    assert!(followup.is_empty());
    assert!(
        restarted
            .dispatch_turn(Provider::Cursor, "alpha", "turn-one", None)
            .is_err()
    );
    restarted
        .dispatch_turn(Provider::Cursor, "alpha", "turn-two", None)
        .unwrap();
    let rival = project.history();
    assert!(
        rival
            .dispatch_turn(Provider::Cursor, "alpha", "turn-two", None)
            .is_err()
    );
    rival.rollback_sessions().unwrap();
    assert_eq!(rival.load().unwrap()[0].prompt, "Visible question");
    assert!(project.workspace.route("root-0/brief.md").is_ok());
    assert_eq!(
        rival.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Fresh
    );
    assert!(
        rival
            .dispatch_turn(Provider::Cursor, "alpha", "turn-one", None)
            .is_err()
    );
    rival
        .dispatch_turn(Provider::Cursor, "alpha", "turn-three", None)
        .unwrap();
    assert_eq!(
        rival.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Fresh
    );
    rival
        .record_review(
            Provider::Cursor,
            "alpha",
            "edit-1",
            "abc123",
            "rejected",
            &[],
            "",
        )
        .unwrap();
    rival
        .record_review(
            Provider::Cursor,
            "alpha",
            "edit-2",
            "abc123",
            "accepted",
            &[],
            "",
        )
        .unwrap();
    let reviewed = project.history();
    assert_eq!(
        reviewed.review_state("edit-1").unwrap().as_deref(),
        Some("rejected")
    );
    assert_eq!(
        reviewed.review_state("edit-2").unwrap().as_deref(),
        Some("accepted")
    );
    assert_ne!(
        reviewed.session_resume(Provider::Cursor, "alpha").unwrap(),
        SessionResume::Continue
    );
    let path = project
        .temp
        .join("chat")
        .join(format!("{}.json", project.workspace.record.id));
    let mut stored: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    stored["sessions"] = serde_json::json!(1);
    fs::write(&path, serde_json::to_vec(&stored).unwrap()).unwrap();
    assert!(
        project
            .history()
            .session_resume(Provider::Cursor, "alpha")
            .is_err()
    );
    assert_eq!(
        project.history().load().unwrap()[0].prompt,
        "Visible question"
    );
}

fn plain_request(prompt: &str) -> Request {
    Request {
        inline: Vec::new(),
        review: Vec::new(),
        provider: Provider::Offline,
        prompt: prompt.into(),
        mode: Mode::Ask,
        folder: None,
        settings: crate::agent::provider::Settings::default(),
        selection: None,
        mentions: Vec::new(),
        research: None,
        pdf_correction: None,
        ordinary_workspace: false,
        resolved_route: None,
    }
}

struct AnswerAdapter {
    started: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Adapter for AnswerAdapter {
    fn start(&self, _context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        self.started
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::new([Event::Answer("Saved answer.".into()), Event::Complete].into_iter())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_live_turn_survives_another_process_until_the_owner_dies() {
    if std::env::var_os("OFFISH_LEASE_CHILD").is_some() {
        hold_live_turn();
        return;
    }
    let project = Project::new();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("agent::tests::a_live_turn_survives_another_process_until_the_owner_dies")
        .env("OFFISH_LEASE_CHILD", "hold")
        .env("OFFISH_LEASE_TEMP", &project.temp)
        .spawn()
        .unwrap();
    struct Stop(Option<std::process::Child>);
    impl Drop for Stop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let mut child = Stop(Some(child));
    let ready = project.temp.join("ready");
    for _ in 0..200 {
        if ready.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready.exists(), "the holding process did not keep the turn");
    let history = project.history();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("A second process"),
            &history,
        )
        .unwrap();
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let error = match conversation.approve_with(
        &prepared.id,
        &project.workspace,
        &project.private,
        &history,
        &AnswerAdapter {
            started: started.clone(),
        },
    ) {
        Err(error) => error,
        Ok(_) => panic!("the second process started a turn"),
    };
    assert!(
        error
            .to_string()
            .contains("Finish or cancel the active turn first.")
    );
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 0);
    let held = history.load().unwrap();
    assert_eq!(held.len(), 1);
    assert!(matches!(held[0].outcome, Outcome::Interrupted));
    if let Some(mut owner) = child.0.take() {
        owner.kill().unwrap();
        owner.wait().unwrap();
    }
    let history = project.history();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("After the owner exits"),
            &history,
        )
        .unwrap();
    let old = history.load().unwrap()[0].id.clone();
    assert!(
        history
            .dispatch_turn(Provider::Offline, "", &old, None)
            .is_err()
    );
    let late = Message {
        usage: None,
        provider: Provider::Offline,
        id: old,
        prompt: "Hold this turn.".into(),
        answer: "late".into(),
        references: 0,
        shareable: true,
        outcome: Outcome::Complete,
        sources: Vec::new(),
        workspace_route: None,
    };
    assert!(!history.finish_turn(&late, false).unwrap());
    assert!(matches!(
        history.load().unwrap()[0].outcome,
        Outcome::Interrupted
    ));
    assert!(!history.load().unwrap()[0].shareable);
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { .. }
    ));
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[cfg(target_os = "linux")]
fn hold_live_turn() {
    let temp = PathBuf::from(std::env::var("OFFISH_LEASE_TEMP").unwrap());
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![temp.join("pilot")],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &temp.join("recovery"),
    );
    let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(&workspace, &[], plain_request("Hold this turn."), &history)
        .unwrap();
    struct HoldStream {
        bound: bool,
    }
    impl Iterator for HoldStream {
        type Item = Event;
        fn next(&mut self) -> Option<Event> {
            if !self.bound {
                self.bound = true;
                Some(Event::Bound("sess-live".into()))
            } else {
                Some(Event::Pending)
            }
        }
    }
    struct Hold;
    impl Adapter for Hold {
        fn start(&self, _context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            Box::new(HoldStream { bound: false })
        }
    }
    conversation
        .approve_with(&prepared.id, &workspace, &[], &history, &Hold)
        .unwrap();
    let _ = conversation.poll(&prepared.id, &workspace, &[], &history);
    fs::write(temp.join("ready"), "1").unwrap();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

#[test]
fn persistence_faults_do_not_duplicate_sends_or_split_retirement() {
    use crate::workspace::context::history::{arm_write_fault, begin_write_faults};
    let _window = begin_write_faults();
    let project = Project::new();
    let history = project.history();
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut conversation = Conversation::default();
    let send = |conversation: &mut Conversation, prompt: &str| {
        conversation
            .prepare_in_chat(
                &project.workspace,
                &project.private,
                plain_request(prompt),
                &history,
            )
            .unwrap()
    };
    let blocked = send(&mut conversation, "Before dispatch");
    arm_write_fault(0);
    assert!(
        conversation
            .approve_with(
                &blocked.id,
                &project.workspace,
                &project.private,
                &history,
                &AnswerAdapter {
                    started: started.clone(),
                },
            )
            .is_err()
    );
    assert!(history.load().unwrap().is_empty());
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 0);
    let appended = send(&mut conversation, "After dispatch");
    arm_write_fault(1);
    assert!(
        conversation
            .approve_with(
                &appended.id,
                &project.workspace,
                &project.private,
                &history,
                &AnswerAdapter {
                    started: started.clone(),
                },
            )
            .is_err()
    );
    assert!(history.load().unwrap().is_empty());
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 0);
    let prepared = send(&mut conversation, "Ordinary answer");
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { .. }
    ));
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);

    struct BoundAnswer;
    impl Adapter for BoundAnswer {
        fn start(&self, _context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            Box::new(
                [
                    Event::Bound("sess-bound".into()),
                    Event::Answer("Hidden.".into()),
                    Event::Complete,
                ]
                .into_iter(),
            )
        }
    }
    let handle_fault = send(&mut conversation, "Handle fault");
    conversation
        .approve_with(
            &handle_fault.id,
            &project.workspace,
            &project.private,
            &history,
            &BoundAnswer,
        )
        .unwrap();
    arm_write_fault(0);
    assert!(matches!(
        conversation
            .poll(
                &handle_fault.id,
                &project.workspace,
                &project.private,
                &history
            )
            .unwrap(),
        Update::Failed { .. }
    ));
    assert!(
        history
            .load()
            .unwrap()
            .iter()
            .all(|message| message.answer != "Hidden.")
    );

    let mut edit = project.request(&[]);
    edit.prompt = "Completion fault".into();
    let completion = conversation
        .prepare_in_chat(&project.workspace, &project.private, edit, &history)
        .unwrap();
    struct Propose;
    impl Adapter for Propose {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let selection = context.selection.expect("selection");
            Box::new(std::iter::once(Event::Candidate(
                crate::markdown::SourceEdit {
                    from: selection.from,
                    to: selection.to,
                    expected: selection.text.clone(),
                    replacement: "Replacement".into(),
                },
            )))
        }
    }
    conversation
        .approve_with(
            &completion.id,
            &project.workspace,
            &project.private,
            &history,
            &Propose,
        )
        .unwrap();
    arm_write_fault(0);
    assert!(
        conversation
            .poll(
                &completion.id,
                &project.workspace,
                &project.private,
                &history
            )
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );

    let generation = history.generation().unwrap();
    let messages = history.load().unwrap();
    arm_write_fault(0);
    assert!(history.clear_at_generation(generation).is_err());
    assert_eq!(history.generation().unwrap(), generation);
    assert_eq!(history.load().unwrap().len(), messages.len());
    history.clear_at_generation(generation).unwrap();
    assert!(history.generation().unwrap() > generation);
    assert!(history.load().unwrap().is_empty());

    let kept = send(&mut conversation, "Keep this chat");
    conversation
        .approve_with(
            &kept.id,
            &project.workspace,
            &project.private,
            &history,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    let _ = project.poll(&mut conversation, &kept.id);
    let created = history
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap();
    let second = project.history().for_chat(created.active.unwrap());
    let generation = second.generation().unwrap();
    arm_write_fault(0);
    assert!(second.delete_at_generation(generation).is_err());
    assert!(second.load().unwrap().is_empty());
    assert_eq!(history.load().unwrap()[0].prompt, "Keep this chat");
    second.delete_at_generation(generation).unwrap();
    assert_eq!(history.load().unwrap()[0].prompt, "Keep this chat");

    let (before, _) = history
        .workspace_followup(Provider::Offline, Some("alpha"))
        .unwrap();
    arm_write_fault(0);
    assert!(
        history
            .workspace_followup(Provider::Offline, Some("beta"))
            .is_err()
    );
    let (unchanged, _) = history
        .workspace_followup(Provider::Offline, Some("alpha"))
        .unwrap();
    assert_eq!(unchanged, before);
    let (switched, followup) = history
        .workspace_followup(Provider::Offline, Some("beta"))
        .unwrap();
    assert!(switched > before && followup.is_empty());

    let before_rollback = history.generation().unwrap();
    arm_write_fault(0);
    assert!(rollback_provider_sessions(&project.workspace, &history).is_err());
    assert_eq!(history.generation().unwrap(), before_rollback);
    rollback_provider_sessions(&project.workspace, &history).unwrap();
    assert!(history.generation().unwrap() > before_rollback);
    let resumed = send(&mut conversation, "After rollback");
    conversation
        .approve_with(
            &resumed.id,
            &project.workspace,
            &project.private,
            &history,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &resumed.id),
        Update::Done { .. }
    ));
}

#[test]
fn ledger_compaction_keeps_a_live_turn_and_allows_later_sends() {
    let project = Project::new();
    let history = project.history();
    let live = history
        .dispatch_turn(Provider::Offline, "", "turn-live", None)
        .unwrap();
    history
        .record_review(
            Provider::Offline,
            "",
            "edit-live",
            "rev",
            "accepted",
            &[],
            "",
        )
        .unwrap();
    let competing = match history.dispatch_turn(Provider::Offline, "", "turn-other", None) {
        Err(error) => error,
        Ok(_) => panic!("a second turn started while the first was live"),
    };
    assert!(competing.to_string().contains("Finish or cancel"));
    drop(live);
    for index in 0..40 {
        let id = format!("turn-{index:02}");
        let lease = history
            .dispatch_turn(Provider::Offline, "", &id, None)
            .unwrap();
        drop(lease);
        history.reconcile_interrupted().unwrap();
    }
    for _ in 0..70 {
        let generation = history.generation().unwrap();
        history.clear_at_generation(generation).unwrap();
    }
    let history = project.history();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("After compaction"),
            &history,
        )
        .unwrap();
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { .. }
    ));
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(
        history
            .dispatch_turn(Provider::Offline, "", "turn-live", None)
            .is_err()
    );
}

#[test]
fn review_decisions_reach_the_next_provider_turn() {
    let project = Project::new();
    let history = project.history();
    for index in 0..10 {
        history
            .record_review(
                Provider::Offline,
                "",
                &format!("edit-{index:02}"),
                "rev-1",
                if index == 3 { "conflict" } else { "accepted" },
                &[],
                "",
            )
            .unwrap();
    }
    history
        .record_review(
            Provider::Offline,
            "",
            "edit-09",
            "rev-2",
            "rejected",
            &[],
            "",
        )
        .unwrap();
    let restarted = project.history();
    assert!(restarted.review_state("edit-00").unwrap().is_none());
    assert_eq!(
        restarted.review_state("edit-03").unwrap().as_deref(),
        Some("conflict")
    );
    assert_eq!(
        restarted.review_state("edit-09").unwrap().as_deref(),
        Some("rejected")
    );
    let seen = String::new();
    struct Watch {
        seen: std::sync::Arc<std::sync::Mutex<String>>,
    }
    impl Adapter for Watch {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let note = context.working.expect("working state");
            let rendered = serde_json::to_value(note).unwrap();
            *self.seen.lock().unwrap() = rendered.to_string();
            Box::new([Event::Answer("Noted.".into()), Event::Complete].into_iter())
        }
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(seen));
    let mut conversation = Conversation::default();
    let mut request = project.request(&[]);
    request.mode = Mode::Ask;
    request.prompt = "Use the review.".into();
    let prepared = conversation
        .prepare_in_chat(&project.workspace, &project.private, request, &restarted)
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &restarted,
            &Watch { seen: seen.clone() },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { .. }
    ));
    let rendered = seen.lock().unwrap().clone();
    assert!(rendered.contains("edit-09"));
    assert!(rendered.contains("rejected"));
    assert!(rendered.contains("conflict"));
    assert!(!rendered.contains("edit-00"));
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );
}

fn owned_message(id: &str) -> Message {
    Message {
        usage: None,
        provider: Provider::Offline,
        id: id.into(),
        prompt: "Revise.".into(),
        answer: "Done.".into(),
        references: 0,
        shareable: true,
        outcome: Outcome::Complete,
        sources: Vec::new(),
        workspace_route: None,
    }
}

#[test]
fn review_decisions_stay_with_the_originating_chat_and_retries_do_not_reapply() {
    use crate::markdown::{PROFILE_VERSION, SourceEdit};
    use crate::workspace::context::history::ChatAction;
    use crate::workspace::review::{Hunk, Proposal, changesets};

    let project = Project::new();
    let history = project.history();
    history.append(owned_message("edit-owned"), None).unwrap();
    let other_id = history
        .change(None, ChatAction::New)
        .unwrap()
        .active
        .unwrap();
    let other = project.history().for_chat(other_id);
    let wrong = note_review_decision(&other, "edit-owned", "rev", "rejected", &[], "");
    assert!(
        wrong
            .unwrap_err()
            .to_string()
            .contains("does not belong to this chat")
    );
    assert!(other.review_state("edit-owned").unwrap().is_none());

    let (_, root, relative) = project.workspace.route("root-0/brief.md").unwrap();
    let source = root.read(relative).unwrap().text.unwrap();
    let expected = "current schedule";
    let from = source.find(expected).unwrap();
    let proposal = Proposal {
        operation_id: "edit-owned".into(),
        path: relative.into(),
        base_revision: root.read(relative).unwrap().revision,
        profile: PROFILE_VERSION,
        hunks: vec![Hunk {
            id: "hunk-1".into(),
            edit: SourceEdit {
                from,
                to: from + expected.len(),
                expected: expected.into(),
                replacement: "revised schedule".into(),
            },
        }],
        source_reference: None,
    };
    let accepted = root.accept_proposal(&proposal, &["hunk-1".into()]).unwrap();
    let Acceptance::Accepted { revision, .. } = &accepted else {
        panic!("the proposal should apply once");
    };
    let saved = fs::read(project.root().join("brief.md")).unwrap();
    assert!(
        std::str::from_utf8(&saved)
            .unwrap()
            .contains("revised schedule")
    );
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        note_review_decision(
            &history,
            "edit-owned",
            revision,
            "accepted",
            &["hunk-1".into()],
            relative
        )
        .is_err()
    );
    drop(window);
    assert_eq!(fs::read(project.root().join("brief.md")).unwrap(), saved);
    note_review_decision(
        &history,
        "edit-owned",
        revision,
        "accepted",
        &["hunk-1".into()],
        relative,
    )
    .unwrap();
    assert_eq!(fs::read(project.root().join("brief.md")).unwrap(), saved);
    assert!(
        root.accepted_operation(relative, "edit-owned")
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        root.accept_proposal(&proposal, &["hunk-1".into()]).unwrap(),
        Acceptance::Conflict { .. }
    ));
    assert_eq!(fs::read(project.root().join("brief.md")).unwrap(), saved);
    let restarted = project.history();
    assert_eq!(
        restarted.review_state("edit-owned").unwrap().as_deref(),
        Some("accepted")
    );
    assert!(
        restarted
            .for_chat(other_id)
            .review_state("edit-owned")
            .unwrap()
            .is_none()
    );

    history.append(owned_message("edit-reject"), None).unwrap();
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(note_review_decision(&history, "edit-reject", "rev", "rejected", &[], "").is_err());
    drop(window);
    assert!(
        project
            .history()
            .review_state("edit-reject")
            .unwrap()
            .is_none()
    );
    note_review_decision(&history, "edit-reject", "rev", "rejected", &[], "").unwrap();
    assert_eq!(
        project
            .history()
            .review_state("edit-reject")
            .unwrap()
            .as_deref(),
        Some("rejected")
    );

    fs::write(project.root().join("notes.md"), "Notes.\n").unwrap();
    history.append(owned_message("group-turn"), None).unwrap();
    let brief = root.read(relative).unwrap();
    let notes_path = "root-0/notes.md";
    let (_, notes_root, notes_relative) = project.workspace.route(notes_path).unwrap();
    let notes = notes_root.read(notes_relative).unwrap();
    let mut conversation = Conversation::default();
    conversation.stage_changeset_for_test(changesets::Group {
        id: "group-turn".into(),
        files: vec![
            changesets::Change {
                path: "root-0/brief.md".into(),
                before: brief.text.clone(),
                after: "Grouped brief.\n".into(),
                base: Some(brief.revision.clone()),
                parent: None,
            },
            changesets::Change {
                path: notes_path.into(),
                before: notes.text.clone(),
                after: "Grouped notes.\n".into(),
                base: Some(notes.revision.clone()),
                parent: None,
            },
        ],
    });
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        conversation
            .resolve_changeset(
                "group-turn",
                true,
                &project.workspace,
                &project.private,
                &project.temp.join("recovery"),
                &history,
            )
            .is_err()
    );
    drop(window);
    assert!(conversation.owns_changeset("group-turn"));
    let grouped = fs::read(project.root().join("notes.md")).unwrap();
    assert_eq!(grouped, b"Grouped notes.\n");
    conversation
        .resolve_changeset(
            "group-turn",
            true,
            &project.workspace,
            &project.private,
            &project.temp.join("recovery"),
            &history,
        )
        .unwrap();
    assert!(!conversation.owns_changeset("group-turn"));
    assert_eq!(fs::read(project.root().join("notes.md")).unwrap(), grouped);
    assert_eq!(
        project
            .history()
            .review_state("group-turn")
            .unwrap()
            .as_deref(),
        Some("accepted")
    );

    history.append(owned_message("group-reject"), None).unwrap();
    let brief_now = root.read(relative).unwrap();
    let notes_now = notes_root.read(notes_relative).unwrap();
    conversation.stage_changeset_for_test(changesets::Group {
        id: "group-reject".into(),
        files: vec![
            changesets::Change {
                path: "root-0/brief.md".into(),
                before: brief_now.text.clone(),
                after: "Rejected brief.\n".into(),
                base: Some(brief_now.revision),
                parent: None,
            },
            changesets::Change {
                path: notes_path.into(),
                before: notes_now.text,
                after: "Rejected notes.\n".into(),
                base: Some(notes_now.revision),
                parent: None,
            },
        ],
    });
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        conversation
            .resolve_changeset(
                "group-reject",
                false,
                &project.workspace,
                &project.private,
                &project.temp.join("recovery"),
                &history,
            )
            .is_err()
    );
    drop(window);
    assert!(conversation.owns_changeset("group-reject"));
    assert_eq!(fs::read(project.root().join("notes.md")).unwrap(), grouped);
    conversation
        .resolve_changeset(
            "group-reject",
            false,
            &project.workspace,
            &project.private,
            &project.temp.join("recovery"),
            &history,
        )
        .unwrap();
    assert!(!conversation.owns_changeset("group-reject"));
    assert_eq!(fs::read(project.root().join("notes.md")).unwrap(), grouped);
    assert_eq!(
        project
            .history()
            .review_state("group-reject")
            .unwrap()
            .as_deref(),
        Some("rejected")
    );
}

#[test]
fn hunk_decisions_recover_exactly_and_survive_restart() {
    use crate::markdown::{PROFILE_VERSION, SourceEdit};
    use crate::workspace::review::{Hunk, Proposal};

    let project = Project::new();
    let history = project.history();
    history.append(owned_message("edit-hunks"), None).unwrap();
    let (_, root, relative) = project.workspace.route("root-0/brief.md").unwrap();
    let source = root.read(relative).unwrap().text.unwrap();
    let status_at = source.find("status: draft").unwrap();
    let schedule_at = source.find("current schedule").unwrap();
    let proposal = Proposal {
        operation_id: "edit-hunks".into(),
        path: relative.into(),
        base_revision: root.read(relative).unwrap().revision,
        profile: PROFILE_VERSION,
        hunks: vec![
            Hunk {
                id: "status".into(),
                edit: SourceEdit {
                    from: status_at,
                    to: status_at + "status: draft".len(),
                    expected: "status: draft".into(),
                    replacement: "status: review".into(),
                },
            },
            Hunk {
                id: "schedule".into(),
                edit: SourceEdit {
                    from: schedule_at,
                    to: schedule_at + "current schedule".len(),
                    expected: "current schedule".into(),
                    replacement: "revised schedule".into(),
                },
            },
        ],
        source_reference: None,
    };
    let apply = |proposal: &Proposal, hunk: &str| {
        let selected = [hunk.to_owned()];
        if let Some(recovered) = root.recover_selected_hunks(proposal, &selected).unwrap() {
            return recovered;
        }
        root.accept_proposal(proposal, &selected).unwrap()
    };
    let first = apply(&proposal, "status");
    let Acceptance::Accepted {
        revision,
        remaining,
        ..
    } = &first
    else {
        panic!("the first hunk should apply");
    };
    let after_status = fs::read(project.root().join("brief.md")).unwrap();
    let after_status_text = std::str::from_utf8(&after_status).unwrap();
    assert!(after_status_text.contains("status: review"));
    assert!(after_status_text.contains("current schedule"));
    assert_eq!(&root.read(relative).unwrap().revision, revision);
    let remaining = remaining.as_ref().expect("the schedule hunk remains");
    assert_eq!(
        remaining
            .hunks
            .iter()
            .map(|hunk| hunk.id.as_str())
            .collect::<Vec<_>>(),
        vec!["schedule"]
    );
    let second = apply(remaining, "schedule");
    let Acceptance::Accepted {
        revision: second_revision,
        remaining: none,
        ..
    } = &second
    else {
        panic!("the second hunk should apply");
    };
    assert!(none.is_none());
    let after_both = fs::read(project.root().join("brief.md")).unwrap();
    let after_both_text = std::str::from_utf8(&after_both).unwrap();
    assert!(after_both_text.contains("status: review"));
    assert!(after_both_text.contains("revised schedule"));
    assert_eq!(&root.read(relative).unwrap().revision, second_revision);
    note_review_decision(
        &history,
        "edit-hunks",
        revision,
        "accepted",
        &["status".into()],
        "root-0/brief.md",
    )
    .unwrap();
    note_review_decision(
        &history,
        "edit-hunks",
        second_revision,
        "rejected",
        &["schedule".into()],
        "root-0/brief.md",
    )
    .unwrap();
    let decisions = history.review_decisions().unwrap();
    assert!(decisions.iter().any(|decision| {
        decision.0 == "edit-hunks" && decision.2 == "accepted" && decision.3 == ["status"]
    }));
    assert!(decisions.iter().any(|decision| {
        decision.0 == "edit-hunks" && decision.2 == "rejected" && decision.3 == ["schedule"]
    }));

    fs::write(project.root().join("extra.md"), "Alpha line.\n").unwrap();
    history.append(owned_message("edit-extra"), None).unwrap();
    let (_, extra_root, extra_relative) = project.workspace.route("root-0/extra.md").unwrap();
    let extra = extra_root.read(extra_relative).unwrap();
    let from = extra.text.as_deref().unwrap().find("Alpha").unwrap();
    let extra_proposal = Proposal {
        operation_id: "edit-extra".into(),
        path: extra_relative.into(),
        base_revision: extra.revision.clone(),
        profile: PROFILE_VERSION,
        hunks: vec![Hunk {
            id: "alpha".into(),
            edit: SourceEdit {
                from,
                to: from + "Alpha".len(),
                expected: "Alpha".into(),
                replacement: "Beta".into(),
            },
        }],
        source_reference: None,
    };
    let saved = if let Some(recovered) = extra_root
        .recover_selected_hunks(&extra_proposal, &["alpha".into()])
        .unwrap()
    {
        recovered
    } else {
        extra_root
            .accept_proposal(&extra_proposal, &["alpha".into()])
            .unwrap()
    };
    let Acceptance::Accepted {
        revision: extra_revision,
        ..
    } = &saved
    else {
        panic!("the extra hunk should apply");
    };
    let extra_bytes = fs::read(project.root().join("extra.md")).unwrap();
    assert_eq!(extra_bytes, b"Beta line.\n");
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        note_review_decision(
            &history,
            "edit-extra",
            extra_revision,
            "accepted",
            &["alpha".into()],
            "root-0/extra.md",
        )
        .is_err()
    );
    drop(window);
    assert!(history.review_state("edit-extra").unwrap().is_none());
    let restarted = project.history();
    recover_review_decisions(&project.workspace, &restarted).unwrap();
    assert_eq!(
        restarted.review_state("edit-extra").unwrap().as_deref(),
        Some("accepted")
    );
    assert_eq!(
        fs::read(project.root().join("extra.md")).unwrap(),
        extra_bytes
    );
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("After the saved edit."),
            &restarted,
        )
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &restarted,
            &AnswerAdapter {
                started: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut conversation, &prepared.id),
        Update::Done { .. }
    ));

    history.append(owned_message("edit-keep"), None).unwrap();
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        note_review_decision(
            &history,
            "edit-keep",
            "rev",
            "rejected",
            &["alpha".into()],
            "root-0/extra.md",
        )
        .is_err()
    );
    drop(window);
    assert!(history.review_state("edit-keep").unwrap().is_none());
    assert_eq!(
        fs::read(project.root().join("extra.md")).unwrap(),
        extra_bytes
    );
    let restarted = project.history();
    recover_review_decisions(&project.workspace, &restarted).unwrap();
    assert_eq!(
        restarted.review_state("edit-keep").unwrap().as_deref(),
        Some("rejected")
    );
    assert_eq!(
        fs::read(project.root().join("extra.md")).unwrap(),
        extra_bytes
    );

    fs::write(project.root().join("extra.md"), "External line.\n").unwrap();
    assert!(
        extra_root
            .recover_selected_hunks(&extra_proposal, &["alpha".into()])
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        extra_root
            .accept_proposal(&extra_proposal, &["alpha".into()])
            .unwrap(),
        Acceptance::Conflict { .. }
    ));
    assert_eq!(
        fs::read(project.root().join("extra.md")).unwrap(),
        b"External line.\n"
    );

    fs::write(project.root().join("notes.md"), "Notes.\n").unwrap();
    history
        .append(owned_message("group-restart"), None)
        .unwrap();
    let brief_now = root.read(relative).unwrap();
    let notes = root.read("notes.md").unwrap();
    let mut grouped = Conversation::default();
    grouped.stage_changeset_for_test(crate::workspace::review::changesets::Group {
        id: "group-restart".into(),
        files: vec![
            crate::workspace::review::changesets::Change {
                path: "root-0/brief.md".into(),
                before: brief_now.text.clone(),
                after: format!("{after_both_text}Grouped.\n"),
                base: Some(brief_now.revision),
                parent: None,
            },
            crate::workspace::review::changesets::Change {
                path: "root-0/notes.md".into(),
                before: notes.text.clone(),
                after: "Grouped notes.\n".into(),
                base: Some(notes.revision),
                parent: None,
            },
        ],
    });
    let window = crate::workspace::context::history::begin_write_faults();
    crate::workspace::context::history::arm_write_fault(0);
    assert!(
        grouped
            .resolve_changeset(
                "group-restart",
                true,
                &project.workspace,
                &project.private,
                &project.temp.join("recovery"),
                &history,
            )
            .is_err()
    );
    drop(window);
    assert!(grouped.owns_changeset("group-restart"));
    let grouped_notes = fs::read(project.root().join("notes.md")).unwrap();
    assert_eq!(grouped_notes, b"Grouped notes.\n");
    let restarted = project.history();
    recover_review_decisions(&project.workspace, &restarted).unwrap();
    assert_eq!(
        restarted.review_state("group-restart").unwrap().as_deref(),
        Some("accepted")
    );
    assert_eq!(
        fs::read(project.root().join("notes.md")).unwrap(),
        grouped_notes
    );
    assert!(
        !grouped.owns_changeset("group-restart")
            || restarted.review_state("group-restart").unwrap().as_deref() == Some("accepted")
    );
}

#[test]
fn review_recovery_survives_a_crash_and_a_failed_publish() {
    if std::env::var("OFFISH_RECOVERY_ROLE").ok().as_deref() == Some("child") {
        let temp = PathBuf::from(std::env::var("OFFISH_RECOVERY_TEMP").unwrap());
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![temp.join("pilot")],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
        let _ = history.stage_review_intent(
            "crashed",
            "base",
            "accepted",
            &["status".into()],
            "root-0/note.md",
        );
        panic!("recovery publish should have exited");
    }
    let project = Project::new();
    let history = project.history();
    history.append(owned_message("kept"), None).unwrap();
    history
        .stage_review_intent("kept", "base", "rejected", &["only".into()], "")
        .unwrap();
    let original = fs::read(project.temp.join("chat/review-recovery-1.json")).unwrap();
    assert!(std::str::from_utf8(&original).unwrap().contains("kept"));
    crate::workspace::context::history::fail_before_recovery_publish();
    let error = history
        .stage_review_intent(
            "torn",
            "base",
            "accepted",
            &["status".into()],
            "root-0/note.md",
        )
        .unwrap_err();
    assert!(error.to_string().contains("could not be saved"), "{error}");
    assert_eq!(
        fs::read(project.temp.join("chat/review-recovery-1.json")).unwrap(),
        original
    );
    assert!(history.review_state("torn").unwrap().is_none());
    fs::write(
        project.temp.join("chat/review-recovery-1.json"),
        b"{\"not\":\"a decision list\"",
    )
    .unwrap();
    assert!(history.pending_reviews().is_err());
    // A valid JSON array with excessive trailing whitespace must still fail
    // the same size check as the writer. Corrupt records stay available.
    let oversized = format!("[]{}", " ".repeat(64 * 1024));
    let recovery = project.temp.join("chat/review-recovery-1.json");
    fs::write(&recovery, &oversized).unwrap();
    assert!(history.pending_reviews().is_err());
    assert_eq!(fs::read_to_string(&recovery).unwrap(), oversized);
    fs::write(project.temp.join("chat/review-recovery-1.json"), &original).unwrap();
    let root_b = project.temp.join("pilot-b");
    fs::create_dir_all(&root_b).unwrap();
    let workspace_b = ActiveWorkspace::open(
        SavedWorkspace {
            id: 2,
            roots: vec![root_b],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &project.temp.join("recovery"),
    );
    HistoryStore::new(&project.temp.join("chat"), &workspace_b)
        .unwrap()
        .append(owned_message("other"), None)
        .unwrap();
    fs::write(
        project.temp.join("chat/review-recovery.json"),
        r#"[{"chat":1,"id":"legacy-kept","hunks":["only"],"revision":"base","state":"rejected","path":""}]"#,
    )
    .unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "agent::tests::review_recovery_survives_a_crash_and_a_failed_publish",
            "--nocapture",
        ])
        .env("OFFISH_RECOVERY_ROLE", "child")
        .env("OFFISH_RECOVERY_EXIT", "1")
        .env("OFFISH_RECOVERY_TEMP", &project.temp)
        .output()
        .unwrap();
    assert_eq!(
        child.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert_eq!(
        fs::read(project.temp.join("chat/review-recovery-1.json")).unwrap(),
        original
    );
    assert!(!std::str::from_utf8(&original).unwrap().contains("crashed"));
    recover_review_decisions(&project.workspace, &history).unwrap();
    assert_eq!(
        history.review_state("kept").unwrap().as_deref(),
        Some("rejected")
    );
    assert!(history.review_state("crashed").unwrap().is_none());
    assert!(history.review_state("legacy-kept").unwrap().is_none());
    assert!(project.temp.join("chat/review-recovery.json").is_file());
}

#[test]
fn review_recovery_stays_in_its_workspace_and_follows_the_commit() {
    use crate::markdown::{PROFILE_VERSION, SourceEdit};
    use crate::workspace::review::{Hunk, Proposal};

    let project = Project::new();
    let history_a = project.history();
    history_a
        .append(owned_message("owned-legacy"), None)
        .unwrap();
    let chat_dir = project.temp.join("chat");
    fs::write(
        chat_dir.join("review-recovery.json"),
        r#"[{"chat":1,"id":"owned-legacy","hunks":["only"],"revision":"base","state":"rejected","path":""}]"#,
    )
    .unwrap();
    let pending = history_a.pending_reviews().unwrap();
    assert!(pending.iter().any(|item| {
        item.id == "owned-legacy" && item.workspace == project.workspace.record.id
    }));
    assert!(!chat_dir.join("review-recovery.json").exists());
    recover_review_decisions(&project.workspace, &history_a).unwrap();
    assert_eq!(
        history_a.review_state("owned-legacy").unwrap().as_deref(),
        Some("rejected")
    );

    let root_b = project.temp.join("pilot-b");
    fs::create_dir_all(root_b.join(".git")).unwrap();
    fs::write(root_b.join("note.md"), "status: draft\n").unwrap();
    let workspace_b = ActiveWorkspace::open(
        SavedWorkspace {
            id: 2,
            roots: vec![root_b.clone()],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &project.temp.join("recovery"),
    );
    let history_b = HistoryStore::new(&chat_dir, &workspace_b).unwrap();
    history_b.append(owned_message("shared"), None).unwrap();
    fs::write(
        chat_dir.join("review-recovery.json"),
        r#"[{"chat":1,"id":"foreign-legacy","hunks":["only"],"revision":"base","state":"rejected","path":""}]"#,
    )
    .unwrap();
    assert!(history_a.pending_reviews().unwrap().is_empty());
    assert!(history_b.pending_reviews().unwrap().is_empty());
    assert!(chat_dir.join("review-recovery.json").is_file());
    recover_review_decisions(&project.workspace, &history_a).unwrap();
    recover_review_decisions(&workspace_b, &history_b).unwrap();
    assert!(history_a.review_state("foreign-legacy").unwrap().is_none());
    assert!(history_b.review_state("foreign-legacy").unwrap().is_none());

    let (_, root, relative) = workspace_b.route("root-0/note.md").unwrap();
    let base = root.read(relative).unwrap().revision;
    let note = Proposal {
        operation_id: "shared".into(),
        path: relative.into(),
        base_revision: base.clone(),
        profile: PROFILE_VERSION,
        hunks: vec![Hunk {
            id: "status".into(),
            edit: SourceEdit {
                from: 0,
                to: "status: draft".len(),
                expected: "status: draft".into(),
                replacement: "status: review".into(),
            },
        }],
        source_reference: None,
    };
    let left = history_a.clone();
    let right = history_b.clone();
    let recorded = std::thread::scope(|scope| {
        let reject = scope.spawn(|| {
            left.stage_review_intent(
                "shared",
                "base",
                "rejected",
                &["status".into()],
                "root-0/note.md",
            )
        });
        let accept = scope.spawn(|| {
            right.stage_review_intent(
                "shared",
                &base,
                "accepted",
                &["status".into()],
                "root-0/note.md",
            )
        });
        (reject.join().unwrap(), accept.join().unwrap())
    });
    recorded.0.unwrap();
    recorded.1.unwrap();
    root.accept_proposal(&note, &["status".into()]).unwrap();
    let committed = fs::read(root_b.join("note.md")).unwrap();
    assert_eq!(committed, b"status: review\n");

    let restarted_a = project.history();
    let restarted_b = HistoryStore::new(&chat_dir, &workspace_b).unwrap();
    recover_review_decisions(&project.workspace, &restarted_a).unwrap();
    recover_review_decisions(&workspace_b, &restarted_b).unwrap();
    assert_eq!(
        restarted_a.review_state("shared").unwrap().as_deref(),
        Some("rejected")
    );
    assert_eq!(
        restarted_b.review_state("shared").unwrap().as_deref(),
        Some("accepted")
    );
    assert_eq!(fs::read(root_b.join("note.md")).unwrap(), committed);
    recover_review_decisions(&workspace_b, &restarted_b).unwrap();
    assert_eq!(fs::read(root_b.join("note.md")).unwrap(), committed);
    assert!(chat_dir.join("review-recovery.json").is_file());
    let owned_recovery = fs::read_to_string(chat_dir.join("review-recovery-1.json"))
        .unwrap_or_default()
        + &fs::read_to_string(chat_dir.join("review-recovery-2.json")).unwrap_or_default();
    assert!(!owned_recovery.contains("foreign-legacy"));

    let (_, brief_root, brief) = project.workspace.route("root-0/brief.md").unwrap();
    let source = brief_root.read(brief).unwrap();
    let text = source.text.clone().unwrap();
    let status_at = text.find("status: draft").unwrap();
    let schedule_at = text.find("current schedule").unwrap();
    let proposal = Proposal {
        operation_id: "edit-order".into(),
        path: brief.into(),
        base_revision: source.revision.clone(),
        profile: PROFILE_VERSION,
        hunks: vec![
            Hunk {
                id: "status".into(),
                edit: SourceEdit {
                    from: status_at,
                    to: status_at + "status: draft".len(),
                    expected: "status: draft".into(),
                    replacement: "status: review".into(),
                },
            },
            Hunk {
                id: "schedule".into(),
                edit: SourceEdit {
                    from: schedule_at,
                    to: schedule_at + "current schedule".len(),
                    expected: "current schedule".into(),
                    replacement: "revised schedule".into(),
                },
            },
        ],
        source_reference: None,
    };
    let before_fault = fs::read(project.root().join("brief.md")).unwrap();
    crate::workspace::context::history::fail_next_recovery_write();
    assert!(
        accept_chat_hunk(
            &history_a,
            brief_root,
            &proposal,
            "status",
            "root-0/brief.md",
        )
        .is_err()
    );
    assert_eq!(
        fs::read(project.root().join("brief.md")).unwrap(),
        before_fault
    );
    assert!(history_a.review_state("edit-order").unwrap().is_none());

    history_a
        .stage_review_intent(
            "intent-only",
            &proposal.base_revision,
            "accepted",
            &["status".into()],
            "root-0/brief.md",
        )
        .unwrap();
    let staged = project.history();
    recover_review_decisions(&project.workspace, &staged).unwrap();
    assert!(staged.review_state("intent-only").unwrap().is_none());
    assert_eq!(
        fs::read(project.root().join("brief.md")).unwrap(),
        before_fault
    );

    history_a
        .stage_review_intent(
            "edit-order",
            &proposal.base_revision,
            "accepted",
            &["status".into()],
            "root-0/brief.md",
        )
        .unwrap();
    let first = brief_root
        .accept_proposal(&proposal, &["status".into()])
        .unwrap();
    let Acceptance::Accepted { remaining, .. } = first else {
        panic!("the status hunk should apply");
    };
    let remaining = remaining.expect("the schedule hunk remains");
    accept_chat_hunk(
        &history_a,
        brief_root,
        &remaining,
        "schedule",
        "root-0/brief.md",
    )
    .unwrap();
    let after_both = fs::read(project.root().join("brief.md")).unwrap();
    let recovered = project.history();
    recover_review_decisions(&project.workspace, &recovered).unwrap();
    let decisions = recovered.review_decisions().unwrap();
    let status = decisions
        .iter()
        .find(|item| item.0 == "edit-order" && item.3 == ["status".to_owned()])
        .expect("earlier hunk");
    assert_eq!(status.1, remaining.base_revision);
    assert_eq!(status.2, "accepted");
    assert_eq!(
        fs::read(project.root().join("brief.md")).unwrap(),
        after_both
    );
    recover_review_decisions(&project.workspace, &recovered).unwrap();
    assert_eq!(
        fs::read(project.root().join("brief.md")).unwrap(),
        after_both
    );

    fs::write(project.root().join("extra.md"), "Alpha.\n").unwrap();
    let (_, extra_root, extra) = project.workspace.route("root-0/extra.md").unwrap();
    let extra_base = extra_root.read(extra).unwrap().revision;
    history_a
        .stage_review_intent(
            "edit-external",
            &extra_base,
            "accepted",
            &["alpha".into()],
            "root-0/extra.md",
        )
        .unwrap();
    fs::write(project.root().join("extra.md"), "External line.\n").unwrap();
    let external = project.history();
    recover_review_decisions(&project.workspace, &external).unwrap();
    assert!(external.review_state("edit-external").unwrap().is_none());
    assert_eq!(
        fs::read(project.root().join("extra.md")).unwrap(),
        b"External line.\n"
    );

    fs::write(project.root().join("left.md"), "Left.\n").unwrap();
    fs::write(project.root().join("right.md"), "Right.\n").unwrap();
    history_a
        .append(owned_message("group-apply"), None)
        .unwrap();
    history_a
        .append(owned_message("group-missing"), None)
        .unwrap();
    let left_doc = brief_root.read("left.md").unwrap();
    let right_doc = brief_root.read("right.md").unwrap();
    let mut grouped = Conversation::default();
    grouped.stage_changeset_for_test(crate::workspace::review::changesets::Group {
        id: "group-apply".into(),
        files: vec![
            crate::workspace::review::changesets::Change {
                path: "root-0/left.md".into(),
                before: left_doc.text.clone(),
                after: "Left grouped.\n".into(),
                base: Some(left_doc.revision),
                parent: None,
            },
            crate::workspace::review::changesets::Change {
                path: "root-0/right.md".into(),
                before: right_doc.text.clone(),
                after: "Right grouped.\n".into(),
                base: Some(right_doc.revision),
                parent: None,
            },
        ],
    });
    crate::workspace::context::history::fail_next_recovery_write();
    assert!(
        grouped
            .resolve_changeset(
                "group-apply",
                true,
                &project.workspace,
                &project.private,
                &project.temp.join("recovery"),
                &history_a,
            )
            .is_err()
    );
    assert_eq!(
        fs::read(project.root().join("left.md")).unwrap(),
        b"Left.\n"
    );
    assert_eq!(
        fs::read(project.root().join("right.md")).unwrap(),
        b"Right.\n"
    );
    assert!(grouped.owns_changeset("group-apply"));
    grouped
        .resolve_changeset(
            "group-apply",
            true,
            &project.workspace,
            &project.private,
            &project.temp.join("recovery"),
            &history_a,
        )
        .unwrap();
    let grouped_left = fs::read(project.root().join("left.md")).unwrap();
    assert_eq!(grouped_left, b"Left grouped.\n");
    history_a
        .stage_review_intent("group-missing", "group", "accepted", &[], "")
        .unwrap();
    let restarted = project.history();
    recover_review_decisions(&project.workspace, &restarted).unwrap();
    assert_eq!(
        restarted.review_state("group-apply").unwrap().as_deref(),
        Some("accepted")
    );
    assert!(restarted.review_state("group-missing").unwrap().is_none());
    assert_eq!(
        fs::read(project.root().join("left.md")).unwrap(),
        grouped_left
    );
    recover_review_decisions(&project.workspace, &restarted).unwrap();
    assert_eq!(
        fs::read(project.root().join("left.md")).unwrap(),
        grouped_left
    );
}

#[cfg(unix)]
#[test]
fn forked_child_does_not_keep_a_released_turn_lease() {
    let project = Project::new();
    let history = project.history();
    let live = history
        .dispatch_turn(Provider::Offline, "", "turn-held", None)
        .unwrap();
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork");
    if pid == 0 {
        let delay = libc::timespec {
            tv_sec: 0,
            tv_nsec: 200_000_000,
        };
        unsafe {
            libc::nanosleep(&delay, std::ptr::null_mut());
            libc::_exit(0);
        }
    }
    drop(live);
    history
        .dispatch_turn(Provider::Offline, "", "turn-after-fork", None)
        .unwrap();
    unsafe {
        let mut status = 0;
        libc::waitpid(pid, &mut status, 0);
    }
}

#[test]
fn parallel_turn_leases_do_not_block_other_histories() {
    let mut threads = Vec::new();
    for _ in 0..8 {
        threads.push(std::thread::spawn(|| {
            let project = Project::new();
            let history = project.history();
            let live = history
                .dispatch_turn(Provider::Offline, "", "turn-live", None)
                .unwrap();
            let competing = history.dispatch_turn(Provider::Offline, "", "turn-other", None);
            assert!(competing.is_err());
            drop(live);
            for index in 0..20 {
                let id = format!("turn-{index:02}");
                let lease = history
                    .dispatch_turn(Provider::Offline, "", &id, None)
                    .unwrap();
                drop(lease);
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn rollback_blocks_chat_creation_that_passed_the_availability_check() {
    if std::env::var_os("OFFISH_CREATE_CHILD").is_some() {
        create_during_rollback();
        return;
    }
    let project = Project::new();
    let history = project.history();
    let before = history.list().unwrap().chats.len();
    let gate = std::sync::Arc::new(crate::workspace::context::history::CatalogPause {
        open: std::sync::Mutex::new(false),
        cv: std::sync::Condvar::new(),
        reached: std::sync::atomic::AtomicBool::new(false),
    });
    let worker_history = project.history();
    let worker_gate = std::sync::Arc::clone(&gate);
    let worker = std::thread::spawn(move || {
        crate::workspace::context::history::pause_before_new_chat(worker_gate);
        worker_history.change(None, crate::workspace::context::history::ChatAction::New)
    });
    while !gate.reached.load(std::sync::atomic::Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let rollback = history.begin_rollback().unwrap();
    {
        let (lock, condition) = (&gate.open, &gate.cv);
        *lock.lock().unwrap() = true;
        condition.notify_all();
    }
    let created = worker.join().unwrap();
    let error = match created {
        Ok(_) => panic!("a chat was created during rollback"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("rolled back"), "{error}");
    assert_eq!(history.list().unwrap().chats.len(), before);
    drop(rollback);

    #[cfg(target_os = "linux")]
    {
        let gate_path = project.temp.join("create-gate");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("agent::tests::rollback_blocks_chat_creation_that_passed_the_availability_check")
            .env("OFFISH_CREATE_CHILD", "1")
            .env("OFFISH_CREATE_TEMP", &project.temp)
            .env("OFFISH_CREATE_GATE", &gate_path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        struct Stop(Option<std::process::Child>);
        impl Drop for Stop {
            fn drop(&mut self) {
                if let Some(mut child) = self.0.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        let mut child = Stop(Some(child));
        let paused = project.temp.join("create-gate.paused");
        for _ in 0..200 {
            if paused.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(paused.exists(), "creation did not reach the catalog gate");
        let rollback = history.begin_rollback().unwrap();
        fs::write(project.temp.join("create-gate.go"), b"1").unwrap();
        let status = child.0.take().unwrap().wait().unwrap();
        assert!(status.success());
        let report = fs::read_to_string(project.temp.join("create-child")).unwrap();
        assert!(report.contains("rolled back"), "{report}");
        assert_eq!(history.list().unwrap().chats.len(), before);
        drop(rollback);
    }
}

fn create_during_rollback() {
    let temp = PathBuf::from(std::env::var("OFFISH_CREATE_TEMP").unwrap());
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![temp.join("pilot")],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &temp.join("recovery"),
    );
    let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
    let error = match history.change(None, crate::workspace::context::history::ChatAction::New) {
        Ok(_) => "created".into(),
        Err(error) => error.to_string(),
    };
    fs::write(temp.join("create-child"), error).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn rollback_drain_keeps_the_worker_lease_when_a_later_tombstone_fails() {
    if std::env::var_os("OFFISH_TOMBSTONE_CHILD").is_some() {
        tombstone_child();
        return;
    }
    let project = Project::new();
    let history = project.history();
    let second = history
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap()
        .active
        .unwrap();
    let release = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    struct Held {
        release: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    }
    struct HeldEvents;
    impl Iterator for HeldEvents {
        type Item = Event;
        fn next(&mut self) -> Option<Event> {
            Some(Event::Pending)
        }
    }
    impl Adapter for Held {
        fn start(&self, _context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let (worker, done) = Worker::pair();
            let release = self.release.clone();
            std::thread::spawn(move || {
                let _done = done;
                let (lock, condition) = &*release;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = condition.wait(open).unwrap();
                }
            });
            publish_worker(worker);
            Box::new(HeldEvents)
        }
    }
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("Hold this worker."),
            &history,
        )
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Held {
                release: release.clone(),
            },
        )
        .unwrap();
    let place = cursor::Place {
        root: history.directory().to_owned(),
        workspace: project.workspace.record.id,
        chat: history.chat_id(),
        generation: history.generation().unwrap(),
    };
    let drain = CursorDrain::start(Some(&mut conversation), place).unwrap();
    let later = cursor::Place {
        root: history.directory().to_owned(),
        workspace: project.workspace.record.id,
        chat: second,
        generation: 0,
    };
    cursor::fail_next_tombstone();
    let failed = CursorDrain::start(None, later);
    assert!(failed.is_err(), "the later tombstone should fail");
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("agent::tests::rollback_drain_keeps_the_worker_lease_when_a_later_tombstone_fails")
        .env("OFFISH_TOMBSTONE_CHILD", "1")
        .env("OFFISH_TOMBSTONE_TEMP", &project.temp)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    struct Stop(Option<std::process::Child>);
    impl Drop for Stop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let mut child = Stop(Some(child));
    let marker = project.temp.join("tombstone-child");
    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let report = fs::read_to_string(&marker).unwrap();
    assert!(
        report.contains("Finish or cancel the active turn first."),
        "{report}"
    );
    {
        let (lock, condition) = &*release;
        *lock.lock().unwrap() = true;
        condition.notify_all();
    }
    drop(drain);
    let status = child.0.take().unwrap().wait().unwrap();
    assert!(status.success());
    history
        .dispatch_turn(Provider::Offline, "", "turn-after-drain", None)
        .unwrap();
}

#[cfg(target_os = "linux")]
fn tombstone_child() {
    let temp = PathBuf::from(std::env::var("OFFISH_TOMBSTONE_TEMP").unwrap());
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![temp.join("pilot")],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &temp.join("recovery"),
    );
    let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &workspace,
            &[],
            plain_request("From the other process."),
            &history,
        )
        .unwrap();
    let error = match conversation.approve_with(
        &prepared.id,
        &workspace,
        &[],
        &history,
        &AnswerAdapter {
            started: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        },
    ) {
        Ok(_) => "started".into(),
        Err(error) => error.to_string(),
    };
    fs::write(temp.join("tombstone-child"), error).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn cancellation_keeps_the_lease_until_the_worker_exits() {
    if std::env::var_os("OFFISH_CANCEL_CHILD").is_some() {
        cancel_child();
        return;
    }
    let project = Project::new();
    let history = project.history();
    let release = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    struct Held {
        started: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        release: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    }
    struct HeldEvents;
    impl Iterator for HeldEvents {
        type Item = Event;
        fn next(&mut self) -> Option<Event> {
            Some(Event::Pending)
        }
    }
    impl Adapter for Held {
        fn start(&self, _context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            self.started
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (worker, done) = Worker::pair();
            let release = self.release.clone();
            std::thread::spawn(move || {
                let _done = done;
                let (lock, condition) = &*release;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = condition.wait(open).unwrap();
                }
            });
            publish_worker(worker);
            Box::new(HeldEvents)
        }
    }
    struct Open(std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
    impl Drop for Open {
        fn drop(&mut self) {
            let (lock, condition) = &*self.0;
            *lock.lock().unwrap() = true;
            condition.notify_all();
        }
    }
    let _open = Open(release.clone());
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("Hold the worker."),
            &history,
        )
        .unwrap();
    let first = prepared.id.clone();
    conversation
        .approve_with(
            &first,
            &project.workspace,
            &project.private,
            &history,
            &Held {
                started: started.clone(),
                release: release.clone(),
            },
        )
        .unwrap();
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
    let CancelStart::Draining(drain) = conversation.begin_cancel(&first, &history).unwrap() else {
        panic!("the running turn should drain");
    };
    let again = conversation
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("Send again immediately."),
            &history,
        )
        .unwrap();
    let error = match conversation.approve_with(
        &again.id,
        &project.workspace,
        &project.private,
        &history,
        &Held {
            started: started.clone(),
            release: release.clone(),
        },
    ) {
        Ok(_) => panic!("a second provider call started before the worker exited"),
        Err(error) => error,
    };
    assert!(
        error
            .to_string()
            .contains("Finish or cancel the active turn first.")
    );
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);

    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("agent::tests::cancellation_keeps_the_lease_until_the_worker_exits")
        .env("OFFISH_CANCEL_CHILD", "send")
        .env("OFFISH_CANCEL_TEMP", &project.temp)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    struct Stop(Option<std::process::Child>);
    impl Drop for Stop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let mut child = Stop(Some(child));
    let marker = project.temp.join("cancel-child");
    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let report = fs::read_to_string(&marker).unwrap();
    assert!(
        report.contains("Finish or cancel the active turn first."),
        "{report}"
    );
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
    if let Some(mut process) = child.0.take() {
        let _ = process.wait();
    }

    {
        let (lock, condition) = &*release;
        *lock.lock().unwrap() = true;
        condition.notify_all();
    }
    let cancelled = drain.finish(&history).unwrap().unwrap();
    assert!(matches!(cancelled.outcome, Outcome::Cancelled));
    assert!(!cancelled.shareable);
    let restarted = project.history();
    assert!(matches!(
        restarted.load().unwrap()[0].outcome,
        Outcome::Cancelled
    ));
    assert!(!restarted.load().unwrap()[0].shareable);
    assert!(restarted.followup().unwrap().1.is_empty());
    assert!(
        restarted
            .dispatch_turn(Provider::Offline, "", &first, None)
            .is_err()
    );
    let mut resumed = Conversation::default();
    let next = resumed
        .prepare_in_chat(
            &project.workspace,
            &project.private,
            plain_request("After the worker exited."),
            &restarted,
        )
        .unwrap();
    resumed
        .approve_with(
            &next.id,
            &project.workspace,
            &project.private,
            &restarted,
            &AnswerAdapter {
                started: started.clone(),
            },
        )
        .unwrap();
    assert!(matches!(
        project.poll(&mut resumed, &next.id),
        Update::Done { .. }
    ));
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[cfg(target_os = "linux")]
fn cancel_child() {
    let temp = PathBuf::from(std::env::var("OFFISH_CANCEL_TEMP").unwrap());
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![temp.join("pilot")],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &temp.join("recovery"),
    );
    let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare_in_chat(
            &workspace,
            &[],
            plain_request("From the other process."),
            &history,
        )
        .unwrap();
    let error = match conversation.approve_with(
        &prepared.id,
        &workspace,
        &[],
        &history,
        &AnswerAdapter {
            started: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        },
    ) {
        Ok(_) => "started".into(),
        Err(error) => error.to_string(),
    };
    fs::write(temp.join("cancel-child"), error).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn rollback_excludes_sends_and_new_chats_until_cleanup_commits() {
    if std::env::var_os("OFFISH_ROLLBACK_CHILD").is_some() {
        rollback_child();
        return;
    }
    let project = Project::new();
    let history = project.history();
    let lease = history
        .dispatch_turn(Provider::Offline, "", "turn-one", None)
        .unwrap();
    history
        .note_provider_handle(
            Provider::Offline,
            "",
            history.generation().unwrap(),
            "turn-one",
            "sess-alpha",
        )
        .unwrap();
    drop(lease);
    let before = history.generation().unwrap();
    let guard = history.begin_rollback().unwrap();
    let blocked = match history.dispatch_turn(Provider::Offline, "", "turn-two", None) {
        Ok(_) => panic!("a send started during rollback"),
        Err(error) => error,
    };
    assert!(
        blocked
            .to_string()
            .contains("Provider sessions are being rolled back.")
    );
    let created = match history.change(None, crate::workspace::context::history::ChatAction::New) {
        Ok(_) => panic!("a chat was created during rollback"),
        Err(error) => error,
    };
    assert!(
        created
            .to_string()
            .contains("Provider sessions are being rolled back.")
    );
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("agent::tests::rollback_excludes_sends_and_new_chats_until_cleanup_commits")
        .env("OFFISH_ROLLBACK_CHILD", "send")
        .env("OFFISH_ROLLBACK_TEMP", &project.temp)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    struct Stop(Option<std::process::Child>);
    impl Drop for Stop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let mut child = Stop(Some(child));
    let marker = project.temp.join("rollback-child");
    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let report = fs::read_to_string(&marker).unwrap();
    assert!(
        report.contains("Provider sessions are being rolled back."),
        "{report}"
    );
    if let Some(mut process) = child.0.take() {
        let _ = process.wait();
    }
    cursor::fail_next_binding_removal();
    let failed = complete_provider_rollback(&project.workspace, &history, &guard).unwrap_err();
    assert!(failed.to_string().contains("could not be removed"));
    assert_eq!(history.generation().unwrap(), before);
    complete_provider_rollback(&project.workspace, &history, &guard).unwrap();
    drop(guard);
    assert!(history.generation().unwrap() > before);
    let restarted = project.history();
    assert!(matches!(
        restarted.session_resume(Provider::Offline, "").unwrap(),
        crate::workspace::context::history::SessionResume::Fresh
    ));
    assert!(
        restarted
            .dispatch_turn(Provider::Offline, "", "turn-one", None)
            .is_err()
    );
    restarted
        .change(None, crate::workspace::context::history::ChatAction::New)
        .unwrap();
}

#[cfg(target_os = "linux")]
fn rollback_child() {
    let temp = PathBuf::from(std::env::var("OFFISH_ROLLBACK_TEMP").unwrap());
    let workspace = ActiveWorkspace::open(
        SavedWorkspace {
            id: 1,
            roots: vec![temp.join("pilot")],
            custom_name: None,
            retired_root_ids: Default::default(),
            open_documents: Vec::new(),
            active_document: None,
        },
        &temp.join("recovery"),
    );
    let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
    let send = match history.dispatch_turn(Provider::Offline, "", "turn-child", None) {
        Ok(_) => "started".into(),
        Err(error) => error.to_string(),
    };
    let created = match history.change(None, crate::workspace::context::history::ChatAction::New) {
        Ok(_) => "created".into(),
        Err(error) => error.to_string(),
    };
    fs::write(temp.join("rollback-child"), format!("{send}\n{created}")).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "uses the signed-in Cursor account and sends synthetic prompts"]
fn signed_in_cursor_session_routes() {
    const RUN: &str = "OFFISH_TEST_LIVE_CURSOR";
    const CHILD: &str = "OFFISH_TEST_CURSOR_RESTART_ROOT";
    assert_eq!(std::env::var(RUN).as_deref(), Ok("1"));
    if let Some(path) = std::env::var_os(CHILD) {
        let temp = PathBuf::from(path);
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 1,
                roots: vec![temp.join("pilot")],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let history = HistoryStore::new(&temp.join("chat"), &workspace).unwrap();
        let cursor = cursor::auth::AccountStore::new(temp.join("cursor"));
        let send = |chat: u32, mut request: Request| {
            let history = history.clone().for_chat(chat);
            let mut conversation = Conversation::default();
            request.provider = Provider::Cursor;
            let turn = send_mediated_cursor(
                &mut conversation,
                &workspace,
                &[],
                request,
                &history,
                &cursor,
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(125);
            loop {
                match conversation
                    .poll(&turn.id, &workspace, &[], &history)
                    .unwrap()
                {
                    Update::Waiting | Update::Delta { .. }
                        if std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    Update::Done {
                        message, staged, ..
                    } => return (message.answer, staged),
                    Update::Failed { error, .. } => panic!("Cursor turn failed: {error}"),
                    _ => panic!("Cursor turn did not complete"),
                }
            }
        };
        let ask = |chat, prompt| send(chat, plain_request(prompt)).0;
        if history.load().unwrap().is_empty() {
            ask(
                1,
                "Remember the synthetic validation word LANTERN-QUARTZ. Reply only OK.",
            );
        } else {
            assert!(
                ask(1, "What exact validation word did I ask you to remember?")
                    .contains("LANTERN-QUARTZ")
            );
            history
                .change(None, crate::workspace::context::history::ChatAction::New)
                .unwrap();
            assert!(
                ask(
                    2,
                    "What exact validation word did I ask you to remember? If none, reply UNKNOWN."
                )
                .contains("UNKNOWN")
            );
            let path = "root-0/validation.md";
            let (_, root, relative) = workspace.route(path).unwrap();
            let original = "# Synthetic draft\n";
            fs::write(temp.join("pilot/validation.md"), original).unwrap();
            for (heading, accept) in [("Rejected draft", false), ("Accepted draft", true)] {
                let mut request = plain_request(&format!(
                    "Replace the entire document with the Markdown heading: # {heading}"
                ));
                request.mode = Mode::Edit;
                request.selection = Some(Selection {
                    path: path.into(),
                    base: Some(root.read(relative).unwrap().revision),
                    from: None,
                    to: None,
                });
                let (_, Some(Staged::Edit { proposal, .. })) = send(1, request) else {
                    panic!("Cursor did not stage a single-file edit");
                };
                assert_eq!(root.read(relative).unwrap().text.as_deref(), Some(original));
                let hunk = &proposal.hunks[0].id;
                if accept {
                    assert!(matches!(
                        accept_chat_hunk(&history, root, &proposal, hunk, path).unwrap(),
                        Acceptance::Accepted { .. }
                    ));
                    assert!(root.read(relative).unwrap().text.unwrap().contains(heading));
                } else {
                    note_review_decision(
                        &history,
                        &proposal.operation_id,
                        &proposal.base_revision,
                        "rejected",
                        std::slice::from_ref(hunk),
                        path,
                    )
                    .unwrap();
                    assert_eq!(root.read(relative).unwrap().text.as_deref(), Some(original));
                }
            }
        }
        return;
    }
    let project = Project::new();
    for _ in 0..2 {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "agent::tests::signed_in_cursor_session_routes",
            ])
            .env(CHILD, &project.temp)
            .env_remove("OFFISH_CURSOR_BINARY")
            .env_remove("OFFISH_CURSOR_FIXTURE_TOKEN")
            .status()
            .unwrap();
        assert!(result.success(), "signed-in Cursor process failed");
    }
    let debug = fs::read_to_string(
        project
            .history()
            .directory()
            .join("provider-sessions.debug.ndjson"),
    )
    .unwrap();
    let events: Vec<serde_json::Value> = debug
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let launches: Vec<_> = events
        .iter()
        .filter(|row| row["event"] == "launched")
        .collect();
    assert_eq!(launches.len(), 5);
    assert_eq!(launches[0]["route"], "fresh");
    assert_eq!(launches[1]["route"], "resume");
    assert!(launches[1]["history_entries"].is_null());
    assert_eq!(launches[2]["route"], "fresh");
    assert_eq!(launches[2]["history_entries"], 0);
    assert!(
        launches[3..]
            .iter()
            .all(|row| row["route"] == "resume" && row["history_entries"].is_null())
    );
    for launch in launches {
        assert!(
            events
                .iter()
                .any(|row| row["attempt"] == launch["attempt"] && row["event"] == "reply_ready")
        );
        println!("Cursor validation: {launch}");
    }
}

#[test]
fn production_codex_binding_reopens_retires_and_resets() {
    struct NativeAdapter {
        expect: Option<&'static str>,
        fail: bool,
    }

    impl Adapter for NativeAdapter {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let session = context
                .state::<codex::DispatchState>()
                .unwrap()
                .session
                .as_ref()
                .unwrap();
            assert_eq!(session.handle.as_deref(), self.expect);
            let canary = session.state_dir.join("synthetic-rollout");
            if self.expect.is_some() {
                assert!(canary.is_file());
            } else {
                assert!(!canary.exists());
            }
            fs::write(canary, b"synthetic").unwrap();
            let events = if self.fail {
                vec![Event::Failed("simulated failure".into())]
            } else {
                vec![
                    Event::Bound(self.expect.unwrap_or("production-thread").into()),
                    Event::Answer("Synthetic answer".into()),
                    Event::Complete,
                ]
            };
            Box::new(events.into_iter())
        }
    }

    let project = Project::new();
    let send = |history: &HistoryStore, expect, fail| {
        let mut conversation = Conversation::default();
        let mut request = plain_request("Synthetic Codex request.");
        request.provider = Provider::Codex;
        let prepared = conversation
            .prepare_in_chat_with_policy(
                &project.workspace,
                &project.private,
                request,
                history,
                None,
                true,
                Some("account-a"),
            )
            .unwrap();
        assert!(prepared.followup.is_empty());
        conversation
            .approve_with(
                &prepared.id,
                &project.workspace,
                &project.private,
                history,
                &NativeAdapter { expect, fail },
            )
            .unwrap();
        conversation
            .poll(&prepared.id, &project.workspace, &project.private, history)
            .unwrap()
    };

    let history = project.history();
    assert!(matches!(send(&history, None, false), Update::Done { .. }));
    let reopened = project.history();
    assert!(matches!(
        send(&reopened, Some("production-thread"), false),
        Update::Done { .. }
    ));
    let generation = reopened.generation().unwrap();
    assert!(matches!(
        send(&reopened, Some("production-thread"), true),
        Update::Failed { .. }
    ));
    assert!(reopened.generation().unwrap() > generation);
    assert!(matches!(send(&reopened, None, false), Update::Done { .. }));
    rollback_provider_sessions(&project.workspace, &reopened).unwrap();
    assert_eq!(reopened.load().unwrap().len(), 4);
    assert!(!reopened.directory().join("codex-bindings/1/1").exists());
    assert!(matches!(send(&reopened, None, false), Update::Done { .. }));
    reopened
        .clear_at_generation(reopened.generation().unwrap())
        .unwrap();
    assert!(reopened.load().unwrap().is_empty());
    assert!(!reopened.directory().join("codex-bindings/1/1").exists());
}

#[test]
fn ephemeral_pdf_dispatch_preserves_the_ordinary_codex_thread() {
    let project = Project::new();
    let history = project.history();
    let account = "native:fixture-account";
    let (generation, _) = history
        .workspace_followup(Provider::Codex, Some(account))
        .unwrap();
    let lease = history
        .dispatch_turn(Provider::Codex, account, "ordinary", Some(generation))
        .unwrap();
    let mut ordinary = owned_message("ordinary");
    ordinary.provider = Provider::Codex;
    history.append(ordinary.clone(), Some(generation)).unwrap();
    history
        .note_provider_handle(
            Provider::Codex,
            account,
            generation,
            "ordinary",
            "saved-thread",
        )
        .unwrap();
    ordinary.outcome = Outcome::Complete;
    history.finish_turn(&ordinary, false).unwrap();
    drop(lease);

    for (id, outcome) in [
        ("pdf-completed", Some(Outcome::Complete)),
        ("pdf-cancelled", Some(Outcome::Cancelled)),
        ("pdf-interrupted", None),
    ] {
        let lease = history
            .dispatch_ephemeral_turn(Provider::Codex, account, id, Some(generation))
            .unwrap();
        let mut message = owned_message(id);
        message.provider = Provider::Codex;
        message.shareable = false;
        message.outcome = Outcome::Interrupted;
        message.answer = "PRIVATE-PDF-ANSWER".into();
        history.append(message.clone(), Some(generation)).unwrap();
        assert!(
            history
                .dispatched_session_handle(Provider::Codex, account, id, generation)
                .is_err()
        );
        if let Some(outcome) = outcome {
            message.outcome = outcome;
            history.finish_turn(&message, false).unwrap();
        }
        drop(lease);
    }

    let reopened = project.history();
    reopened.reconcile_interrupted().unwrap();
    let (actual_generation, followup) = reopened
        .workspace_followup(Provider::Codex, Some(account))
        .unwrap();
    assert_eq!(actual_generation, generation);
    assert!(
        followup
            .iter()
            .all(|turn| !turn.answer.contains("PRIVATE-PDF-ANSWER"))
    );
    let _lease = reopened
        .dispatch_turn(Provider::Codex, account, "followup", Some(generation))
        .unwrap();
    assert_eq!(
        reopened
            .dispatched_session_handle(Provider::Codex, account, "followup", actual_generation)
            .unwrap()
            .as_deref(),
        Some("saved-thread")
    );
    assert!(
        reopened
            .load()
            .unwrap()
            .iter()
            .any(|message| message.id == "pdf-interrupted"
                && matches!(message.outcome, Outcome::Interrupted))
    );
}

#[test]
fn cursor_rollout_preserves_eligible_legacy_binding_then_enforces_account_switch() {
    let project = Project::new();
    let history = project.history();
    let (generation, _) = history.workspace_followup(Provider::Cursor, None).unwrap();
    let lease = history
        .dispatch_turn(Provider::Cursor, "alpha", "legacy", Some(generation))
        .unwrap();
    let mut message = owned_message("legacy");
    message.provider = Provider::Cursor;
    history.append(message.clone(), Some(generation)).unwrap();
    history
        .note_provider_handle(
            Provider::Cursor,
            "alpha",
            generation,
            "legacy",
            "original-handle",
        )
        .unwrap();
    message.outcome = Outcome::Complete;
    history.finish_turn(&message, false).unwrap();
    drop(lease);

    let (migrated, replay) = history
        .workspace_followup(Provider::Cursor, Some("alpha"))
        .unwrap();
    assert_eq!(migrated, generation);
    assert!(replay.is_empty());
    assert!(matches!(
        history.session_resume(Provider::Cursor, "alpha").unwrap(),
        crate::workspace::context::history::SessionResume::Continue
    ));
    let (switched, _) = history
        .workspace_followup(Provider::Cursor, Some("beta"))
        .unwrap();
    assert!(switched > migrated);
    let (back, _) = history
        .workspace_followup(Provider::Cursor, Some("alpha"))
        .unwrap();
    assert!(back > switched);
    assert!(matches!(
        history.session_resume(Provider::Cursor, "alpha").unwrap(),
        crate::workspace::context::history::SessionResume::Fresh
    ));
}

#[cfg(target_os = "linux")]
fn write_pdf_bundle_in_project(project: &Project, folder: &str) -> (String, Vec<u8>) {
    let stream1 = "BT\n/F1 12 Tf\n1 0 0 1 72 720 Tm\n(Page one text) Tj\nET\n";
    let stream2 = "BT\n/F1 12 Tf\n1 0 0 1 72 720 Tm\n(Page two text) Tj\nET\n";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 2 /Kids [3 0 R 5 0 R] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream1}endstream", stream1.len()),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream2}endstream", stream2.len()),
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

    let bundle = project.root().join(folder);
    fs::create_dir_all(bundle.join("source")).unwrap();
    let md_path = bundle.join(format!("{folder}.md"));
    fs::write(
        &md_path,
        "# Page 1\n\nPage one untouched.\n\n# Page 2\n\n> Reading order on page 2 is uncertain: Inter-word gaps overlap.\n\nGarbled page two.\n",
    )
    .unwrap();
    fs::write(bundle.join("source/source.pdf"), &pdf_bytes).unwrap();
    let digest = crate::converter::sha256(&pdf_bytes);
    fs::write(
        bundle.join("source/import-report.md"),
        format!(
            "# Import report\n\nSource SHA-256: `{digest}`\n\nConverter: Poppler\n\nThe original PDF was left in place. This folder contains a byte copy at `source.pdf`.\n\n## Pages\n\n- Page 1: embedded text.\n- Page 2: embedded text. Reading order on page 2 is uncertain: Inter-word gaps overlap.\n"
        ),
    )
    .unwrap();
    (format!("root-0/{folder}/{folder}.md"), pdf_bytes)
}

#[cfg(target_os = "linux")]
fn pdf_request_from_preview(project: &Project, path: &str, page: u32) -> PdfCorrectionRequest {
    let resolved =
        crate::pdf::resolve_pdf_page(&project.workspace, &project.private, path, None, page)
            .unwrap();
    PdfCorrectionRequest {
        path: path.into(),
        base: resolved.base_revision,
        page,
        source_path: resolved.reference.source_path,
        source_sha256: resolved.reference.source_sha256,
    }
}

#[cfg(target_os = "linux")]
#[test]
fn pdf_correction_end_to_end_stages_host_provenance_accepts_checkpoint_and_restores() {
    struct PdfStubAdapter {
        replacement: Option<String>,
        out_of_range: bool,
        saw_page_only: Arc<std::sync::atomic::AtomicBool>,
    }
    impl Adapter for PdfStubAdapter {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let selection = context.selection.expect("pdf page selection");
            let pdf_page = context.pdf_page.as_ref().expect("pdf page turn");
            assert_eq!(pdf_page.page, 2);
            assert_eq!(pdf_page.page_count, 2);
            assert!(context.research.is_none());
            assert!(context.followup.is_empty());
            assert!(context.files.is_empty());
            assert_eq!(selection.text, "Garbled page two.\n");
            assert!(!selection.text.contains("Page one untouched"));
            self.saw_page_only.store(true, Ordering::Release);

            let mut events = vec![
                Event::PdfPageImage {
                    bytes: b"\x89PNG\r\n\x1a\nfake".to_vec(),
                    width: 400,
                    height: 600,
                },
                Event::Answer("Corrected page 2.".into()),
            ];
            if let Some(replacement) = &self.replacement {
                let from = if self.out_of_range {
                    selection.from.saturating_sub(4)
                } else {
                    selection.from
                };
                events.push(Event::Candidate(SourceEdit {
                    from,
                    to: selection.to,
                    expected: selection.text.clone(),
                    replacement: replacement.clone(),
                }));
            } else {
                events.push(Event::Complete);
            }
            Box::new(events.into_iter())
        }
    }

    let project = Project::new();
    let history = project.history();
    let (routed, pdf_bytes) = write_pdf_bundle_in_project(&project, "pdfdoc");
    let (_, root, relative) = project.workspace.route(&routed).unwrap();
    let original_doc = root.read(relative).unwrap();
    let mut conversation = Conversation::default();

    let saw = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let request = Request {
        provider: Provider::Codex,
        prompt: "Fix page 2 reading order.".into(),
        selection: None,
        folder: None,
        mode: Mode::Edit,
        settings: crate::agent::provider::Settings::default(),
        mentions: Vec::new(),
        inline: Vec::new(),
        review: Vec::new(),
        research: None,
        pdf_correction: Some(pdf_request_from_preview(&project, &routed, 2)),
        ordinary_workspace: false,
        resolved_route: None,
    };
    let prepared = conversation
        .prepare_in_chat(&project.workspace, &project.private, request, &history)
        .unwrap();
    assert!(prepared.pdf_source.is_some());
    assert!(prepared.followup.is_empty());

    let adapter = PdfStubAdapter {
        replacement: Some("Corrected page two.\n".into()),
        out_of_range: false,
        saw_page_only: Arc::clone(&saw),
    };
    let message = conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &adapter,
        )
        .unwrap();
    assert!(saw.load(Ordering::Acquire));

    let proposal = loop {
        match conversation
            .poll(&message.id, &project.workspace, &project.private, &history)
            .unwrap()
        {
            Update::Waiting | Update::Delta { .. } => continue,
            Update::Done {
                staged: Some(Staged::Edit { proposal, .. }),
                ..
            } => break proposal,
            _ => panic!("expected staged PDF edit"),
        }
    };
    let source_ref = proposal.source_reference.clone().expect("host provenance");
    assert_eq!(source_ref.page, 2);
    assert_eq!(proposal.hunks.len(), 1);
    assert!(
        conversation
            .staged_pdf_review(&proposal.operation_id)
            .is_some()
    );

    // Stripped or forged provenance must be rejected
    let mut stripped = Proposal {
        operation_id: proposal.operation_id.clone(),
        path: proposal.path.clone(),
        base_revision: proposal.base_revision.clone(),
        profile: proposal.profile,
        hunks: vec![Hunk {
            id: proposal.hunks[0].id.clone(),
            edit: proposal.hunks[0].edit.clone(),
        }],
        source_reference: None,
    };
    assert!(
        conversation
            .verify_pdf_acceptance(&project.workspace, &project.private, &routed, &stripped)
            .is_err()
    );
    stripped.source_reference = Some(SourceReference {
        page: 1,
        ..source_ref.clone()
    });
    assert!(
        conversation
            .verify_pdf_acceptance(&project.workspace, &project.private, &routed, &stripped)
            .is_err()
    );

    // Valid provenance passes and accepts through existing checkpoint flow
    assert_eq!(
        conversation
            .verify_pdf_acceptance(&project.workspace, &project.private, &routed, &proposal)
            .unwrap(),
        Some(crate::pdf::ProvenanceCheck::Valid)
    );
    let accepted =
        accept_chat_hunk(&history, root, &proposal, &proposal.hunks[0].id, &routed).unwrap();
    let crate::workspace::review::Acceptance::Accepted {
        revision,
        checkpoint_id,
        ..
    } = accepted
    else {
        panic!("expected accepted PDF correction");
    };
    let updated = root.read(relative).unwrap().text.unwrap();
    assert_eq!(
        updated,
        "# Page 1\n\nPage one untouched.\n\n# Page 2\n\n> Reading order on page 2 is uncertain: Inter-word gaps overlap.\n\nCorrected page two.\n"
    );
    assert_eq!(
        fs::read(project.root().join("pdfdoc/source/source.pdf")).unwrap(),
        pdf_bytes
    );

    // Checkpoint restore brings back the exact pre-correction Markdown
    let restored = root
        .restore_checkpoint(relative, &revision, checkpoint_id)
        .unwrap();
    assert!(matches!(restored, crate::workspace::Save::Saved { .. }));
    assert_eq!(root.read(relative).unwrap().text, original_doc.text);
}

#[cfg(target_os = "linux")]
#[test]
fn pdf_correction_rejects_out_of_range_structural_tampered_and_keeps_noop_unstaged() {
    struct FixedAdapter(Option<(bool, String)>);
    impl Adapter for FixedAdapter {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let selection = context.selection.unwrap();
            let mut events = vec![Event::Answer("Checked page 2.".into())];
            match &self.0 {
                Some((out_of_range, replacement)) => {
                    let from = if *out_of_range {
                        selection.from.saturating_sub(3)
                    } else {
                        selection.from
                    };
                    events.push(Event::Candidate(SourceEdit {
                        from,
                        to: selection.to,
                        expected: selection.text.clone(),
                        replacement: replacement.clone(),
                    }));
                }
                None => events.push(Event::Complete),
            }
            Box::new(events.into_iter())
        }
    }

    let project = Project::new();
    let history = project.history();
    let (routed, pdf_bytes) = write_pdf_bundle_in_project(&project, "pdfguard");
    let (_, root, relative) = project.workspace.route(&routed).unwrap();
    let original = root.read(relative).unwrap();
    let mut conversation = Conversation::default();

    // Reject non-Codex provider and Ask mode
    let non_codex = Request {
        provider: Provider::Offline,
        prompt: "Fix".into(),
        selection: None,
        folder: None,
        mode: Mode::Edit,
        settings: crate::agent::provider::Settings::default(),
        mentions: Vec::new(),
        inline: Vec::new(),
        review: Vec::new(),
        research: None,
        pdf_correction: Some(pdf_request_from_preview(&project, &routed, 2)),
        ordinary_workspace: false,
        resolved_route: None,
    };
    assert!(
        conversation
            .prepare_in_chat(&project.workspace, &project.private, non_codex, &history)
            .is_err()
    );

    let mk_req = || Request {
        provider: Provider::Codex,
        prompt: "Fix page 2.".into(),
        selection: None,
        folder: None,
        mode: Mode::Edit,
        settings: crate::agent::provider::Settings::default(),
        mentions: Vec::new(),
        inline: Vec::new(),
        review: Vec::new(),
        research: None,
        pdf_correction: Some(pdf_request_from_preview(&project, &routed, 2)),
        ordinary_workspace: false,
        resolved_route: None,
    };

    // Out-of-range edit fails cleanly
    let prep = conversation
        .prepare_in_chat(&project.workspace, &project.private, mk_req(), &history)
        .unwrap();
    let msg = conversation
        .approve_with(
            &prep.id,
            &project.workspace,
            &project.private,
            &history,
            &FixedAdapter(Some((true, "Fixed.\n".into()))),
        )
        .unwrap();
    assert!(matches!(
        conversation
            .poll(&msg.id, &project.workspace, &project.private, &history)
            .unwrap(),
        Update::Failed { .. }
    ));

    // Structural # Page injection fails cleanly
    let prep = conversation
        .prepare_in_chat(&project.workspace, &project.private, mk_req(), &history)
        .unwrap();
    let msg = conversation
        .approve_with(
            &prep.id,
            &project.workspace,
            &project.private,
            &history,
            &FixedAdapter(Some((false, "# Page 9\n\nInjected.\n".into()))),
        )
        .unwrap();
    assert!(matches!(
        conversation
            .poll(&msg.id, &project.workspace, &project.private, &history)
            .unwrap(),
        Update::Failed { .. }
    ));

    // No-op / unchanged body completes with no staged edit
    let prep = conversation
        .prepare_in_chat(&project.workspace, &project.private, mk_req(), &history)
        .unwrap();
    let msg = conversation
        .approve_with(
            &prep.id,
            &project.workspace,
            &project.private,
            &history,
            &FixedAdapter(Some((false, "Garbled page two.\n".into()))),
        )
        .unwrap();
    assert!(matches!(
        conversation
            .poll(&msg.id, &project.workspace, &project.private, &history)
            .unwrap(),
        Update::Done {
            staged: None,
            message: Message {
                outcome: Outcome::Complete,
                ..
            },
            ..
        }
    ));

    // Unreadable / unable-to-correct completes with no staged edit
    let prep = conversation
        .prepare_in_chat(&project.workspace, &project.private, mk_req(), &history)
        .unwrap();
    let msg = conversation
        .approve_with(
            &prep.id,
            &project.workspace,
            &project.private,
            &history,
            &FixedAdapter(None),
        )
        .unwrap();
    assert!(matches!(
        conversation
            .poll(&msg.id, &project.workspace, &project.private, &history)
            .unwrap(),
        Update::Done {
            staged: None,
            message: Message {
                outcome: Outcome::Complete,
                ..
            },
            ..
        }
    ));

    // Tampered PDF after staging fails provenance verification
    let prep = conversation
        .prepare_in_chat(&project.workspace, &project.private, mk_req(), &history)
        .unwrap();
    let msg = conversation
        .approve_with(
            &prep.id,
            &project.workspace,
            &project.private,
            &history,
            &FixedAdapter(Some((false, "Clean page two.\n".into()))),
        )
        .unwrap();
    let Update::Done {
        staged: Some(Staged::Edit { proposal, .. }),
        ..
    } = conversation
        .poll(&msg.id, &project.workspace, &project.private, &history)
        .unwrap()
    else {
        panic!("expected staged edit");
    };
    let request_from_old_preview = mk_req();
    let source_dir = project.root().join("pdfguard/source");
    let mut replacement_pdf = pdf_bytes.clone();
    replacement_pdf.push(b'\n');
    fs::write(source_dir.join("source.pdf"), &replacement_pdf).unwrap();
    assert!(
        conversation
            .verify_pdf_acceptance(&project.workspace, &project.private, &routed, &proposal)
            .is_err()
    );
    assert_eq!(root.read(relative).unwrap().text, original.text);
    let report_path = source_dir.join("import-report.md");
    let report = fs::read_to_string(&report_path).unwrap().replace(
        &crate::converter::sha256(&pdf_bytes),
        &crate::converter::sha256(&replacement_pdf),
    );
    fs::write(report_path, report).unwrap();
    assert_eq!(root.read(relative).unwrap().revision, original.revision);
    let Err(err) = conversation.prepare_in_chat(
        &project.workspace,
        &project.private,
        request_from_old_preview,
        &history,
    ) else {
        panic!("a replaced PDF was accepted using the old preview");
    };
    assert!(
        err.to_string().contains("changed since the page preview"),
        "{err}"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "P3-T05 signed-in end-to-end mixed PDF correction case on Omarchy"]
fn p3_t05_signed_in_mixed_pdf_correction_reject_accept_restore() {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap().join(".local/share"));
    let codex_accounts = codex::auth::AccountStore::new(data.join("org.offish.desktop/siwc"));
    let cursor_accounts = cursor::auth::AccountStore::new(data.join("org.offish.desktop/cursor"));
    let catalog = serde_json::to_value(codex::models(&codex_accounts).unwrap()).unwrap();
    let model = catalog["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["image_input"] == serde_json::Value::Bool(true))
        .map(|entry| entry["model"].as_str().unwrap().to_owned())
        .expect("signed-in account should expose an image-capable Codex model");

    let pdf_bytes = crate::pdf::mixed_fixture_for_test().unwrap();
    let project = Project::new();
    let source_path = project.root().join("mixed.pdf");
    fs::write(&source_path, &pdf_bytes).unwrap();
    let (_, root, _) = project.workspace.route("root-0/brief.md").unwrap();
    let imported = crate::pdf::import_pdf_between(
        root,
        "mixed.pdf",
        root,
        "",
        "mixed",
        &crate::converter::ImportControl::labelled("PDF import"),
    )
    .unwrap();
    let routed = format!("root-0/{}", imported.markdown_path);
    let (_, _, relative) = project.workspace.route(&routed).unwrap();
    let original_md = fs::read(project.root().join(&imported.markdown_path)).unwrap();
    let original_copy = fs::read(project.root().join("mixed/source/source.pdf")).unwrap();
    let original_report = fs::read(project.root().join("mixed/source/import-report.md")).unwrap();
    assert_eq!(original_copy, pdf_bytes);

    let inspection = crate::pdf::inspect_derivative(&project.workspace, &project.private, &routed);
    assert!(inspection.recognized && inspection.valid, "{inspection:?}");
    assert_eq!(inspection.pages.len(), 4);
    assert!(
        inspection.pages[2].flagged,
        "page 3 should be flagged two-column"
    );
    assert!(
        !inspection.pages[3].flagged,
        "page 4 single-column control unflagged"
    );

    let history = project.history();
    let mut conversation = Conversation::default();
    let run_turn = |conversation: &mut Conversation, decision: &str| {
        let request = Request {
            provider: Provider::Codex,
            prompt: "Restore the two-column reading order on page 3 using the page image: put the entire left column first, then the entire right column.".into(),
            selection: None,
            folder: None,
            mode: Mode::Edit,
            settings: crate::agent::provider::Settings {
                model: Some(model.clone()),
                effort: None,
                fast: false,
            },
            mentions: Vec::new(),
            inline: Vec::new(),review:Vec::new(),
            research: None,
            pdf_correction: Some(pdf_request_from_preview(&project, &routed, 3)),
            ordinary_workspace: false,
            resolved_route: None,
        };
        let message = conversation
            .send_workspace_turn(
                &project.workspace,
                &project.private,
                request,
                &history,
                &codex_accounts,
                &cursor_accounts,
            )
            .unwrap();
        loop {
            match conversation
                .poll(&message.id, &project.workspace, &project.private, &history)
                .unwrap()
            {
                Update::Waiting | Update::Delta { .. } => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Update::Done {
                    staged: Some(Staged::Edit { proposal, .. }),
                    message,
                    ..
                } => break (message, proposal),
                Update::Failed { error, .. } => {
                    panic!("P3-T05 {decision} proposal failed with {model}: {error}")
                }
                Update::Done {
                    staged: None,
                    message,
                    ..
                } => {
                    panic!("P3-T05 turn produced no proposal: {}", message.answer);
                }
                _ => panic!("unexpected update"),
            }
        }
    };

    // Pass 1: inspect staged proposal, verify disk untouched, then REJECT.
    let (_msg1, proposal1) = run_turn(&mut conversation, "reject");
    let ref1 = proposal1
        .source_reference
        .as_ref()
        .expect("source reference");
    assert_eq!(ref1.page, 3);
    assert_eq!(ref1.source_sha256, imported.source_sha256);
    assert!(
        conversation
            .staged_pdf_review(&proposal1.operation_id)
            .is_some()
    );
    assert_eq!(fs::read(&source_path).unwrap(), pdf_bytes);
    assert_eq!(
        fs::read(project.root().join("mixed/source/source.pdf")).unwrap(),
        original_copy
    );
    assert_eq!(
        fs::read(project.root().join("mixed/source/import-report.md")).unwrap(),
        original_report
    );
    assert_eq!(
        fs::read(project.root().join(&imported.markdown_path)).unwrap(),
        original_md
    );

    let preview_applied = SourceEdits {
        profile: PROFILE_VERSION,
        edits: vec![proposal1.hunks[0].edit.clone()],
    }
    .apply(std::str::from_utf8(&original_md).unwrap(), 16 * 1024 * 1024)
    .unwrap();
    let page3_section = preview_applied
        .split("# Page 3")
        .nth(1)
        .unwrap()
        .split("# Page 4")
        .next()
        .unwrap();
    let left1 = page3_section.find("Left column first.").expect("left1");
    let left2 = page3_section.find("Left column second.").expect("left2");
    let right1 = page3_section.find("Right column first.").expect("right1");
    let right2 = page3_section.find("Right column second.").expect("right2");
    assert!(
        left1 < left2 && left2 < right1 && right1 < right2,
        "expected column order in page 3: {page3_section:?}"
    );
    assert!(
        proposal1.hunks[0].edit.from >= ref1.body_from
            && proposal1.hunks[0].edit.to <= ref1.body_to
    );

    note_review_decision(
        &history,
        &proposal1.operation_id,
        &proposal1.base_revision,
        "rejected",
        &[proposal1.hunks[0].id.clone()],
        "",
    )
    .unwrap();
    conversation.clear_pdf_review(&proposal1.operation_id);
    assert_eq!(
        fs::read(project.root().join(&imported.markdown_path)).unwrap(),
        original_md
    );
    assert!(
        root.review_history(relative)
            .unwrap()
            .checkpoints
            .is_empty()
    );

    // Pass 2: request again, verify provenance, ACCEPT, verify checkpoint, then RESTORE.
    let (_msg2, proposal2) = run_turn(&mut conversation, "accept");
    assert_eq!(
        conversation
            .verify_pdf_acceptance(&project.workspace, &project.private, &routed, &proposal2)
            .unwrap(),
        Some(crate::pdf::ProvenanceCheck::Valid)
    );
    let accepted =
        accept_chat_hunk(&history, root, &proposal2, &proposal2.hunks[0].id, &routed).unwrap();
    let crate::workspace::review::Acceptance::Accepted {
        revision,
        checkpoint_id,
        ..
    } = accepted
    else {
        panic!("expected acceptance");
    };
    conversation.clear_pdf_review(&proposal2.operation_id);

    let updated = root.read(relative).unwrap().text.unwrap();
    assert!(updated.contains("# Page 1\n\nThe pilot date is 14 December."));
    assert!(updated.contains("# Page 3\n\n> Reading order on page 3 is uncertain:"));
    assert!(updated.contains("# Page 4\n\nSingle column control."));
    assert_eq!(fs::read(&source_path).unwrap(), pdf_bytes);
    assert_eq!(
        fs::read(project.root().join("mixed/source/source.pdf")).unwrap(),
        original_copy
    );
    assert_eq!(
        fs::read(project.root().join("mixed/source/import-report.md")).unwrap(),
        original_report
    );
    assert_eq!(root.review_history(relative).unwrap().checkpoints.len(), 1);

    // Restore checkpoint -> exact pre-correction Markdown bytes recovered.
    let restored = root
        .restore_checkpoint(relative, &revision, checkpoint_id)
        .unwrap();
    assert!(matches!(restored, crate::workspace::Save::Saved { .. }));
    assert_eq!(
        fs::read(project.root().join(&imported.markdown_path)).unwrap(),
        original_md
    );
    eprintln!("P3-T05 PASSED LIVE with model={model}");
}

#[test]
fn document_review_checkpoint_is_private_and_revocable() {
    use super::document_review::Review;
    let project = Project::new();
    let history = project.history();
    let generation = history.generation().unwrap();
    let expected = Review::new(
        "root-0/brief.md".into(),
        "r".into(),
        "codex".into(),
        history.review_key("subject").unwrap(),
        BRIEF,
    )
    .unwrap();
    let mut job = expected.clone();
    assert!(
        job.step(
            BRIEF,
            &std::sync::atomic::AtomicBool::new(false),
            |reserved| history.save_document_review(generation, None, reserved),
            |_, _, _| Err(io::Error::other("interrupted"))
        )
        .is_err()
    );
    let reopened = project.history();
    let saved = reopened.document_review(&expected).unwrap();
    assert_eq!(saved.batches[0].attempts, 1);
    let mut retry = saved.clone();
    retry
        .step(
            BRIEF,
            &std::sync::atomic::AtomicBool::new(false),
            |_| Ok(()),
            |_, _, _| Ok(r#"{"batch":0,"findings":[]}"#.into()),
        )
        .unwrap();
    reopened
        .save_document_review(generation, Some(&saved), &retry)
        .unwrap();
    assert!(
        reopened
            .save_document_review(generation, Some(&saved), &saved)
            .is_err()
    );
    assert!(
        project
            .history()
            .document_review(&expected)
            .unwrap()
            .next_batch()
            .is_none()
    );
    let mut wrong = expected.clone();
    wrong.account = history.review_key("another").unwrap();
    assert!(history.document_review(&wrong).is_err());
    wrong = expected.clone();
    wrong.revision = "changed".into();
    assert!(history.document_review(&wrong).is_err());
    history.clear().unwrap();
    assert!(history.document_review(&expected).is_err());
    assert!(
        history
            .save_document_review(generation, None, &saved)
            .is_err()
    );
    let g = history.generation().unwrap();
    history.save_document_review(g, None, &saved).unwrap();
    history.delete_at_generation(g).unwrap();
    assert!(history.document_review(&expected).is_err());
}

#[test]
fn provider_identity_sign_out_seals_prior_transcript() {
    let project = Project::new();
    let history = project.history();
    let (active, _) = history
        .scoped_followup(provider::Instance::new(Provider::Codex, Some("same")).route(true))
        .unwrap();
    let mut message = owned_message("identity");
    message.provider = Provider::Codex;
    message.shareable = true;
    message.outcome = Outcome::Complete;
    history.append(message, Some(active)).unwrap();
    let (signed_out, replay) = history
        .scoped_followup(provider::Instance::new(Provider::Codex, None).route(true))
        .unwrap();
    assert!(signed_out > active && replay.is_empty());
    let (again, replay) = project
        .history()
        .scoped_followup(provider::Instance::new(Provider::Codex, Some("same")).route(true))
        .unwrap();
    assert!(again > signed_out && replay.is_empty());
    let (other, replay) = project
        .history()
        .scoped_followup(provider::Instance::new(Provider::Cursor, Some("same")).route(true))
        .unwrap();
    assert!(other > again && replay.is_empty());
}

#[test]
fn literal_provider_prefix_cannot_replay_legacy_native_account() {
    let project = Project::new();
    let history = project.history();
    let (generation, _) = history
        .workspace_followup(Provider::Codex, Some("native:a"))
        .unwrap();
    let mut message = owned_message("legacy-prefix");
    message.provider = Provider::Codex;
    message.shareable = true;
    message.outcome = Outcome::Complete;
    history.append(message, Some(generation)).unwrap();
    let raw = provider::Instance::new(Provider::Codex, Some("native:a")).route(false);
    let (fresh, replay) = history.scoped_followup(raw).unwrap();
    assert!(fresh > generation && replay.is_empty());
    assert_eq!(project.history().scoped_followup(raw).unwrap().0, fresh);
}

#[test]
fn document_review_saved_entry_checks_chat_account_and_path() {
    let project = Project::new();
    let h = project.history();
    let (_, root, path) = project.workspace.route("root-0/brief.md").unwrap();
    let doc = root.read(path).unwrap();
    let mut r = document_review::Review::new(
        "root-0/brief.md".into(),
        doc.revision,
        "codex".into(),
        h.review_key("a").unwrap(),
        BRIEF,
    )
    .unwrap();
    r.snapshot = Some(r.summarize(BRIEF).unwrap());
    h.save_document_review(h.generation().unwrap(), None, &r)
        .unwrap();
    assert_eq!(
        h.list().unwrap().chats[0].review_provider.as_deref(),
        Some("codex")
    );
    assert!(h.saved_review("cursor", "a").is_err());
    assert!(h.saved_review("codex", "b").is_err());
    assert!(
        project
            .history()
            .for_chat(99)
            .saved_review("codex", "a")
            .is_err()
    );
    let saved = project.history().saved_review("codex", "a").unwrap();
    assert!(
        !saved
            .reopen(&project.workspace, &project.private)
            .unwrap()
            .historical
    );
    fs::write(project.root().join("brief.md"), "changed").unwrap();
    assert!(
        saved
            .reopen(&project.workspace, &project.private)
            .unwrap()
            .historical
    );
    fs::rename(
        project.root().join("brief.md"),
        project.root().join("moved.md"),
    )
    .unwrap();
    assert!(saved.reopen(&project.workspace, &project.private).is_err());
    h.clear().unwrap();
    assert!(h.saved_review("codex", "a").is_err());
}

#[cfg(all(feature = "acp-prototype", target_os = "linux"))]
#[test]
#[ignore = "requires installed OpenCode, bubblewrap and Python"]
fn installed_opencode_reads_only_the_approved_passage() {
    let project = Project::new();
    let path = project.root().join("private.md");
    let text = "Thirty days";
    fs::write(&path, text).unwrap();
    let mut request = project.request(&[("private.md", false)]);
    request.prompt = "What notice is required?".into();
    request.selection = None;
    request.mode = Mode::Ask;
    let mut conversation = Conversation::default();
    let prepared = conversation
        .prepare(&project.workspace, &project.private, request)
        .unwrap();
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
            &acp::installed_fixture(),
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(35);
    loop {
        assert!(std::time::Instant::now() < deadline);
        match project.poll(&mut conversation, &prepared.id) {
            Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(10)),
            Update::Delta { .. } => continue,
            Update::Done {
                message,
                staged: None,
                ..
            } => {
                assert!(
                    matches!(message.outcome, Outcome::Complete),
                    "{:?}",
                    serde_json::to_string(&message.outcome).unwrap()
                );
                assert_eq!(message.answer, "Notice is thirty days.");
                break;
            }
            _ => panic!("Unexpected ACP proposal or state"),
        }
    }
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[cfg(all(feature = "acp-prototype", target_os = "linux"))]
#[test]
fn acp_refuses_edits_without_a_model_before_starting_a_worker() {
    let project = Project::new();
    let mut conversation = Conversation::default();
    let prepared = project.prepare(&mut conversation, &[]);
    conversation
        .approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
            &acp::OpenCode::live("fixture"),
        )
        .unwrap();
    let Update::Failed { error, .. } = project.poll(&mut conversation, &prepared.id) else {
        panic!("Expected an immediate rejection of Edit");
    };
    assert!(error.contains("Zen model"));
    assert_eq!(
        fs::read_to_string(project.root().join("brief.md")).unwrap(),
        BRIEF
    );
}
