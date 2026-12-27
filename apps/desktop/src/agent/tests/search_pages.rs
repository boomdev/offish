use super::*;
use crate::workspace::research::Grant;
use serde_json::{Value, json};
use std::sync::{Mutex, atomic::AtomicBool};
use std::time::{Duration, Instant};

fn grant(project: &Project) -> Mutex<Grant> {
    let mut grant = Grant::prepare(
        &project.workspace,
        &project.private,
        "workspace",
        None,
        false,
    )
    .unwrap();
    grant.explicit_capture = true;
    Mutex::new(grant)
}

fn search(grant: &Mutex<Grant>, call: &str, args: Value) -> io::Result<String> {
    let frame = json!({
        "method":"item/tool/call","id":call,
        "params":{"threadId":"t","turnId":"a","callId":call,"tool":"search_text","arguments":args}
    });
    let reply = codex::research_call(
        grant,
        Some("t"),
        Some("a"),
        &frame,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(3),
    )?;
    Ok(reply["result"]["contentItems"][0]["text"]
        .as_str()
        .unwrap()
        .into())
}

fn cursor(reply: &str) -> &str {
    let id = reply
        .lines()
        .last()
        .unwrap()
        .strip_prefix("[next cursor=")
        .unwrap()
        .strip_suffix(']')
        .unwrap();
    assert_eq!(id.len(), 32);
    id
}

#[test]
fn repeated_literals_page_through_a_line_then_another_root() {
    let mut project = Project::new();
    let second = project.temp.join("second");
    fs::create_dir(&second).unwrap();
    let mut record = project.workspace.record.clone();
    record.roots.push(second.clone());
    project
        .workspace
        .extend(record, &project.temp.join("recovery"));
    let body = format!("Café+ café+\r\n{}{}", "😀".repeat(2200), "CAFÉ+ ".repeat(9));
    fs::write(project.root().join("terms.md"), &body).unwrap();
    fs::write(project.root().join("refs/blocked.txt"), "café+ SECRET").unwrap();
    fs::write(second.join("b.md"), "café+ final").unwrap();
    fs::write(second.join("a.md"), "café+ first").unwrap();
    let grant = grant(&project);
    let exact = search(&grant, "exact", json!({"query":"Café+"})).unwrap();
    assert_eq!(exact.lines().count(), 1);
    assert!(exact.contains("terms.md:1-1 [byte 0]"));
    let mut args = json!({"query":"café+","case_sensitive":false});
    let first = search(&grant, "first", args.clone()).unwrap();
    assert_eq!(first.lines().count(), 9);
    assert!(first.contains("terms.md:1-1 [byte 7]"));
    assert!(first.contains("…") && first.len() <= 8192);
    args["cursor"] = json!(cursor(&first));
    let last = search(&grant, "last", args.clone()).unwrap();
    assert_eq!(last.lines().count(), 5);
    assert!(!last.contains("next cursor") && !last.contains("SECRET"));
    let rows = format!("{first}\n{last}");
    let offsets: Vec<usize> = rows
        .lines()
        .filter(|row| row.starts_with("root-0/terms.md:2-2 "))
        .map(|row| {
            row.split("[byte ")
                .nth(1)
                .unwrap()
                .split(']')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(
        offsets,
        body.match_indices("CAFÉ+")
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    );
    assert!(last.find("root-1/a.md").unwrap() < last.find("root-1/b.md").unwrap());
    assert_eq!(grant.lock().unwrap().sources.len(), 14);
    assert!(search(&grant, "replay", args).is_err());
    let by_name = search(
        &grant,
        "path",
        json!({"query":"TERMS.MD","case_sensitive":false}),
    )
    .unwrap();
    assert!(by_name.contains("root-0/terms.md"));
}

#[test]
fn cursors_reject_foreign_queries_changed_files_and_lost_access() {
    for change in ["rewrite", "insert", "ignore"] {
        let project = Project::new();
        let file = project.root().join("terms.md");
        fs::write(&file, "Notice\n".repeat(9)).unwrap();
        let current = grant(&project);
        let first = search(&current, "one", json!({"query":"Notice"})).unwrap();
        let args = json!({"query":"Notice","cursor":cursor(&first)});
        assert!(search(&grant(&project), "foreign", args.clone()).is_err());
        assert!(
            search(
                &current,
                "case",
                json!({"query":"Notice","case_sensitive":false,"cursor":cursor(&first)})
            )
            .is_err()
        );
        assert!(
            search(
                &current,
                "other",
                json!({"query":"root-0/","cursor":cursor(&first)})
            )
            .is_err()
        );
        match change {
            "rewrite" => fs::write(&file, "Notice!\n".repeat(9)).unwrap(),
            "insert" => fs::write(project.root().join("a.md"), "Notice").unwrap(),
            _ => fs::write(project.root().join(".offishignore"), "terms.md\n").unwrap(),
        }
        let error = search(&current, "two", args).unwrap_err();
        assert!(
            error.to_string().contains("Restart the search"),
            "{change}: {error}"
        );
        assert_eq!(current.lock().unwrap().sources.len(), 8);
    }
}

#[test]
fn exact_page_has_no_phantom_cursor_and_options_are_strict() {
    let project = Project::new();
    fs::write(project.root().join("eight.md"), "term.*\n".repeat(8)).unwrap();
    let grant = grant(&project);
    let page = search(&grant, "one", json!({"query":"term.*"})).unwrap();
    assert_eq!(page.lines().count(), 8);
    assert!(!page.contains("cursor"));
    for args in [
        json!({"query":"term","path":"root-0/brief.md"}),
        json!({"query":"term","case_sensitive":"false"}),
        json!({"query":"term","cursor":8}),
    ] {
        assert!(search(&grant, "bad", args).is_err());
    }
    assert_eq!(
        search(&grant, "none", json!({"query":"TERM.*"})).unwrap(),
        "No matches."
    );
}

#[test]
fn byte_limit_splits_wide_hits_without_clipping_the_match() {
    let project = Project::new();
    // Unicode simple folding maps a three-byte Kelvin sign to a one-byte k.
    let term = "K".repeat(240);
    let line = format!("{}{term}{}\n", "a".repeat(300), "b".repeat(300));
    fs::write(project.root().join("wide.md"), line.repeat(8)).unwrap();
    let grant = grant(&project);
    let mut args = json!({"query":"k".repeat(240),"case_sensitive":false});
    let first = search(&grant, "wide", args.clone()).unwrap();
    assert!(first.len() <= 8192);
    args["cursor"] = json!(cursor(&first));
    let last = search(&grant, "rest", args).unwrap();
    assert!(last.len() <= 8192 && !last.contains("next cursor"));
    assert_eq!(
        first.matches(&term).count() + last.matches(&term).count(),
        8
    );
    assert_eq!(grant.lock().unwrap().sources.len(), 8);
}

#[test]
fn paging_continues_until_the_last_match() {
    let project = Project::new();
    fs::write(project.root().join("many.md"), "expiry\n".repeat(50)).unwrap();
    let grant = grant(&project);
    let mut args = json!({"query":"expiry"});
    for page in 0..5 {
        let reply = search(&grant, &format!("page-{page}"), args.clone()).unwrap();
        args["cursor"] = json!(cursor(&reply));
    }
    let sixth = search(&grant, "sixth", args.clone()).unwrap();
    args["cursor"] = json!(cursor(&sixth));
    let last = search(&grant, "last", args).unwrap();
    assert!(!last.contains("next cursor"));
    assert_eq!(grant.lock().unwrap().sources.len(), 50);
}

#[test]
fn folder_pages_and_search_reach_beyond_the_old_visit_and_disk_limits() {
    let project = Project::new();
    let dir = project.root().join("many");
    fs::create_dir(&dir).unwrap();
    // Ignored entries still have to be visited during enumeration.
    for i in 0..2001 {
        fs::write(dir.join(format!(".hidden-{i}")), "").unwrap();
    }
    for i in 0..210 {
        fs::write(dir.join(format!("note-{i:03}.txt")), "").unwrap();
    }
    fs::write(
        dir.join("z.md"),
        format!("{}\nLATE-WITNESS", "x".repeat(8 * 1024 * 1024)),
    )
    .unwrap();
    let grant = grant(&project);
    let mut args = json!({"query":"root-0/many/"});
    let first = search(&grant, "list", args.clone()).unwrap();
    assert!(!first.contains(".hidden"));
    args["cursor"] = json!(cursor(&first));
    let last = search(&grant, "more", args.clone()).unwrap();
    assert!(last.contains("root-0/many/z.md"));
    assert!(!last.contains("next cursor"));
    assert!(search(&grant, "reuse", args).is_err());
    let found = search(&grant, "search", json!({"query":"LATE-WITNESS"})).unwrap();
    assert!(found.contains("root-0/many/z.md:2-2"));
}

#[test]
fn excerpt_continuation_reads_long_lines_and_preserves_utf8_and_crlf() {
    let project = Project::new();
    let path = "root-0/long.txt";
    let text = format!("{}\r\n{}", "😀".repeat(22_000), "Line\r\n".repeat(100));
    fs::write(project.root().join("long.txt"), &text).unwrap();
    let grant = grant(&project);
    let mut args = json!({"path":path, "start_line":1,"end_line":101});
    let mut joined = String::new();
    loop {
        let id = format!("read-{}", joined.len());
        let reply = codex::research_call(&grant, Some("t"), Some("a"), &json!({
            "method":"item/tool/call","id":id,
            "params":{"threadId":"t","turnId":"a","callId":id,"tool":"read_excerpt","arguments":args}
        }), &AtomicBool::new(false), Instant::now()+Duration::from_secs(3)).unwrap();
        let reply = reply["result"]["contentItems"][0]["text"].as_str().unwrap();
        assert!(reply.len() <= 8192);
        let (header, body) = reply.split_once("] ").unwrap();
        let evidence_id = header.split_once("[evidence=").unwrap().1;
        let mut current = grant.lock().unwrap();
        let source = current.sources.last().unwrap().evidence.as_ref().unwrap();
        assert_eq!(source.id, evidence_id);
        assert_eq!(source.start, joined.len());
        assert_eq!(
            current.resolve_citations(&format!("[[cite:{evidence_id}]]")),
            format!("[Source {}]", current.sources.len())
        );
        drop(current);
        if let Some((chunk, next)) = body.rsplit_once("\n[next offset=") {
            assert!(!chunk.ends_with('\r'));
            joined.push_str(chunk);
            let at = next.strip_suffix(']').unwrap().parse::<usize>().unwrap();
            assert_eq!(at, joined.len());
            args["offset"] = json!(at);
        } else {
            joined.push_str(body);
            break;
        }
    }
    assert_eq!(joined, text);
}

#[test]
fn excerpt_rejects_mixed_revisions_and_search_reports_omissions() {
    let project = Project::new();
    let path = project.root().join("revision.txt");
    fs::write(&path, "a".repeat(12_000)).unwrap();
    let grant = grant(&project);
    let read = |call: &str, offset: Option<usize>| {
        let frame = json!({
            "method":"item/tool/call","id":call,
            "params":{"threadId":"t","turnId":"a","callId":call,"tool":"read_excerpt",
            "arguments":{"path":"root-0/revision.txt","start_line":1,"end_line":1,"offset":offset}}
        });
        codex::research_call(
            &grant,
            Some("t"),
            Some("a"),
            &frame,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(3),
        )
    };
    let first = read("first", None).unwrap();
    let page = first["result"]["contentItems"][0]["text"].as_str().unwrap();
    let next = page
        .rsplit_once("offset=")
        .unwrap()
        .1
        .trim_end_matches(']')
        .parse()
        .unwrap();
    fs::write(&path, "b".repeat(12_000)).unwrap();
    assert!(read("second", Some(next)).is_err());
    fs::write(&path, [0xff]).unwrap();
    let reply = search(&grant, "search", json!({"query":"none"})).unwrap();
    assert!(reply.contains("Incomplete search"));
}

#[test]
fn rejected_quote_does_not_redirect_a_marker_to_the_next_valid_source() {
    let project = Project::new();
    let grant = grant(&project);
    let mut grant = grant.lock().unwrap();
    let (manifest, _watch) = grant
        .project(
            &project.temp.join("view"),
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
    let quote = |line: &str| workspace::Quote {
        path: "root-0/refs/assumptions.md".into(),
        line: 1,
        quote: line.into(),
    };
    let mut answer = "Wrong [[cite:1]]. Right [[cite:2]].".to_owned();
    grant.sources =
        workspace::verify_quotes(&manifest, vec![quote("Wrong"), quote(REF)], &mut answer);
    assert_eq!(grant.sources.len(), 1);
    let answer = grant.resolve_citations(&answer);
    assert!(answer.starts_with("Wrong [unverified citation]. Right [Source 1]."));
    assert!(answer.contains("could not verify"));
}
