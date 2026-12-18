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
