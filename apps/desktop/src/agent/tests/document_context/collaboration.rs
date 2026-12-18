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
        if provider == Provider::Cursor {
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
        for status in [Dismissed, Open, Resolved] {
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
        assert_eq!(ctx.files.len(), 1);
        let file = &ctx.files[0];
        assert_eq!(file.path, "review.json");
        assert!(!file.text.contains("Goods are inspected"));
        for needle in self.expect {
            assert!(file.text.contains(needle), "Missing {needle}");
        }
        assert_eq!(ctx.cursor.is_some(), self.provider == Provider::Cursor);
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
        &Script {
            provider,
            reply,
            expect,
        },
    )
    .unwrap();
    loop {
        match project.poll(&mut chat, &prepared.id) {
            Update::Delta { .. } | Update::Waiting => continue,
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
        for body in ["First term. Other.", "Bravo. Bravo."] {
            fs::write(&file, body).unwrap();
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
