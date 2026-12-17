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
fn paging_cannot_extend_the_research_allowance() {
    let project = Project::new();
    fs::write(project.root().join("many.md"), "expiry\n".repeat(50)).unwrap();
    let grant = grant(&project);
    let mut args = json!({"query":"expiry"});
    for page in 0..5 {
        let reply = search(&grant, &format!("page-{page}"), args.clone()).unwrap();
        args["cursor"] = json!(cursor(&reply));
    }
    let failure = search(&grant, "over", args).unwrap_err();
    assert!(failure.to_string().contains("Coverage may be incomplete"));
    assert_eq!(grant.lock().unwrap().sources.len(), 40);
}
