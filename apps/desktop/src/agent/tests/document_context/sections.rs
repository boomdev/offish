use super::{Project, range_reads::start};
use crate::workspace::research::{Grant, ResearchRequest};
use serde_json::{Value, json};
use std::{
    io,
    sync::{Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

fn call(grant: &Mutex<Grant>, key: &str, request: Value) -> io::Result<Value> {
    let request: ResearchRequest = serde_json::from_value(request)?;
    let (ok, reply) = grant.lock().unwrap().respond(
        key,
        &request,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(5),
    )?;
    assert!(ok && reply.len() <= 8192);
    Ok(serde_json::from_str(&reply)?)
}

#[test]
fn lookup_distinguishes_numbers_duplicates_missing_targets_and_cycles() {
    let project = Project::new();
    let body = format!(
        "{}\n\n# Clause 7.2 Fees\nSee Section 8.\n## 7.20 Other\n# 8 Notice\nSee Clause 7.2.\n# Annex A\n## 7.2 Different terms\n",
        "x".repeat(50000)
    );
    let (_chat, grant, id) = start(&project, &body);
    let lookup = |key: &str, target: &str, trail: &[usize]| {
        call(
            &grant,
            key,
            json!({"tool":"lookup_reference","id":id,"target":target,"trail":trail}),
        )
        .unwrap()
    };
    let matches = lookup("a", "§ 7.2", &[]);
    assert_eq!(matches["status"], "ambiguous");
    assert_eq!(matches["count"], 2);
    assert_eq!(matches["sections"][0]["title"], "Clause 7.2 Fees");
    assert_eq!(
        matches["sections"][1]["parent"],
        body.find("# Annex A").unwrap()
    );
    assert!(!matches.to_string().contains("See Section"));
    assert_eq!(lookup("missing", "Clause 7", &[])["status"], "missing");
    assert_eq!(
        lookup("specific", "clause 7.2 fees", &[])["status"],
        "resolved"
    );
    let fees = body.find("# Clause").unwrap();
    let notice = lookup("forward", "Section 8", &[fees]);
    assert_eq!(notice["status"], "resolved");
    let at = notice["sections"][0]["start"].as_u64().unwrap() as usize;
    let back = lookup("back", "Clause 7.2 Fees", &[fees, at]);
    assert_eq!(back["status"], "cycle");
}

#[test]
fn outline_pages_keep_body_private_and_sections_stop_before_children() {
    let project = Project::new();
    let mut body = format!(
        "\u{feff}---\r\n# Hidden\r\n---\r\n{}\r\n\r\n",
        "INTRO".repeat(10000)
    );
    let start_at = body.len();
    let own = format!(
        "# Fees\r\n{}\r\n\r\n| A | B |\r\n| --- | --- |\r\n| 1 | 2 |\r\n\r\n",
        "😀œ\\\"".repeat(1000)
    );
    body.push_str(&own);
    for i in 0..20 {
        body.push_str(&format!("## Annex {i}\r\nCHILD-SECRET\r\n"));
    }
    let (_chat, grant, id) = start(&project, &body);
    let page = call(&grant, "a", json!({"tool":"document_outline","id":id})).unwrap();
    assert_eq!(page["count"], 22);
    assert_eq!(page["sections"][1]["start"], start_at);
    assert_eq!(page["sections"][1]["tables"], 1);
    assert_eq!(page["sections"][1]["subtree_end"], body.len());
    assert!(page["sections"][0]["title"].is_null());
    assert!(
        !["Hidden", "INTRO", "CHILD-SECRET"]
            .iter()
            .any(|s| page.to_string().contains(s))
    );
    let last = call(
        &grant,
        "b",
        json!({"tool":"document_outline","id":id,"from":page["next"]}),
    )
    .unwrap();
    assert_eq!(last["sections"][0]["start"], page["next"]);
    assert_eq!(
        last["sections"].as_array().unwrap().len() + page["sections"].as_array().unwrap().len(),
        22
    );
    assert!(last["next"].is_null());
    let first = call(
        &grant,
        "c",
        json!({"tool":"read_section","id":id,"start":start_at}),
    )
    .unwrap();
    assert_eq!(first["truncated"], true);
    let second = call(
        &grant,
        "d",
        json!({"tool":"read_section","id":id,"start":start_at,"offset":first["next"]}),
    )
    .unwrap();
    assert_eq!(second["truncated"], false);
    assert!(second["next"].is_null());
    assert_eq!(
        first["text"].as_str().unwrap().to_owned() + second["text"].as_str().unwrap(),
        own
    );
    assert!(
        call(
            &grant,
            "e",
            json!({"tool":"read_section","id":id,"start":start_at,"offset":start_at+own.len()})
        )
        .is_err()
    );
}

#[test]
fn navigation_rechecks_access_and_cannot_substitute_a_path_or_revision() {
    let project = Project::new();
    let body = format!("# Notice\n{}", "x".repeat(50000));
    for tool in ["document_outline", "read_section", "lookup_reference"] {
        let (_chat, grant, id) = start(&project, &body);
        let mut req = json!({"tool":tool,"id":"root-0/brief.md"});
        if tool == "read_section" {
            req["start"] = json!(0);
        }
        if tool == "lookup_reference" {
            req["target"] = json!("Notice");
        }
        assert!(call(&grant, "path", req.clone()).is_err());
        req["id"] = json!(id);
        let mut extra = req.clone();
        extra["path"] = json!("root-0/brief.md");
        assert!(call(&grant, "extra", extra).is_err());
        std::fs::write(
            project.root().join("brief.md"),
            body.replace("Notice", "Secret"),
        )
        .unwrap();
        assert!(
            call(&grant, "changed", req.clone())
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        assert!(call(&grant, "revoked", req).is_err());
        let guard = grant.lock().unwrap();
        assert!(guard.sources.is_empty() && guard.documents.is_empty());
    }
}

#[test]
fn lookup_pages_keep_global_ambiguity_and_distinguish_annexes() {
    let project = Project::new();
    let body = format!(
        "{}\n\n# Annex 1\n# Article 1 Scope\n{}",
        "x".repeat(50000),
        format!("## Clause 1 {}\n", "😀".repeat(200)).repeat(17)
    );
    let (_chat, grant, id) = start(&project, &body);
    let req = json!({"tool":"lookup_reference","target":"Clause 1","id":id});
    let first = call(&grant, "a", req.clone()).unwrap();
    assert_eq!(first["count"], 17);
    assert_eq!(first["status"], "ambiguous");
    assert_eq!(first["sections"][0]["title_truncated"], true);
    let mut more = req;
    more["from"] = first["next"].clone();
    let last = call(&grant, "b", more.clone()).unwrap();
    assert_eq!(last["status"], "ambiguous");
    assert!(last["next"].is_null());
    more["target"] = json!("Annex 1");
    assert!(call(&grant, "c", more).is_err());
    let article = call(
        &grant,
        "d",
        json!({"tool":"lookup_reference","id":id,"target":"Article 1"}),
    )
    .unwrap();
    assert_eq!(article["status"], "resolved");
    assert_eq!(article["sections"][0]["title"], "Article 1 Scope");
}

#[test]
fn revoked_grants_cannot_read_sections_or_headings() {
    let project = Project::new();
    let (mut chat, grant, id) = start(&project, &format!("# Annex A\n{}", "x".repeat(50000)));
    chat.revoke();
    for request in [
        json!({"tool":"document_outline","id":id}),
        json!({"tool":"read_section","id":id,"start":0}),
        json!({"tool":"lookup_reference","id":id,"target":"Annex A"}),
    ] {
        assert!(call(&grant, request["tool"].as_str().unwrap(), request.clone()).is_err());
    }
    assert!(grant.lock().unwrap().sources.is_empty());
}
