//! Experimental ACP v1 client. No desktop driver, credentials or session ledger.
use super::{Adapter, Event, Mode, ProviderContext};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 256 * 1024;
const BUDGET: usize = 2 * 1024 * 1024;
const OPENCODE: &[&str] = &["/usr/bin/opencode", "acp"];

fn invalid() -> io::Error {
    io::Error::other("Invalid or unsupported ACP exchange.")
}

struct Session {
    child: Child,
    tx: SyncSender<Vec<u8>>,
    rx: Receiver<Value>,
    deadline: Instant,
    id: String,
    models: Vec<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Killing the namespace supervisor also tears down descendants.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    fn launch(command: &[&str]) -> io::Result<Self> {
        // Only expose system runtime files. No workspace, host home, sockets,
        // configuration, inherited environment or shared networking.
        let mut child = Command::new("/usr/bin/bwrap")
            .env_clear()
            .current_dir("/")
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--clearenv",
                "--setenv",
                "HOME",
                "/home/test",
                "--setenv",
                "PATH",
                "/usr/bin",
                "--setenv",
                "OPENCODE_DISABLE_MODELS_FETCH",
                "true",
                "--setenv",
                "OPENCODE_DISABLE_AUTOUPDATE",
                "true",
                "--ro-bind",
                "/usr/bin",
                "/usr/bin",
                "--ro-bind",
                "/usr/lib",
                "/usr/lib",
                "--symlink",
                "usr/bin",
                "/bin",
                "--symlink",
                "usr/lib",
                "/lib",
                "--symlink",
                "usr/lib",
                "/lib64",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--tmpfs",
                "/tmp",
                "--dir",
                "/home/test",
                "--tmpfs",
                "/work",
                "--remount-ro",
                "/work",
                "--chdir",
                "/work",
            ])
            .args(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, requests) = mpsc::sync_channel::<Vec<u8>>(2);
        let (frames, rx) = mpsc::sync_channel(4);
        let session = Self {
            child,
            tx,
            rx,
            deadline: Instant::now() + Duration::from_secs(30),
            id: String::new(),
            models: vec![],
        };
        // A peer that stops reading must not block cancellation or timeout.
        thread::Builder::new().spawn(move || {
            for request in requests {
                if input.write_all(&request).is_err() {
                    break;
                }
            }
        })?;
        thread::Builder::new().spawn(move || {
            let mut reader = BufReader::new(output.take(BUDGET as u64));
            let mut frame = Vec::new();
            for _ in 0..2048 {
                frame.clear();
                if reader
                    .by_ref()
                    .take(FRAME as u64)
                    .read_until(b'\n', &mut frame)
                    .is_err()
                    || frame.last() != Some(&b'\n')
                {
                    break;
                }
                let Ok(value) = serde_json::from_slice::<Value>(&frame) else {
                    break;
                };
                if value["jsonrpc"] != "2.0" || frames.send(value).is_err() {
                    break;
                }
            }
        })?;
        Ok(session)
    }

    fn send(&self, id: u32, method: &str, params: Value) -> io::Result<()> {
        let mut bytes =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        bytes.push(b'\n');
        if bytes.len() > FRAME {
            return Err(invalid());
        }
        self.tx.try_send(bytes).map_err(|_| invalid())
    }

    fn check(&self, stop: &AtomicBool) -> io::Result<()> {
        if stop.load(Ordering::Acquire) {
            if !self.id.is_empty() {
                let notification = json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": {"sessionId": self.id}
                });
                let mut cancel = notification.to_string().into_bytes();
                cancel.push(b'\n');
                let _ = self.tx.try_send(cancel);
                let _ = self.rx.recv_timeout(Duration::from_millis(100));
            }
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }

    fn receive(&self, stop: &AtomicBool) -> io::Result<Value> {
        loop {
            self.check(stop)?;
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(invalid)?;
            match self.rx.recv_timeout(left.min(Duration::from_millis(25))) {
                Ok(value) => {
                    self.check(stop)?;
                    return Ok(value);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(invalid()),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        }
    }

    fn result(mut frame: Value, id: u32) -> io::Result<Value> {
        if frame["id"] != id
            || frame.get("method").is_some()
            || frame.get("error").is_some()
            || !frame["result"].is_object()
        {
            return Err(invalid());
        }
        Ok(frame["result"].take())
    }

    fn open(command: &[&str], stop: &AtomicBool) -> io::Result<Self> {
        if stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut session = Self::launch(command)?;
        session.send(
            1,
            "initialize",
            json!({"protocolVersion":1,"clientCapabilities":{}}),
        )?;
        let hello = Self::result(session.receive(stop)?, 1)?;
        if hello["protocolVersion"] != 1 || !hello["agentCapabilities"].is_object() {
            return Err(invalid());
        }
        session.send(2, "session/new", json!({"cwd":"/work","mcpServers":[]}))?;
        let opened = Self::result(session.receive(stop)?, 2)?;
        session.id = opened["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or_else(invalid)?
            .into();
        if let Some(options) = opened["configOptions"].as_array() {
            for option in options
                .iter()
                .filter(|o| o["category"] == "model" && o["type"] == "select")
            {
                if let Some(models) = option["options"].as_array() {
                    session.models.extend(
                        models
                            .iter()
                            .filter_map(|m| m["value"].as_str())
                            .filter(|id| !id.is_empty() && id.len() <= 256)
                            .map(String::from),
                    );
                }
            }
        }
        Ok(session)
    }

    fn prompt(&self, text: &str, stop: &AtomicBool) -> io::Result<String> {
        self.check(stop)?;
        self.send(
            3,
            "session/prompt",
            json!({"sessionId":self.id,"prompt":[{"type":"text","text":text}]}),
        )?;
        let mut answer = String::new();
        loop {
            let frame = self.receive(stop)?;
            if frame.get("id").is_some() {
                let result = Self::result(frame, 3)?;
                if result["stopReason"] != "end_turn" || answer.trim().is_empty() {
                    return Err(invalid());
                }
                return Ok(answer);
            }
            if frame["method"] != "session/update"
                || frame["params"]["sessionId"] != self.id
                || frame.get("error").is_some()
                || frame.get("result").is_some()
            {
                return Err(invalid());
            }
            let update = &frame["params"]["update"];
            match update["sessionUpdate"].as_str() {
                Some("agent_message_chunk") if update["content"]["type"] == "text" => {
                    let chunk = update["content"]["text"].as_str().ok_or_else(invalid)?;
                    if answer.len() + chunk.len() > 4096 {
                        return Err(invalid());
                    }
                    answer.push_str(chunk);
                }
                // Never display thought chunks, titles, commands or usage as answers.
                Some(
                    "agent_thought_chunk"
                    | "session_info_update"
                    | "available_commands_update"
                    | "usage_update",
                ) => {}
                _ => return Err(invalid()),
            }
        }
    }
}

/// Probe an isolated, unconfigured installation. Catalog entries imply no authorization.
pub fn discover() -> io::Result<Vec<String>> {
    Ok(std::mem::take(
        &mut Session::open(OPENCODE, &AtomicBool::new(false))?.models,
    ))
}

/// Experimental single-turn Ask. The sandbox deliberately cannot reach cloud models.
/// Only the integration test supplies a model inside its private network.
pub struct OpenCode {
    command: &'static [&'static str],
}

impl Default for OpenCode {
    fn default() -> Self {
        Self { command: OPENCODE }
    }
}

fn approved_text(ctx: &ProviderContext<'_>) -> io::Result<String> {
    if ctx.mode != Mode::Ask
        || ctx.prompt.trim().is_empty()
        || ctx.prompt.len() > super::PROMPT_BYTES
        || ctx.files.len() > 1
        || ctx
            .files
            .first()
            .is_some_and(|f| f.text.len() > super::DOCUMENT_BYTES)
        || !ctx.followup.is_empty()
        || ctx.selection.is_some()
        || ctx.creation_folder.is_some()
        || ctx.working.is_some()
        || !ctx.folders.is_empty()
        || ctx.research.is_some()
        || ctx.native.is_some()
        || ctx.cursor.is_some()
        || ctx.codex_session.is_some()
        || !ctx.research_followup.is_empty()
        || ctx.pdf_page.is_some()
        || ctx.settings.model.is_some()
        || ctx.settings.fast
        || ctx.settings.effort.is_some()
    {
        return Err(io::Error::other(
            "OpenCode supports a fresh question with at most one approved passage.",
        ));
    }
    let data = json!({"question":ctx.prompt,"passage":ctx.files.first().map(|f|&f.text)});
    Ok(format!(
        "Answer in plain text from the supplied data only. Do not use tools.\n{data}"
    ))
}

impl Adapter for OpenCode {
    fn start(&self, ctx: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let text = match approved_text(&ctx) {
            Ok(text) => text,
            Err(error) => return Box::new(std::iter::once(Event::Failed(error.to_string()))),
        };
        let command = self.command;
        let (worker, done) = super::Worker::pair();
        let (send, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        thread::spawn(move || {
            let _done = done;
            let response =
                Session::open(command, &cancelled).and_then(|s| s.prompt(&text, &cancelled));
            match response {
                Ok(answer) => {
                    let _ = send.send(Event::Answer(answer));
                    let _ = send.send(Event::Complete);
                }
                Err(_) => {
                    let _ = send.send(Event::Failed(
                        "OpenCode could not complete this isolated request.".into(),
                    ));
                }
            }
        });
        super::publish_worker(worker);
        Box::new(Events { events, stop })
    }
}

struct Events {
    events: Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Iterator for Events {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => Some(Event::Pending),
            Err(mpsc::TryRecvError::Disconnected) => None,
        }
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
pub(super) fn installed_fixture() -> OpenCode {
    OpenCode {
        command: &["/usr/bin/python3", "-I", "-c", include_str!("acp/model.py")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FAKE: &str = include_str!("acp/fake.py");
    #[test]
    fn rejects_wrong_reply_ids_and_ambiguous_envelopes() {
        for frame in [
            json!({"id":2,"result":{}}),
            json!({"id":1,"method":"fs/write_text_file","result":{}}),
            json!({"id":1,"error":{},"result":{}}),
            json!({"id":1,"result":"unstructured"}),
        ] {
            assert!(Session::result(frame, 1).is_err());
        }
    }

    #[test]
    #[ignore = "requires Linux bubblewrap and Python"]
    fn fake_handshake() {
        let s = Session::open(
            &["/usr/bin/python3", "-I", "-c", FAKE],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(s.models, ["fixture/model"]);
        assert_eq!(s.id, "fresh");
    }
    #[test]
    #[ignore = "requires installed OpenCode and bubblewrap"]
    fn installed_catalog() {
        assert!(!discover().unwrap().is_empty());
    }

    fn fake(scenario: &str) -> Session {
        Session::open(
            &["/usr/bin/python3", "-I", "-c", FAKE, scenario],
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    #[ignore = "requires Linux bubblewrap and Python"]
    fn contained_peer_and_invalid_actions() {
        let stop = AtomicBool::new(false);
        assert_eq!(fake("ok").prompt("Example", &stop).unwrap(), "Safe answer");
        for case in [
            "write",
            "tool_call",
            "wrong",
            "malformed",
            "large",
            "unknown",
        ] {
            assert!(fake(case).prompt("Example", &stop).is_err(), "{case}");
        }
    }

    #[test]
    #[ignore = "requires Linux bubblewrap and Python"]
    fn cancellation_stops_a_peer_that_does_not_exit() {
        let session = fake("cancel");
        session
            .send(
                3,
                "session/prompt",
                json!({"sessionId":"fresh","prompt":[]}),
            )
            .unwrap();
        let stop = AtomicBool::new(false);
        session.receive(&stop).unwrap();
        let pid = session.child.id();
        let now = Instant::now();
        stop.store(true, Ordering::Release);
        assert_eq!(
            session.receive(&stop).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        drop(session);
        assert!(now.elapsed() < Duration::from_secs(2));
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    }
}
