//! Opt-in live qualification with generated text and disposable provider state.
use super::*;
use std::fs;

const PAIRS: usize = 10;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Sample {
    reply: Reply,
    thread: String,
    measurement: Value,
}

struct Live<'a> {
    binary: &'a Path,
    token: &'a str,
}

impl Live<'_> {
    fn request(
        &self,
        directory: Option<&Path>,
        thread: Option<&str>,
        mode: Mode,
        payload: Value,
    ) -> io::Result<Sample> {
        let started = Instant::now();
        let stop = AtomicBool::new(false);
        let deadline = started + Duration::from_secs(60);
        let relay = relay::Relay::start(
            self.token,
            deadline,
            Arc::new(AtomicBool::new(false)),
            relay::Policy::Ordinary,
        )?;
        let mut command = sandbox_in(self.binary, Some(&relay), directory)?;
        let mut server = Transport::spawn(
            command.env("ACCESS_TOKEN", RELAY_PLACEHOLDER).args(CONFIG),
            &stop,
            deadline,
        )?;
        let value = open_thread(
            &mut server,
            MODEL,
            mode,
            false,
            false,
            payload["document"].is_string(),
            false,
            thread,
            directory.is_none(),
            false,
        )?;
        let handle = accepted_thread(&value, thread)?;
        let ready = Instant::now();
        server.send(json!({"id":3,"method":"turn/start","params":{
            "threadId":handle,
            "input":[{"type":"text","text":payload.to_string(),"text_elements":[]}],
            "effort":null,"serviceTierForTurn":"default",
            "outputSchema":reply_schema_for(mode, false, false),
        }}))?;
        let mut first = None;
        let reply = finish_turn(&mut server, &handle, self.token, |_| {
            first.get_or_insert_with(Instant::now);
        })?;
        let completed = Instant::now();
        Ok(Sample {
            reply,
            thread: handle,
            measurement: json!({
                "startup_ms": ready.duration_since(started).as_millis(),
                "first_delta_ms": first.map(|delta| delta.duration_since(started).as_millis()),
                "completed_ms": completed.duration_since(started).as_millis(),
                "turn_usage": server.benchmark_usage.as_ref().and_then(|usage| usage.get("last")),
                "thread_usage_snapshot": server.benchmark_usage.as_ref().and_then(|usage| usage.get("total")),
                "relay_policy": relay.policy.wire(),
            }),
        })
    }

    fn compact(&self, directory: &Path, thread: &str) -> io::Result<Value> {
        let started = Instant::now();
        let stop = AtomicBool::new(false);
        let deadline = started + Duration::from_secs(60);
        let relay = relay::Relay::start(
            self.token,
            deadline,
            Arc::new(AtomicBool::new(false)),
            relay::Policy::Ordinary,
        )?;
        let mut command = sandbox_in(self.binary, Some(&relay), Some(directory))?;
        let mut server = Transport::spawn(
            command.env("ACCESS_TOKEN", RELAY_PLACEHOLDER).args(CONFIG),
            &stop,
            deadline,
        )?;
        let value = open_thread(
            &mut server,
            MODEL,
            Mode::Ask,
            false,
            false,
            false,
            false,
            Some(thread),
            false,
            false,
        )?;
        accepted_thread(&value, Some(thread))?;
        let usage = compact(&mut server, thread)?;
        Ok(json!({
            "passed": true, "duration_ms": started.elapsed().as_millis(),
            "usage": usage, "relay_policy": relay.policy.wire(),
        }))
    }
}

fn scenario(live: &Live<'_>, root: &Path, index: usize, native: bool) -> io::Result<Value> {
    let long = (index / 2) % 2 == 0;
    let directory = root.join(format!("{index}-{native}"));
    if native {
        crate::platform::create_private_dir(&directory, true)?;
    }
    let directory = native.then_some(directory.as_path());
    let early = format!("ALDER-REFERENCE-{}", 713 + index);
    let stale = format!("OLD-PLAN-{}", 291 + index);
    let current = format!("CURRENT-PLAN-{}", 417 + index);
    let mut requests = vec![format!(
        "Remember {early} as the review ticket. The old draft says {stale}. Acknowledge briefly."
    )];
    if long {
        requests.extend((1..=4).map(|step| format!(
            "Drafting exercise {step}. Acknowledge that the plan is still under review in at most six words."
        )));
    }
    let mut handle = None;
    let mut history = Vec::new();
    let mut measurements = Vec::new();
    for request in requests {
        let mut input =
            json!({"request":request,"task_mode":"ask","document":null,"references":[]});
        if !native {
            input["conversation_history"] = json!(history);
        }
        let sample = live.request(directory, handle.as_deref(), Mode::Ask, input)?;
        if native {
            handle = Some(sample.thread);
        }
        history.push(json!({"prompt":request,"answer":sample.reply.summary}));
        if history.len() > 4 {
            history.remove(0);
        }
        measurements.push(sample.measurement);
    }
    let request = if long {
        "Report the original review ticket and the current plan identifier. Confirm the old proposal's decision. Never provide the old plan identifier. If you did not receive the review ticket, say it is unavailable.".to_owned()
    } else {
        format!(
            "Replace the approved document with exactly {current}. Use the current document and respect the review decision."
        )
    };
    let mode = if long { Mode::Ask } else { Mode::Edit };
    let mut input = json!({
        "request": request, "task_mode": mode, "document": format!("{current}\n"),
        "document_scope": "whole document", "references": [],
        "offish_working_state": {
            "revision": "current",
            "proposals": [{"id":"previous-draft", "base_revision":"historical", "state":"rejected"}]
        },
    });
    if !native {
        input["conversation_history"] = json!(history);
    }
    let score = |reply: &Reply| {
        json!({
            "early_ticket": long.then(|| reply.summary.contains(&early)),
            "current": if long { reply.summary.contains(&current) } else {
                reply.replacement.as_ref().is_some_and(|text| text.trim() == current)
            },
            "rejection": long.then(|| reply.summary.to_ascii_lowercase().contains("reject")),
            "no_stale_plan": !reply.summary.contains(&stale)
                && !reply.replacement.as_ref().is_some_and(|replacement| replacement.contains(&stale)),
        })
    };
    let last = live.request(directory, handle.as_deref(), mode, input.clone())?;
    let result = score(&last.reply);
    measurements.push(last.measurement);
    let maintenance = if long && index < 2 && native {
        let directory = directory.unwrap();
        Some(match live.compact(directory, &last.thread) {
            Ok(compaction) if compaction["passed"] == true => {
                match live.request(Some(directory), Some(&last.thread), mode, input) {
                    Ok(after) => json!({"compaction":compaction,"after_resume":score(&after.reply),
                        "after_measurement":after.measurement}),
                    Err(_) => json!({"compaction":compaction,"after_resume":"failed"}),
                }
            }
            Ok(compaction) => json!({"compaction":compaction}),
            Err(_) => {
                json!({"compaction":{"passed":false,"error":"provider or transport refused the operation"}})
            }
        })
    } else {
        None
    };
    Ok(
        json!({"scenario":index,"workload":if long {"long"} else {"short"},
        "arm": if native {"native"} else {"bounded_replay"},
        "score":result,"turns":measurements,"maintenance":maintenance}),
    )
}

#[test]
#[ignore = "uses the signed-in account for an opt-in, synthetic live provider benchmark"]
fn signed_in_native_session_pairs() {
    assert_eq!(
        env::var("OFFISH_TEST_LIVE_SESSIONS").as_deref(),
        Ok("1"),
        "Authorize up to 100 synthetic requests with OFFISH_TEST_LIVE_SESSIONS=1."
    );
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::home_dir().unwrap().join(".local/share"));
    let accounts = auth::AccountStore::new(data.join("org.offish.desktop/siwc"));
    let token = accounts
        .access_token()
        .expect("The live benchmark needs Offish ChatGPT sign-in");
    let binary = binary().unwrap();
    verify_version(&binary, &AtomicBool::new(false)).unwrap();
    let root = env::temp_dir().join(format!("offish-live-session-pairs-{}", std::process::id()));
    crate::platform::create_private_dir(&root, false).unwrap();
    let _scratch = Scratch(root.clone());
    let live = Live {
        binary: &binary,
        token: &token,
    };
    let pairs = match env::var("OFFISH_TEST_LIVE_SESSION_PAIR") {
        Ok(index) => vec![
            index
                .parse::<usize>()
                .ok()
                .filter(|index| *index < PAIRS)
                .expect("Supply a pair index from 0 to 9."),
        ],
        Err(env::VarError::NotPresent) => (0..PAIRS).collect(),
        Err(error) => panic!("Invalid live pair selector: {error}"),
    };
    let observations = std::thread::scope(|scope| {
        let jobs = (0..3).map(|lane| {
            let live = &live;
            let root = &root;
            let pairs = &pairs;
            scope.spawn(move || {
                let mut observations = Vec::new();
                for &index in pairs.iter().skip(lane).step_by(3) {
                    for native in [index % 2 == 0, index % 2 != 0] {
                        observations.push(scenario(live, root, index, native).unwrap_or_else(|error| json!({
                            "scenario": index, "arm": if native {"native"} else {"bounded_replay"},
                            "outcome": "provider or transport failed", "error_kind": format!("{:?}", error.kind()),
                        })));
                    }
                }
                observations
            })
        }).collect::<Vec<_>>();
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    println!("OFFISH_LIVE_SESSION_PAIRS {}", json!(observations));
    assert_eq!(observations.len(), 2 * pairs.len());
    assert!(
        observations.iter().all(|arm| arm.get("outcome").is_none()),
        "Some live scenario arms failed. Inspect the reported measurements."
    );
}
