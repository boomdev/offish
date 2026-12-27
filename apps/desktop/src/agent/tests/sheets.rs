use super::*;
const SHEET: &str =
    include_str!("../../../../../plans/phases/04-spreadsheets/fixtures/budget.sheet");
const COMMAND: &str = r#"{"address":"B5","set":{"number":3}}"#;

struct Budget(bool);
impl Adapter for Budget {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let selection = context.selection.unwrap();
        assert_eq!(selection.text, SHEET);
        assert!(context.prompt.contains(r#""D9":"1250""#));
        assert!(context.prompt.contains(&selection.base));
        assert!(context.research.is_none());
        let input = codex::provider_input(&context);
        assert_eq!(input["document_scope"], "Offish Sheet v1");
        assert_eq!(input["document"], SHEET);
        let mut events = vec![Event::Text("D9 sums D5:D7, currently 1250.".into())];
        let replacement = (context.mode == Mode::Edit).then_some(COMMAND.to_owned());
        events.push(if self.0 {
            let response =
                serde_json::json!({"summary":"Budget", "replacement":replacement, "create": null});
            cursor::sheet_reply(&context, &response.to_string())
        } else {
            codex::candidate_event(
                context.mode,
                Some(selection.clone()),
                replacement,
                None,
                None,
                None,
            )
            .unwrap()
        });
        Box::new(events.into_iter())
    }
}

fn request(project: &Project, mode: Mode) -> Request {
    let mut req = project.request(&[]);
    req.mode = mode;
    req.prompt = if mode == Mode::Ask {
        "Explain D9"
    } else {
        "Set B5 to 3"
    }
    .into();
    let path = "root-0/budget.sheet";
    let (_, root, file) = project.workspace.route(path).unwrap();
    req.selection = Some(Selection {
        path: path.into(),
        base: Some(root.read(file).unwrap().revision),
        from: None,
        to: None,
    });
    req.configure_workspace();
    req
}

#[test]
fn spreadsheet_ask_edit_review_and_restore() {
    let project = Project::new();
    let target = project.root().join("budget.sheet");
    fs::write(&target, SHEET).unwrap();
    let history = project.history();
    for (mode, cursor, reject) in [
        (Mode::Ask, false, false),
        (Mode::Ask, true, false),
        (Mode::Edit, true, true),
        (Mode::Edit, false, false),
        (Mode::Edit, true, false),
    ] {
        let mut chat = Conversation::default();
        let prepared = chat
            .prepare(
                &project.workspace,
                &project.private,
                request(&project, mode),
            )
            .unwrap();
        assert_eq!(
            prepared.workspace_route,
            connector::WorkspaceRoute::Dedicated
        );
        chat.approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &Budget(cursor),
        )
        .unwrap();
        let staged = loop {
            match project.poll(&mut chat, &prepared.id) {
                Update::Delta { .. } => continue,
                Update::Done { staged, message } => {
                    assert!(message.answer.contains("1250"));
                    break staged;
                }
                _ => panic!("expected a completed sheet turn"),
            }
        };
        assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
        if mode == Mode::Ask {
            assert!(staged.is_none());
            continue;
        }
        let Some(Staged::Edit { path, proposal, .. }) = staged else {
            panic!("missing cell preview")
        };
        let (_, root, file) = project.workspace.route(&path).unwrap();
        let base = proposal.base_revision.clone();
        if reject {
            note_review_decision(
                &history,
                &proposal.operation_id,
                &base,
                "rejected",
                &["document".into()],
                &path,
            )
            .unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
            assert!(root.review_history(file).unwrap().checkpoints.is_empty());
            continue;
        }
        let result = accept_chat_hunk(&history, root, &proposal, "document", &path).unwrap();
        let Acceptance::Accepted {
            revision,
            checkpoint_id,
            ..
        } = result
        else {
            panic!("conflict")
        };
        assert_ne!(base, revision);
        let edited = fs::read_to_string(&target).unwrap();
        assert_eq!(edited, SHEET.replace(",2,150", ",3,150"));
        let summary = crate::sheet::review(SHEET, &edited).unwrap();
        assert_eq!(summary.direct, "B5   2 → 3");
        assert_eq!(summary.recalculated, ["D5   300 → 450", "D9   1250 → 1400"]);
        assert!(matches!(
            root.accept_proposal(&proposal, &["document".into()])
                .unwrap(),
            Acceptance::Conflict { .. }
        ));
        root.restore_checkpoint(file, &revision, checkpoint_id)
            .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
    }
}

#[test]
fn sheet_routing_restrictions_and_invalid_commands() {
    let project = Project::new();
    let target = project.root().join("budget.sheet");
    fs::write(&target, SHEET).unwrap();
    for provider in [Provider::Codex, Provider::Cursor] {
        for mode in [Mode::Ask, Mode::Edit] {
            let mut req = request(&project, mode);
            req.provider = provider;
            req.configure_workspace();
            assert!(req.research.is_none());
            assert_eq!(
                req.resolved_workspace_route(true, Some("user")),
                connector::WorkspaceRoute::Dedicated
            );
        }
    }
    for bad in [
        SHEET,
        r#"{"address":"A1","set":{"number":3},"other":42}"#,
        r#"{"address":"B1","set":{"text":"occupied"}}"#,
        r#"{"address":"B5","set":{"formula":"123"}}"#,
    ] {
        assert!(crate::sheet::proposal(SHEET, bad).is_err());
    }
    let mut chat = Conversation::default();
    let req = request(&project, Mode::Edit);
    let prepared = chat
        .prepare(&project.workspace, &project.private, req)
        .unwrap();
    fs::write(&target, "version: 1").unwrap();
    assert!(
        chat.approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &project.history(),
            &Budget(false)
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "version: 1");
    assert!(
        crate::sheet::review(
            SHEET,
            &SHEET
                .replace(",2,150", ",3,150")
                .replace("Annual", "Changed")
        )
        .is_err()
    );
}

#[test]
fn typed_sheet_operations_preserve_literal_text_and_source() {
    let source = SHEET.replace('\n', "\r\n");
    for (command, display) in [
        (r#"{"address":"B5","set":{"formula":"=1+2"}}"#, "3"),
        (r#"{"address":"B5","set":{"text":"=1+2"}}"#, "=1+2"),
        (r#"{"address":"B5","set":{"text":"café, 水"}}"#, "café, 水"),
        (r#"{"address":"B5","set":"clear"}"#, ""),
    ] {
        let candidate = crate::sheet::proposal(&source, command).unwrap();
        assert!(!candidate.replace("\r\n", "").contains('\n'));
        let reviewed = crate::sheet::review(&source, &candidate).unwrap();
        assert!(reviewed.direct.starts_with("B5   2 → "));
        let draft = offish_sheet::Draft::desktop(candidate).unwrap();
        assert_eq!(
            draft.calculated().display("B5").unwrap_or_default(),
            display
        );
    }
    let repeated = format!(
        "version: 1\ndata:\n  A1: \"{}\"\nformulas:\n  A2: \"=A1\"\n  A3: \"=A1\"\n",
        "a".repeat(26_000)
    );
    assert!(
        crate::sheet::prompt("Explain A3", &repeated, "base")
            .unwrap_err()
            .to_string()
            .contains("48 KiB")
    );
}

#[test]
fn sheet_workspace_lifecycle_and_conflicts() {
    let project = Project::new();
    let (_, root, file) = project.workspace.route("root-0/book.sheet").unwrap();
    root.create_entry("", file, false).unwrap();
    assert!(
        root.list("")
            .unwrap()
            .iter()
            .any(|e| e.name == file && e.kind == "sheet")
    );
    let initial = root.read(file).unwrap();
    assert_eq!(initial.text.as_deref(), Some("version: 1\n"));
    assert!(
        root.save(file, &initial.revision, "version: 1\ninvalid: 8")
            .is_err()
    );
    assert!(matches!(
        root.save(file, &initial.revision, SHEET).unwrap(),
        crate::workspace::Save::Saved { .. }
    ));
    let disk = root.read(file).unwrap();
    assert_eq!(disk.text.as_deref(), Some(SHEET));
    fs::write(project.root().join(file), "version: 2\nextra: new").unwrap();
    assert!(matches!(
        root.save(file, &disk.revision, SHEET).unwrap(),
        crate::workspace::Save::Conflict { .. }
    ));
    let newer = root.read(file).unwrap();
    assert!(root.save(file, &newer.revision, SHEET).is_err());
}
