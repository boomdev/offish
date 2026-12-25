use super::*;
use crate::agent::document_review::{
    Finding, Review, State,
    discussion::{Comment, prepare},
};

fn seed(project: &Project, provider: Provider, body: &str, quotes: &[&str]) -> Review {
    let h = project.history();
    fs::write(project.root().join("brief.md"), body).unwrap();
    let (_, root, path) = project.workspace.route("root-0/brief.md").unwrap();
    let mut r = Review::new(
        "root-0/brief.md".into(),
        root.read(path).unwrap().revision,
        if provider == Provider::Opencode {
            "opencode"
        } else if provider == Provider::Cursor {
            "cursor"
        } else {
            "codex"
        }
        .into(),
        h.review_key("fixture").unwrap(),
        body,
    )
    .unwrap();
    for b in &mut r.batches {
        b.state = State::Completed;
        for q in quotes {
            if body[b.span.start..b.span.end].contains(q) {
                b.findings.push(Finding {
                    quote: q.to_string(),
                    note: format!("Risk {q}"),
                    reference: None,
                });
            }
        }
    }
    r.snapshot = Some(r.summarize(body).unwrap());
    h.save_document_review(h.generation().unwrap(), None, &r)
        .unwrap();
    r
}
fn comment(r: &Review, index: usize) -> Comment {
    Comment {
        review_id: r.id.clone(),
        finding_id: r.snapshot.as_ref().unwrap().findings[index].id.clone(),
        comment: "Discuss this".into(),
        base: Some(r.revision.clone()),
    }
}
#[test]
fn comments_only_disclose_selected_findings() {
    for provider in [Provider::Codex, Provider::Cursor] {
        let project = Project::new();
        let body = "Alpha. Private sentinel. Bravo. Charlie.";
        let r = seed(&project, provider, body, &["Alpha", "Bravo", "Charlie"]);
        let make = || {
            let mut req = request(&project, Route::Ask, "");
            req.provider = provider;
            req.review = vec![comment(&r, 0), comment(&r, 2)];
            req
        };
        let resolve = |req: &mut Request| {
            prepare(
                req,
                Some("fixture"),
                &project.workspace,
                &project.private,
                &project.history(),
            )
        };
        let mut req = make();
        let (ctx, file) = resolve(&mut req).unwrap();
        assert!(
            req.research.is_none() && file.text.contains("Alpha") && file.text.contains("Charlie")
        );
        assert!(!file.text.contains("Bravo") && !file.text.contains("sentinel"));
        let mut wrong = make();
        wrong.review[0].finding_id = "invented".into();
        assert!(resolve(&mut wrong).is_err());
        seed(&project, provider, body, &["Alpha"]);
        assert!(ctx.revalidate(&project.history()).is_err());
        assert!(resolve(&mut make()).is_err());
    }
}

#[test]
fn entire_report_has_coverage_and_never_silently_truncates() {
    for provider in [Provider::Codex, Provider::Cursor] {
        let project = Project::new();
        let body = "Alpha. Private sentinel. Bravo. See Annex Z.";
        let mut r = seed(&project, provider, body, &["Alpha", "Bravo"]);
        let send = || {
            let mut req = request(&project, Route::Ask, "");
            req.prompt = "Prioritize risks for the supplier".into();
            req.provider = provider;
            req.review = vec![Comment {
                review_id: r.id.clone(),
                finding_id: "all".into(),
                base: None,
                comment: "".into(),
            }];
            prepare(
                &mut req,
                Some("fixture"),
                &project.workspace,
                &project.private,
                &project.history(),
            )
        };
        let (_, file) = send().unwrap();
        let value: serde_json::Value = serde_json::from_str(&file.text).unwrap();
        assert_eq!(value["partial"], true);
        assert!(
            file.text.contains("annex z")
                && file.text.contains("Bravo")
                && !file.text.contains("sentinel")
        );
        let summary = r.snapshot.as_mut().unwrap();
        let item = summary.findings[0].clone();
        summary.findings = vec![item; 128];
        let h = project.history();
        h.save_document_review(h.generation().unwrap(), None, &r)
            .unwrap();
        assert!(send().err().unwrap().to_string().contains("Select fewer"));
    }
}

fn amendment(
    project: &Project,
    provider: Provider,
    r: &Review,
    indices: &[usize],
) -> io::Result<Captured> {
    let mut req = request(project, Route::Ask, "");
    req.mode = Mode::Edit;
    req.provider = provider;
    req.review = indices.iter().map(|&i| comment(r, i)).collect();
    prepare(
        &mut req,
        Some("fixture"),
        &project.workspace,
        &project.private,
        &project.history(),
    )?;
    capture(
        &project.workspace,
        &mut ContextReader::new(&project.private),
        req.selection.unwrap(),
        Mode::Edit,
        false,
    )
}
#[test]
fn amendment_is_bounded_and_reversible() {
    use crate::workspace::review::Acceptance;
    let project = Project::new();
    let body = format!(
        "---\ntitle: Secret\n---\n{} 🌍 Alpha. Bravo.",
        "More text. ".repeat(6000)
    );
    let provider = Provider::Codex;
    let r = seed(&project, provider, &body, &["Secret", "Alpha"]);
    let index = |q: &str| {
        r.snapshot
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .position(|f| f.finding.quote == q)
            .unwrap()
    };
    assert!(amendment(&project, provider, &r, &[index("Secret")]).is_err());
    let c = amendment(&project, provider, &r, &[index("Alpha")]).unwrap();
    let (_, root, path) = project.workspace.route(&r.path).unwrap();
    let stage = || {
        c.stage(
            "operation",
            SourceEdit {
                from: c.from,
                to: c.to,
                expected: c.text.clone(),
                replacement: "Beta".into(),
            },
            &project.workspace,
            &project.private,
        )
    };
    drop(stage().unwrap());
    assert_eq!(root.read(path).unwrap().text.unwrap(), body);
    let Staged::Edit { proposal, .. } = stage().unwrap() else {
        panic!()
    };
    let Acceptance::Accepted {
        revision,
        checkpoint_id,
        ..
    } = root
        .accept_proposal(&proposal, &["selection".into()])
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        root.read(path).unwrap().text.unwrap(),
        body.replace("Alpha", "Beta")
    );
    assert!(stage().is_err());
    root.restore_checkpoint(path, &revision, checkpoint_id)
        .unwrap();
    assert_eq!(root.read(path).unwrap().text.unwrap(), body);
}

fn group(
    project: &Project,
    provider: Provider,
    r: &Review,
    indices: &[usize],
) -> io::Result<crate::agent::document_review::discussion::Context> {
    let mut req = request(project, Route::Ask, "");
    req.mode = Mode::Edit;
    req.provider = provider;
    req.review = indices.iter().map(|&i| comment(r, i)).collect();
    prepare(
        &mut req,
        Some("fixture"),
        &project.workspace,
        &project.private,
        &project.history(),
    )
    .map(|pair| pair.0)
}

#[test]
fn grouping_refuses_overlap_and_preserves_partial_acceptance() {
    use crate::workspace::review::Acceptance;
    let project = Project::new();
    let provider = Provider::Cursor;
    let body = "Alpha clause. Private. Bravo.";
    let r = seed(
        &project,
        provider,
        body,
        &["Alpha", "Alpha clause", "Bravo"],
    );
    assert!(group(&project, provider, &r, &[0, 1, 2]).is_err());
    let index = |q: &str| {
        r.snapshot
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .position(|f| f.finding.quote == q)
            .unwrap()
    };
    let ctx = group(&project, provider, &r, &[index("Bravo"), index("Alpha")]).unwrap();
    let c = &ctx.targets[0].1;
    let stage = |value: &str| {
        ctx.stage(
            "operation",
            SourceEdit {
                from: c.from,
                to: c.to,
                expected: c.text.clone(),
                replacement: value.into(),
            },
            &project.workspace,
            &project.private,
        )
    };
    assert!(stage("invalid").is_err());
    assert!(stage("[]").is_err());
    let changes = r#"["B","First"]"#;
    let Staged::Edit { proposal, .. } = stage(changes).unwrap() else {
        panic!()
    };
    let (_, root, path) = project.workspace.route(&r.path).unwrap();
    let Acceptance::Accepted {
        revision,
        checkpoint_id,
        remaining: Some(next),
    } = root
        .accept_proposal(&proposal, &[proposal.hunks[0].id.clone()])
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(next.hunks[0].edit.from, "First clause. Private. ".len());
    assert_eq!(
        root.read(path).unwrap().text.unwrap(),
        "First clause. Private. Bravo."
    );
    assert!(stage(changes).is_err());
    fs::write(project.root().join("brief.md"), "Concurrent").unwrap();
    assert!(matches!(
        root.accept_proposal(&next, &[next.hunks[0].id.clone()])
            .unwrap(),
        Acceptance::Conflict { .. }
    ));
    fs::write(
        project.root().join("brief.md"),
        "First clause. Private. Bravo.",
    )
    .unwrap();
    root.restore_checkpoint(path, &revision, checkpoint_id)
        .unwrap();
    assert_eq!(root.read(path).unwrap().text.unwrap(), body);
}

#[test]
fn private_finding_status_survives_reload_and_expires_with_chat() {
    use crate::agent::document_review::{FindingStatus::*, transport::StatusChange};
    for delete in [false, true] {
        let project = Project::new();
        let body = "Alpha Bravo";
        let seed_review = || {
            seed(
                &project,
                Provider::Codex,
                body,
                &["Alpha", "Alpha", "Bravo"],
            )
        };
        let r = seed_review();
        let change = |status| {
            StatusChange {
                review_id: r.id.clone(),
                finding_id: comment(&r, 0).finding_id,
                status,
            }
            .apply(
                &project.workspace,
                &project.private,
                &project.history(),
                "codex",
                "fixture",
            )
        };
        for status in [Hidden, Open, Dismissed, Open, Resolved] {
            change(status).unwrap();
            let saved = project
                .history()
                .saved_review("codex", "fixture")
                .unwrap()
                .summarize(body)
                .unwrap();
            assert_eq!(saved.findings.len(), 2);
            assert_eq!(saved.findings[0].status, status);
            assert_eq!(saved.findings[1].status, Open);
            assert_eq!(saved.completed, saved.total);
        }
        let next = seed_review();
        assert_eq!(next.snapshot.unwrap().findings[0].status, Open);
        assert!(change(Open).is_err());
        let h = project.history();
        if delete {
            h.delete_at_generation(h.generation().unwrap()).unwrap();
        } else {
            h.clear().unwrap();
        }
        assert!(h.saved_review("codex", "fixture").is_err());
    }
}

#[cfg(target_os = "linux")]
struct Script<'a> {
    provider: Provider,
    reply: Option<&'a str>,
    expect: &'a [&'a str],
}

#[cfg(target_os = "linux")]
impl Adapter for Script<'_> {
    fn start(&self, ctx: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        assert!(ctx.research.is_none() && ctx.followup.is_empty());
        if ctx.prompt.starts_with("Review batch ") {
            let i: usize = ctx
                .prompt
                .split_whitespace()
                .nth(2)
                .unwrap()
                .parse()
                .unwrap();
            assert!(ctx.files[0].text.len() <= 512);
            let core = &ctx.files[1].text;
            assert!(core.len() <= 16384);
            let findings: Vec<_> = [NOTICE, "Adjacent clause.", "Supply agreement"]
                .into_iter()
                .filter(|q| core.contains(q))
                .map(|q| serde_json::json!({"quote":q,"note":format!("Risk {q}"),"reference":null}))
                .collect();
            let reply = serde_json::json!({"batch":i,"findings":findings});
            return Box::new([Event::Answer(reply.to_string()), Event::Complete].into_iter());
        }
        assert_eq!(ctx.files.len(), 1);
        let file = &ctx.files[0];
        assert_eq!(file.path, "review.json");
        assert!(
            !file.text.contains("Goods are inspected") && !file.text.contains("Internal sentinel")
        );
        assert!(
            !ctx.prompt.contains("Goods are inspected")
                && !ctx.prompt.contains("Internal sentinel")
        );
        if ctx.prompt.starts_with("Compare passages") {
            assert!(ctx.prompt.contains(NOTICE) && ctx.prompt.contains("Adjacent clause."));
        }
        for needle in self.expect {
            assert!(file.text.contains(needle), "Missing {needle}");
        }
        assert_eq!(
            ctx.state::<cursor::Approval>().is_some(),
            self.provider == Provider::Cursor
        );
        let mut events = vec![Event::Text("Supplier risk".into())];
        if let Some(reply) = self.reply {
            let c = ctx.selection.unwrap();
            events.push(Event::Candidate(SourceEdit {
                from: c.from,
                to: c.to,
                expected: c.text.clone(),
                replacement: reply.into(),
            }));
        } else {
            events.push(Event::Complete);
        }
        Box::new(events.into_iter())
    }
}
#[cfg(target_os = "linux")]
fn scripted(
    project: &Project,
    req: Request,
    reply: Option<&str>,
    expect: &[&str],
) -> Option<Staged> {
    let provider = req.provider;
    dispatch_script(
        project,
        req,
        &Script {
            provider,
            reply,
            expect,
        },
    )
}

#[cfg(target_os = "linux")]
fn dispatch_script(project: &Project, req: Request, adapter: &dyn Adapter) -> Option<Staged> {
    let mut chat = Conversation::default();
    let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
    let h = project.history();
    let prepared = chat
        .prepare_in_chat_with_policy(
            &project.workspace,
            &project.private,
            req,
            &h,
            Some(&cursor),
            true,
            Some("fixture"),
        )
        .unwrap();
    chat.approve_with(
        &prepared.id,
        &project.workspace,
        &project.private,
        &h,
        adapter,
    )
    .unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(25);
    loop {
        assert!(Instant::now() < deadline);
        match project.poll(&mut chat, &prepared.id) {
            Update::Delta { .. } => continue,
            Update::Waiting => std::thread::sleep(std::time::Duration::from_millis(10)),
            Update::Failed { error, .. } => panic!("{error}"),
            Update::Done { staged, .. } => return staged,
            _ => panic!("Turn failed"),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn historical_review_revalidates_remaining_quote_on_both_routes() {
    use crate::workspace::review::Acceptance;
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    for provider in [Provider::Codex, Provider::Cursor] {
        let project = Project::new();
        let file = project.root().join("brief.md");
        let body = "Alpha. Goods are inspected. Bravo.";
        let _fixture = cursor_fixture(&project, &file, body.len());
        let r = seed(&project, provider, body, &["Alpha", "Bravo"]);
        let send = |indices: &[usize], base: &str, reply: Option<&str>, expect: &[&str]| {
            let mut req = request(&project, Route::Ask, "");
            req.provider = provider;
            if reply.is_some() {
                req.mode = Mode::Edit;
            }
            req.review = indices
                .iter()
                .map(|&i| Comment {
                    base: Some(base.into()),
                    ..comment(&r, i)
                })
                .collect();
            scripted(&project, req, reply, expect)
        };
        let Staged::Edit { proposal, .. } = send(
            &[0, 1],
            &r.revision,
            Some(r#"["First term","Second term"]"#),
            &["Alpha", "Bravo"],
        )
        .unwrap() else {
            panic!()
        };
        send(&[0], &r.revision, None, &["pending"]);
        let (_, root, path) = project.workspace.route(&r.path).unwrap();
        let h = project.history();
        let Acceptance::Accepted { revision, .. } =
            accept_chat_hunk(&h, root, &proposal, &proposal.hunks[0].id, &r.path).unwrap()
        else {
            panic!()
        };
        record_review_decision(
            &h,
            &proposal.operation_id,
            &revision,
            "rejected",
            &[proposal.hunks[1].id.clone()],
            &r.path,
        )
        .unwrap();
        send(
            &[0, 1],
            &revision,
            None,
            &["accepted", "rejected", "historical"],
        );
        let reopen = || {
            h.saved_review(
                if provider == Provider::Codex {
                    "codex"
                } else {
                    "cursor"
                },
                "fixture",
            )
            .unwrap()
            .open_report(&project.workspace, &project.private)
            .unwrap()
        };
        let current = reopen();
        let text = root.read(path).unwrap().text.unwrap();
        for (i, expected) in ["First term", "Bravo"].iter().enumerate() {
            let span = &current.locations[&comment(&r, i).finding_id][0];
            assert_eq!(span.revision, revision);
            assert_eq!(&text[span.start..span.end], *expected);
        }
        assert_eq!(current.summary.findings[0].finding.quote, "Alpha");
        assert!(group(&project, provider, &r, &[1]).is_err());
        let Staged::Edit { proposal, .. } =
            send(&[1], &revision, Some("New term"), &["rejected"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(proposal.hunks.len(), 1);
        assert_eq!(proposal.hunks[0].edit.expected, "Bravo");
        assert_eq!(
            proposal.hunks[0].edit.from,
            "First term. Goods are inspected. ".len()
        );
        accept_chat_hunk(&h, root, &proposal, &proposal.hunks[0].id, &r.path).unwrap();
        let twice = reopen();
        let text = root.read(path).unwrap().text.unwrap();
        for (i, expected) in ["First term", "New term"].iter().enumerate() {
            let span = &twice.locations[&comment(&r, i).finding_id][0];
            assert_eq!(&text[span.start..span.end], *expected);
        }
        for body in ["First term. Other.", "Bravo. Bravo."] {
            fs::write(&file, body).unwrap();
            assert!(!reopen().locations.contains_key(&comment(&r, 1).finding_id));
            let mut req = request(&project, Route::Ask, "");
            req.mode = Mode::Edit;
            req.provider = provider;
            req.review = vec![Comment {
                base: Some(root.read(path).unwrap().revision),
                ..comment(&r, 1)
            }];
            assert!(
                prepare(
                    &mut req,
                    Some("fixture"),
                    &project.workspace,
                    &project.private,
                    &h
                )
                .is_err()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Omarchy integration requires isolated Pandoc, bubblewrap and the host user bus"]
fn imported_contract_review_through_decisions() {
    use crate::agent::document_review::{
        FindingStatus::*,
        transport::{Action, Request as BatchRequest, StatusChange, Task},
    };
    use crate::{
        docx::{self, ImportControl},
        workspace::review::Acceptance,
    };
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    for provider in [Provider::Codex, Provider::Cursor] {
        let project = Project::new();
        let original = docx::tests::contract_docx(NOTICE);
        let source = project.root().join("contract.docx");
        fs::write(&source, &original).unwrap();
        let (_, root, _) = project.workspace.route("root-0/contract.docx").unwrap();
        let imported =
            docx::import_docx(root, "contract.docx", "", "review", &ImportControl::new()).unwrap();
        let relative = &imported.markdown_path;
        let path = format!("root-0/{relative}");
        let doc = root.read(relative).unwrap();
        let body = format!("---\ntitle: Internal sentinel\n---\n{}", doc.text.unwrap());
        assert!(body.len() > 49152);
        root.save(relative, &doc.revision, &body).unwrap();
        let revision = root.read(relative).unwrap().revision;
        let driver = if provider == Provider::Cursor {
            "cursor"
        } else {
            "codex"
        };
        let _fixture = cursor_fixture(&project, &source, body.len());
        let h = project.history();
        let batch = |action, binding| {
            let task = Task::prepare(
                &project.workspace,
                &project.private,
                &h,
                BatchRequest {
                    path: path.clone(),
                    revision: revision.clone(),
                    provider: driver.into(),
                    action,
                    model: None,
                    binding,
                },
            )
            .unwrap();
            let approval = (provider == Provider::Cursor).then(|| {
                let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
                cursor::Approval::prepare(
                    cursor_place(&project.workspace, &h, h.generation().unwrap()),
                    &cursor,
                )
                .unwrap()
                .without_persistence()
            });
            task.process(
                "fixture",
                &Script {
                    provider,
                    reply: None,
                    expect: &[],
                },
                approval,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap()
        };
        let inspect = batch(Action::Inspect, None);
        let mut progress = batch(Action::Start, Some(inspect.binding));
        while progress.summary.resumable {
            progress = batch(Action::Resume, Some(progress.binding));
        }
        assert!(progress.summary.omissions.is_empty());
        assert_eq!(progress.summary.processed_bytes, body.len());
        eprintln!(
            "{driver} {} bytes, {} batches, {} findings, {} unresolved",
            body.len(),
            progress.summary.total,
            progress.summary.findings.len(),
            progress.summary.unresolved.len()
        );
        let reopen = || {
            project
                .history()
                .saved_review(driver, "fixture")
                .unwrap()
                .reopen(&project.workspace, &project.private)
                .unwrap()
        };
        let saved = reopen();
        assert_eq!(saved.summary, progress.summary);
        let finding = |q: &str| {
            saved
                .summary
                .findings
                .iter()
                .find(|f| f.finding.quote == q)
                .unwrap()
        };
        let evidence = &finding(NOTICE).evidence[0];
        assert_eq!(&body[evidence.start..evidence.end], NOTICE);
        let mut passages = request(&project, Route::Ask, "");
        passages.provider = provider;
        passages.prompt = "Compare passages".into();
        passages.review = vec![Comment {
            review_id: saved.summary.review_id.clone(),
            finding_id: finding(NOTICE).id.clone(),
            comment: "Is this consistent?".into(),
            base: None,
        }];
        for q in [NOTICE, "Adjacent clause."] {
            let ev = &finding(q).evidence[0];
            let range = SourceMap::new(&body)
                .unwrap()
                .editor_range(ev.start..ev.end)
                .unwrap();
            passages.inline.push(InlineAttachment::Selection {
                at: passages.prompt.len(),
                path: path.clone(),
                base: revision.clone(),
                from: range.start,
                to: range.end,
            });
        }
        scripted(&project, passages, None, &["Is this consistent?"]);
        assert!(!h.load().unwrap().last().unwrap().prompt.contains(NOTICE));
        let send = |quotes: &[&str], prompt: &str, reply: Option<&str>, expect: &[&str]| {
            let mut req = request(&project, Route::Ask, "");
            req.prompt = prompt.into();
            req.provider = provider;
            if reply.is_some() {
                req.mode = Mode::Edit;
            }
            req.review = quotes
                .iter()
                .map(|q| Comment {
                    review_id: saved.summary.review_id.clone(),
                    finding_id: if *q == "all" {
                        "all".into()
                    } else {
                        finding(q).id.clone()
                    },
                    comment: format!("Discuss {q}"),
                    base: Some(reopen().current_revision),
                })
                .collect();
            scripted(&project, req, reply, expect)
        };
        send(
            &["all"],
            "Which risks should I prioritize as the supplier?",
            None,
            &["omissions", "unresolved", "completed", NOTICE],
        );
        send(&[NOTICE], "Explain the notice period", None, &[NOTICE]);
        let other = "Adjacent clause.";
        let Staged::Edit { proposal, .. } = send(
            &[NOTICE, other],
            "Amend both clauses",
            Some(r#"["Give 60 days’ notice.","Replace adjacent clause."]"#),
            &["Discuss Adjacent clause.", "Discuss Give 30"],
        )
        .unwrap() else {
            panic!()
        };
        let Acceptance::Accepted {
            revision: base,
            remaining: Some(next),
            ..
        } = accept_chat_hunk(&h, root, &proposal, &finding(NOTICE).id, &path).unwrap()
        else {
            panic!()
        };
        note_review_decision(
            &h,
            &next.operation_id,
            &base,
            "rejected",
            &[finding(other).id.clone()],
            &path,
        )
        .unwrap();
        let status = |q, status| {
            StatusChange {
                review_id: saved.summary.review_id.clone(),
                finding_id: finding(q).id.clone(),
                status,
            }
            .apply(
                &project.workspace,
                &project.private,
                &project.history(),
                driver,
                "fixture",
            )
            .unwrap()
        };
        status(NOTICE, Resolved);
        status(other, Dismissed);
        let historical = reopen();
        assert!(historical.historical);
        for state in [Resolved, Dismissed, Open] {
            assert_eq!(
                historical
                    .summary
                    .findings
                    .iter()
                    .filter(|f| f.status == state)
                    .count(),
                1
            );
        }
        status(other, Open);
        send(
            &["all"],
            "What remains?",
            None,
            &["accepted", "rejected", "resolved", "open"],
        );
        let Staged::Edit { proposal, .. } = send(
            &[other],
            "Renegotiate only this clause",
            Some("Revised clause."),
            &["rejected", "open"],
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(proposal.hunks.len(), 1);
        assert_eq!(proposal.hunks[0].edit.expected, other);
        assert_eq!(
            root.read(relative).unwrap().text.unwrap(),
            body.replace(NOTICE, "Give 60 days’ notice.")
        );
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Installed Codex app-server with local relay and sandboxed synthetic Cursor CLI"]
fn grouped_amendments_cross_both_transports() {
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    for provider in [Provider::Codex, Provider::Cursor] {
        let project = Project::new();
        let body = "Alpha. Private sentinel. Bravo.";
        let file = project.root().join("brief.md");
        let _fixture = cursor_fixture(&project, &file, body.len());
        let r = seed(&project, provider, body, &["Alpha", "Bravo"]);
        let mut req = request(&project, Route::Ask, "");
        req.mode = Mode::Edit;
        req.provider = provider;
        req.prompt = "Amend contract pair".into();
        req.review = vec![comment(&r, 0), comment(&r, 1)];
        let adapter: Box<dyn Adapter> = match provider {
            Provider::Codex => Box::new(codex::ScriptedAmendments),
            Provider::Cursor => Box::new(cursor::Cursor::new(cursor::auth::AccountStore::new(
                project.temp.join("cursor-accounts"),
            ))),
            _ => unreachable!(),
        };
        let Staged::Edit { proposal, .. } = dispatch_script(&project, req, &*adapter).unwrap()
        else {
            panic!()
        };
        assert_eq!(proposal.hunks.len(), 2);
        assert_eq!(proposal.hunks[0].edit.replacement, "First");
        assert_eq!(proposal.hunks[1].edit.replacement, "Second");
        assert_eq!(fs::read_to_string(&file).unwrap(), body);
    }
}

#[test]
fn legacy_amendment_materializes_verified_finding_ids() {
    let project = Project::new();
    let mut r = seed(&project, Provider::Codex, "Alpha. Bravo.", &["Alpha"]);
    let mut req = request(&project, Route::Ask, "");
    req.mode = Mode::Edit;
    req.provider = Provider::Codex;
    r.id.clear();
    r.snapshot = None;
    let h = project.history();
    h.save_document_review(h.generation().unwrap(), None, &r)
        .unwrap();
    let saved = r.reopen(&project.workspace, &project.private).unwrap();
    req.review = vec![Comment {
        review_id: saved.summary.review_id,
        finding_id: saved.summary.findings[0].id.clone(),
        comment: "Amend".into(),
        base: Some(saved.current_revision),
    }];
    let (ctx, _) = prepare(
        &mut req,
        Some("fixture"),
        &project.workspace,
        &project.private,
        &h,
    )
    .unwrap();
    ctx.revalidate(&h).unwrap();
    let saved = h.saved_review("codex", "fixture").unwrap();
    assert_eq!(saved.snapshot.unwrap().findings[0].id, ctx.targets[0].0);
}

#[test]
fn portable_record_uses_open_notes_without_copying_quotes() {
    use crate::agent::{document_review::FindingStatus, transfer::Record};
    let project = Project::new();
    let r = seed(
        &project,
        Provider::Codex,
        "Original wording. Other clause.",
        &["Original wording", "Other clause"],
    );
    let mut report = r.open_report(&project.workspace, &project.private).unwrap();
    report.summary.findings[0].finding.note = "Notice period".into();
    report.summary.findings[1].status = FindingStatus::Hidden;
    let mut record = Record::new("Continue?", &[]).unwrap();
    record.review(&report);
    let (text, refs) = record.finish().unwrap();
    assert_eq!(refs.len(), 1);
    assert!(
        text.contains("Notice period")
            && !text.contains("Original wording")
            && !text.contains("Other clause")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn provider_transfer_requires_fresh_matching_consent() {
    use crate::agent::{provider::Instance, transfer::preview_fixture};
    let _guard = cursor::ENV_LOCK.lock().unwrap();
    struct Check {
        context: Option<String>,
    }
    impl Adapter for Check {
        fn start(&self, ctx: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
            assert!(
                ctx.followup.is_empty()
                    && ctx.working.is_none()
                    && ctx.selection.is_none()
                    && ctx.research.is_none()
            );
            assert!(
                ctx.state::<codex::DispatchState>()
                    .and_then(|state| state.session.as_ref())
                    .is_none_or(|s| s.handle.is_none())
            );
            assert!(
                ctx.state::<cursor::Approval>()
                    .is_none_or(|a| a.route() == cursor::Route::Fresh)
            );
            assert_eq!(ctx.prompt, "What remains?");
            assert_eq!(ctx.files.len(), usize::from(self.context.is_some()));
            if let Some(text) = &self.context {
                assert_eq!(ctx.files[0].text, *text);
                assert!(
                    text.contains("Supplier review")
                        && text.contains("accepted")
                        && text.contains("Risk Alpha")
                );
                assert!(!text.contains("Secret canary") && !text.contains("original-handle"));
            }
            Box::new([Event::Answer("Done".into()), Event::Complete].into_iter())
        }
    }
    for (source, target) in [
        (Provider::Codex, Provider::Cursor),
        (Provider::Cursor, Provider::Codex),
        (Provider::Cursor, Provider::Opencode),
        (Provider::Opencode, Provider::Cursor),
        (Provider::Codex, Provider::Opencode),
        (Provider::Opencode, Provider::Codex),
    ] {
        for include in [false, true] {
            let project = Project::new();
            let workspace = &project.workspace;
            let private = &project.private;
            let h = project.history();
            let path = project.root().join("brief.md");
            let body = "Alpha. Secret canary.";
            let _fixture = cursor_fixture(&project, &path, body.len());
            let cursor = cursor::auth::AccountStore::new(project.temp.join("cursor-accounts"));
            let r = seed(&project, source, body, &["Alpha"]);
            let route = Instance::new(source, Some("fixture")).route(true);
            let generation = h.scoped_followup(route).unwrap().0;
            let message = Message {
                usage: None,
                provider: source,
                id: "previous".into(),
                prompt: "Supplier review".into(),
                answer: "Secret canary".into(),
                references: 1,
                shareable: false,
                outcome: Outcome::Complete,
                sources: vec![],
                workspace_route: None,
            };
            let account = route.codex_binding().unwrap_or_else(|| "fixture".into());
            let lease = h
                .dispatch_turn(source, &account, &message.id, Some(generation))
                .unwrap();
            h.append(message.clone(), Some(generation)).unwrap();
            h.note_provider_handle(source, &account, generation, &message.id, "original-handle")
                .unwrap();
            h.finish_turn(&message, false).unwrap();
            drop(lease);
            record_review_decision(&h, &message.id, &r.revision, "accepted", &[], &r.path).unwrap();
            let mut chat = Conversation::default();
            let make = || {
                let mut req = request(&project, Route::Ask, "");
                req.prompt = "What remains?".into();
                req.provider = target;
                if target == Provider::Opencode {
                    req.settings.model = Some("opencode/example".into());
                }
                req.research = None;
                req
            };
            let preview = |chat: &mut Conversation| {
                preview_fixture(chat, workspace, private, &h, &make(), include)
            };
            let prepare = |chat: &mut Conversation, req, consent, old, new| {
                chat.prepare_transfer(
                    workspace,
                    private,
                    &h,
                    req,
                    consent,
                    crate::agent::transfer::TransferRoute {
                        source: Some(old),
                        target: new,
                        cursor_accounts: &cursor,
                    },
                )
            };
            let (declined, _) = preview(&mut chat);
            chat.decline_transfer(&declined.token);
            assert!(prepare(&mut chat, make(), declined, "fixture", "fixture").is_err());
            for (old, new) in [("changed", "fixture"), ("fixture", "changed")] {
                let (consent, _) = preview(&mut chat);
                assert!(prepare(&mut chat, make(), consent, old, new).is_err());
            }
            let (consent, _) = preview(&mut chat);
            let mut changed = make();
            changed.prompt = "Another question".into();
            assert!(prepare(&mut chat, changed, consent, "fixture", "fixture").is_err());
            let (consent, _) = preview(&mut chat);
            let req = make();
            let moved = project.root().join("removed.md");
            fs::rename(&path, &moved).unwrap();
            assert!(prepare(&mut chat, req, consent, "fixture", "fixture").is_err());
            fs::rename(&moved, &path).unwrap();
            assert_eq!(h.generation().unwrap(), generation);
            assert_eq!(h.load().unwrap().len(), 1);
            let (consent, context) = preview(&mut chat);
            assert!(context.is_some());
            let prepared = prepare(&mut chat, make(), consent, "fixture", "fixture").unwrap();
            assert!(prepared.history_revision.unwrap() > generation);
            chat.approve_with(
                &prepared.id,
                workspace,
                private,
                &h,
                &Check {
                    context: if include { context } else { None },
                },
            )
            .unwrap();
            let mut update = project.poll(&mut chat, &prepared.id);
            if matches!(update, Update::Delta { .. }) {
                update = project.poll(&mut chat, &prepared.id);
            }
            assert!(matches!(update, Update::Done { .. }));
            assert_eq!(h.load().unwrap().len(), 2);
            assert!(h.working_decisions().unwrap().is_empty());
            // A second process may already have populated the new generation.
            let error = h
                .dispatch_transfer(target, "fixture", "competing", prepared.history_revision)
                .err()
                .expect("an occupied destination must reject transfer");
            assert!(error.to_string().contains("Preview the transfer again"));
        }
    }
}

#[cfg(all(feature = "acp-prototype", target_os = "linux"))]
#[test]
#[ignore = "requires installed OpenCode, bubblewrap and Python"]
fn opencode_amendment_acceptance_and_scoped_history() {
    let project = Project::new();
    let provider = Provider::Opencode;
    let body = "Alpha. Private sentinel. Bravo.";
    let r = seed(&project, provider, body, &["Alpha", "Bravo"]);
    let mut req = request(&project, Route::Ask, "");
    req.mode = Mode::Edit;
    req.provider = provider;
    req.prompt = "Amend contract pair".into();
    req.review = vec![comment(&r, 0), comment(&r, 1)];
    let Staged::Edit { proposal, .. } =
        dispatch_script(&project, req, &acp::installed_fixture()).unwrap()
    else {
        panic!()
    };
    let file = project.root().join("brief.md");
    assert_eq!(fs::read_to_string(&file).unwrap(), body);
    assert_eq!(proposal.hunks.len(), 2);
    let (_, root, _) = project.workspace.route(&r.path).unwrap();
    let h = project.history();
    assert!(matches!(
        accept_chat_hunk(&h, root, &proposal, &proposal.hunks[0].id, &r.path).unwrap(),
        Acceptance::Accepted { .. }
    ));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "First. Private sentinel. Bravo."
    );
    let reopened = project.history();
    assert!(
        reopened
            .saved_review("opencode", "fixture")
            .unwrap()
            .open_report(&project.workspace, &project.private)
            .unwrap()
            .historical
    );
    let route = |subject| provider::Instance::new(provider, Some(subject)).route(true);
    let (_, turns) = reopened.scoped_followup(route("fixture")).unwrap();
    assert_eq!(turns.len(), 1);
    assert!(turns[0].prompt.contains("Amend contract pair"));
    assert!(
        reopened
            .scoped_followup(route("different"))
            .unwrap()
            .1
            .is_empty()
    );
    assert_eq!(reopened.load().unwrap().len(), 1);
}
