use super::*;
const SHEET: &str =
    include_str!("../../../../../plans/phases/04-spreadsheets/fixtures/budget.sheet");
const COMMAND: &str =
    r#"[{"address":"B5","set":{"number":3}},{"address":"C6","set":{"number":60}}]"#;

struct Budget(bool);
impl Adapter for Budget {
    fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let selection = context.selection.unwrap();
        assert!(selection.text.len() < 5000);
        assert!(selection.text.contains(&selection.base));
        let input = codex::provider_input(&context);
        assert_eq!(input["document_scope"], crate::sheet::SCOPE);
        assert_eq!(input["document"], selection.text);
        assert!(input.get("document_references").is_none());
        assert!(input.get("workspace_routes").is_none());
        if !self.0 {
            let frame = serde_json::json!({"id":4,"method":"item/tool/call","params":{
                "callId":"cells","threadId":"t","turnId":"u","tool":"read_sheet",
                "arguments":{"range":"D9"}
            }});
            let result = codex::research_call(
                context.research.as_ref().unwrap(),
                Some("t"),
                Some("u"),
                &frame,
                &std::sync::atomic::AtomicBool::new(false),
                std::time::Instant::now() + std::time::Duration::from_secs(5),
            )
            .unwrap();
            let text = result["result"]["contentItems"][0]["text"]
                .as_str()
                .unwrap();
            assert!(text.contains("1250") && text.contains("=SUM(D5:D7)"));
        }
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
        "Set B5 to 3 and C6 to 60"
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
    // A long literal and repeated calculated values exceed both old caps.
    let large = SHEET
        .replace("  A9:", &format!("  A8: \"{}\"\n  A9:", "水".repeat(20000)))
        .replacen("  D9:", "  Z99: \"=A8\"\n  D9:", 1);
    assert!(large.len() > 48 * 1024);
    fs::write(&target, &large).unwrap();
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
                Update::Done {
                    staged, message, ..
                } => {
                    assert!(message.answer.contains("1250"));
                    break staged;
                }
                _ => panic!("expected a completed sheet turn"),
            }
        };
        assert_eq!(fs::read_to_string(&target).unwrap(), large);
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
            assert_eq!(fs::read_to_string(&target).unwrap(), large);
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
        assert_eq!(
            edited,
            large.replace(",2,150", ",3,150").replace(",4,50", ",4,60")
        );
        let summary = crate::sheet::review(&large, &edited).unwrap();
        assert_eq!(summary.direct, ["B5   2 → 3", "C6   50 → 60"]);
        assert_eq!(
            summary.recalculated,
            ["D5   300 → 450", "D6   200 → 240", "D9   1250 → 1440"]
        );
        assert!(matches!(
            root.accept_proposal(&proposal, &["document".into()])
                .unwrap(),
            Acceptance::Conflict { .. }
        ));
        root.restore_checkpoint(file, &revision, checkpoint_id)
            .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), large);
    }
}

#[test]
fn sheet_routing_restrictions_and_invalid_commands() {
    let project = Project::new();
    let target = project.root().join("budget.sheet");
    fs::write(&target, SHEET).unwrap();
    for provider in [Provider::Codex, Provider::Cursor, Provider::Opencode] {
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
        "[]",
        r#"[{"address":"B5","set":{"number":3}},{"address":"B1","set":{"number":9}}]"#,
        r#"[{"address":"B5","set":"clear"},{"range":"B5:B5","values":[[{"number":9}]]}]"#,
        r#"{"range":"B5:C6","values":[["clear"]]}"#,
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
                .replace("Annual", "  Annual")
                .replace("version: 1", "version: 1  ")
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
        assert!(reviewed.direct[0].starts_with("B5   2 → "));
        let draft = offish_sheet::Draft::desktop(candidate).unwrap();
        assert_eq!(
            draft.calculated().display("B5").unwrap_or_default(),
            display
        );
    }
    let candidate = crate::sheet::proposal(&source, r#"[{"range":"B5:C6","values":[[{"number":3},{"number":120}],[{"number":4},{"number":60}]]},{"address":"D7","set":{"formula":"=B7*C7+1"}}]"#).unwrap();
    assert_eq!(
        candidate,
        source
            .replace(",2,150", ",3,120")
            .replace(",4,50", ",4,60")
            .replace("=B7*C7", "=B7*C7+1")
    );
    let review = crate::sheet::review(&source, &candidate).unwrap();
    assert_eq!(review.direct.len(), 4);
    assert!(
        review
            .recalculated
            .contains(&"D9   1250 → 1351".to_string())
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
    fs::write(project.root().join(file), "version: 3\nextra: new").unwrap();
    assert!(matches!(
        root.save(file, &disk.revision, SHEET).unwrap(),
        crate::workspace::Save::Conflict { .. }
    ));
    let newer = root.read(file).unwrap();
    assert!(root.save(file, &newer.revision, SHEET).is_err());
}

#[test]
fn linked_sheet_chat_accept_records_history_and_rejects_stale_dependencies() {
    let project = Project::new();
    let book = project.root().join("book.sheet");
    let rates = project.root().join("rates.sheet");
    let source = "version: 2\nformulas:\n  A1: \"='rates.sheet'!B2\"\ndata:\n  C1: 1\n";
    fs::write(&book, source).unwrap();
    fs::write(&rates, "version: 2\ndata:\n  B2: 4\n").unwrap();
    let history = project.history();
    let (_, root, file) = project.workspace.route("root-0/book.sheet").unwrap();
    let candidate = "version: 2\nformulas:\n  A1: \"='rates.sheet'!B2\"\ndata:\n  C1: 2\n";
    let from = source.find("C1: 1").unwrap();
    let proposal = crate::workspace::review::Proposal {
        operation_id: "linked-sheet".into(),
        path: file.into(),
        base_revision: root.read(file).unwrap().revision,
        profile: crate::markdown::PROFILE_VERSION,
        hunks: vec![crate::workspace::review::Hunk {
            id: "document".into(),
            edit: crate::markdown::SourceEdit {
                from,
                to: from + "C1: 1".len(),
                expected: "C1: 1".into(),
                replacement: "C1: 2".into(),
            },
        }],
        source_reference: None,
    };
    let (_, stamps) = crate::sheet::load_link_graph(source, |path| {
        Ok(root
            .read(path)
            .ok()
            .and_then(|document| document.text.map(|text| (text, document.revision))))
    })
    .unwrap();
    fs::write(&rates, "version: 2\ndata:\n  B2: 8\n").unwrap();
    assert!(
        accept_chat_hunk_with_dependencies(
            &history,
            root,
            &proposal,
            "document",
            "root-0/book.sheet",
            Some(&stamps),
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&book).unwrap(), source);
    fs::write(&rates, "version: 2\ndata:\n  B2: 4\n").unwrap();
    let (_, fresh) = crate::sheet::load_link_graph(source, |path| {
        Ok(root
            .read(path)
            .ok()
            .and_then(|document| document.text.map(|text| (text, document.revision))))
    })
    .unwrap();
    let result = accept_chat_hunk_with_dependencies(
        &history,
        root,
        &proposal,
        "document",
        "root-0/book.sheet",
        Some(&fresh),
    )
    .unwrap();
    assert!(matches!(result, Acceptance::Accepted { .. }));
    assert_eq!(fs::read_to_string(&book).unwrap(), candidate);
    assert!(
        history
            .review_decisions()
            .unwrap()
            .iter()
            .any(|item| item.0 == "linked-sheet" && item.2 == "accepted")
    );
}

#[test]
fn sheet_pages_are_bounded_scoped_and_revision_checked() {
    use serde_json::{Value, json};
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let project = Project::new();
    let target = project.root().join("budget.sheet");
    let long = "text 水 😀 ".repeat(6000);
    let source = SHEET.replace("  A9:", &format!("  XFD1000000: \"{long}\"\n  A9:"));
    fs::write(&target, &source).unwrap();
    let mut chat = Conversation::default();
    let prepared = chat
        .prepare(
            &project.workspace,
            &project.private,
            request(&project, Mode::Ask),
        )
        .unwrap();
    assert!(serde_json::to_string(&prepared).unwrap().len() < 10000);
    let mut grant = chat.grant.as_ref().unwrap().lock().unwrap();
    let _access = grant.activate_documents();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut id = 0;
    let mut read = |query: Value| -> std::io::Result<Value> {
        id += 1;
        let (ok, text) = grant.respond(
            &format!("page-{id}"),
            &serde_json::from_value(query)?,
            &AtomicBool::new(false),
            deadline,
        )?;
        assert!(ok && text.len() <= 8192);
        Ok(serde_json::from_str(&text)?)
    };
    assert!(read(json!({"tool":"search_text","query":"unrelated"})).is_err());
    let query = json!({"tool":"read_sheet","query":"cHAir"});
    assert_eq!(read(query).unwrap()["cells"][0]["address"], "A6");
    let formulas = read(json!({"tool":"read_sheet","range":"B5:D7","formulas_only":true})).unwrap();
    assert_eq!(formulas["cells"].as_array().unwrap().len(), 3);
    let precedents = read(json!({"tool":"read_sheet","precedents":"D6"})).unwrap();
    assert_eq!(precedents["cells"][0]["address"], "B6");
    assert_eq!(precedents["cells"][1]["address"], "C6");
    let mut request = json!({"tool":"read_sheet","range":"XFD1000000"});
    let mut full = String::new();
    loop {
        let reply = read(request.clone()).unwrap();
        full.push_str(reply["cells"][0]["fragment"].as_str().unwrap());
        if reply["next"].is_null() {
            break;
        }
        request["from"] = reply["next"]["from"].clone();
        request["offset"] = reply["next"]["offset"].clone();
    }
    assert_eq!(serde_json::from_str::<Value>(&full).unwrap()["value"], long);
    fs::write(&target, SHEET).unwrap();
    assert!(read(json!({"tool":"read_sheet","range":"B5"})).is_err());
}

#[test]
fn spreadsheet_style_proposals_follow_the_shared_review_flow() {
    struct FormatBudget;
    impl Adapter for FormatBudget {
        fn start(&self, context: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            let response = serde_json::json!({
                "summary": "Styled the title and total.",
                "replacement": r##"[{"range":"A1:D1","style":{"background":"#243447","color":"#FFFFFF","bold":true}},{"range":"A1","style":{"align":"left"}},{"range":"D9","style":{"numberFormat":"#,##0.00"}}]"##,
                "create": null,
            });
            Box::new(std::iter::once(cursor::sheet_reply(
                &context,
                &response.to_string(),
            )))
        }
    }

    let project = Project::new();
    let target = project.root().join("budget.sheet");
    fs::write(&target, SHEET).unwrap();
    let history = project.history();
    for reject in [true, false] {
        let mut chat = Conversation::default();
        let mut req = request(&project, Mode::Edit);
        req.prompt = "Improve the styles of the table in this sheet.".into();
        let prepared = chat
            .prepare(&project.workspace, &project.private, req)
            .unwrap();
        chat.approve_with(
            &prepared.id,
            &project.workspace,
            &project.private,
            &history,
            &FormatBudget,
        )
        .unwrap();
        let (path, proposal) = loop {
            match project.poll(&mut chat, &prepared.id) {
                Update::Delta { .. } => continue,
                Update::Done {
                    staged: Some(Staged::Edit { path, proposal, .. }),
                    ..
                } => break (path, proposal),
                _ => panic!("expected a reviewed style proposal"),
            }
        };
        let (_, root, file) = project.workspace.route(&path).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
        if reject {
            note_review_decision(
                &history,
                &proposal.operation_id,
                &proposal.base_revision,
                "rejected",
                &["document".into()],
                &path,
            )
            .unwrap();
            assert!(root.review_history(file).unwrap().checkpoints.is_empty());
            assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
            continue;
        }
        let Acceptance::Accepted {
            revision,
            checkpoint_id,
            ..
        } = accept_chat_hunk(&history, root, &proposal, "document", &path).unwrap()
        else {
            panic!("style proposal did not publish");
        };
        let edited = fs::read_to_string(&target).unwrap();
        let summary = crate::sheet::review(SHEET, &edited).unwrap();
        assert_eq!(summary.direct_addresses, ["A1", "D9"]);
        assert!(summary.recalculated.is_empty());
        assert_eq!(
            &edited[..edited.find("layout:").unwrap()],
            &SHEET[..SHEET.find("layout:").unwrap()]
        );
        let styles = offish_sheet::parse_document(&edited).unwrap().styles;
        assert_eq!(styles["A1"]["background"], "#243447");
        assert_eq!(styles["A1"]["align"], "left");
        assert_eq!(styles["D9"]["numberFormat"], "#,##0.00");
        root.restore_checkpoint(file, &revision, checkpoint_id)
            .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), SHEET);
    }
}
