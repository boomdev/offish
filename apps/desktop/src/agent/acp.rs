//! OpenCode ACP v1. A private home and a fresh process for every turn.
pub mod auth;
use super::{
    Provider,
    provider::{ModelCatalog, ModelChoice},
};
pub(super) fn subject() -> io::Result<String> {
    #[cfg(test)]
    if let Some(fixture) = ACCOUNT_FIXTURE.with(|slot| slot.borrow().clone()) {
        return Ok(fixture.subject());
    }
    Ok(identity(auth::account(false)?.as_ref()))
}
fn identity(account: Option<&auth::Account>) -> String {
    account.map_or_else(|| "zen:public".into(), auth::Account::subject)
}
fn changed() -> io::Error {
    io::Error::other("OpenCode account changed. Refresh the model list and try again.")
}
fn check_subject(expected: &str) -> io::Result<()> {
    if subject()? != expected {
        return Err(changed());
    }
    Ok(())
}

pub fn available() -> io::Result<bool> {
    for path in ["/usr/bin/opencode", "/usr/bin/bwrap"] {
        if !std::path::Path::new(path).is_file() {
            return Err(io::Error::other(format!("OpenCode requires {path}.")));
        }
    }
    Ok(true)
}

fn zen(id: &str) -> bool {
    id.strip_prefix("opencode/").is_some_and(|name| {
        !name.is_empty()
            && name.len() <= 119
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
    })
}

pub(super) fn validate_model(id: Option<&str>) -> io::Result<()> {
    if !id.is_some_and(zen) {
        return Err(io::Error::other("Choose an available OpenCode Zen model."));
    }
    Ok(())
}

pub fn models() -> io::Result<ModelCatalog> {
    available().map_err(super::provider::runtime_unavailable)?;
    let account = auth::account(true)?;
    let expected = identity(account.as_ref());
    let mut session = Session::configured(
        OPENCODE,
        &AtomicBool::new(false),
        None,
        account.is_some(),
        account.as_ref(),
    )?;
    check_subject(&expected)?;
    catalog(std::mem::take(&mut session.models), account.is_some())
}
fn catalog(ids: Vec<String>, authenticated: bool) -> io::Result<ModelCatalog> {
    let choices: Vec<_> = ids
        .into_iter()
        .filter(|id| zen(id))
        .map(|model| ModelChoice {
            name: model[9..].to_string(),
            model,
            efforts: vec![],
            default_effort: None,
            fast: false,
            image_input: false,
            fast_tier: None,
        })
        .collect();
    if choices.is_empty() {
        return Err(invalid());
    }
    Ok(ModelCatalog::new(
        Provider::Opencode,
        choices,
        authenticated,
    ))
}
use super::{Adapter, Event, ProviderContext};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 256 * 1024;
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
    access: Option<String>,
    expected: Option<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Killing the namespace supervisor also tears down descendants.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    fn launch(
        command: &[&str],
        model: Option<&str>,
        network: bool,
        account: Option<&auth::Account>,
    ) -> io::Result<Self> {
        // No workspace, user home or CLI plugins. Only explicit Zen turns
        // and Console discovery share networking. Test peers remain offline.
        let mut sandbox = crate::platform::provider_command(network);
        sandbox.args([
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
            // Ubuntu's loader lives under /lib64 and points into the
            // multiarch directory. Arch aliases /lib64 to /usr/lib.
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--dir",
            "/home/test",
            "--tmpfs",
            "/work",
            "--remount-ro",
            "/work",
            "--chdir",
            "/work",
        ]);
        if command == OPENCODE {
            let mut config = json!({"permissions":[{"action":"*","resource":"*","effect":"deny"}]});
            if let Some(id) = model {
                validate_model(Some(id))?;
                config["model"] = json!(id);
            }
            sandbox.env("OPENCODE_CONFIG_CONTENT", config.to_string());
        }
        if network {
            if command != OPENCODE || (model.is_none() && account.is_none()) {
                return Err(invalid());
            }

            for path in [
                "/etc/resolv.conf",
                "/etc/hosts",
                "/etc/ssl/certs",
                "/etc/ca-certificates",
                "/etc/nsswitch.conf",
            ] {
                sandbox.args(["--ro-bind-try", path, path]);
            }
        }
        let bootstrap = account.map(auth::Account::import).transpose()?;
        if bootstrap.is_some() {
            if command != OPENCODE {
                return Err(invalid());
            }
            // A single, newline-framed JSON value precedes the ACP stream.
            // Import consumes a separate pipe and must succeed before ACP starts.
            // The fixed shell script never interpolates secrets into argv.
            sandbox.args([
                "/bin/sh",
                "-c",
                r#"
                set -eu
                IFS= read -r entry
                printf '%s' "$entry" | /usr/bin/opencode auth import --standalone >/dev/null
                unset entry
                exec "$@"
            "#,
                "offish",
            ]);
            #[cfg(test)]
            let command: &[&str] = if !network && model.is_some() {
                &[
                    "/usr/bin/python3",
                    "-I",
                    "-c",
                    include_str!("acp/model.py"),
                    "console",
                ]
            } else {
                command
            };
            sandbox.args(command);
        } else {
            sandbox.args(command);
        }
        let mut child = sandbox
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
            deadline: Instant::now() + Duration::from_secs(if network { 180 } else { 30 }),
            id: String::new(),
            models: vec![],
            access: account.map(|a| a.access.clone()),
            expected: if network {
                Some(identity(account))
            } else {
                None
            },
        };
        if let Some(bytes) = bootstrap {
            session.tx.try_send(bytes).map_err(|_| invalid())?;
        }
        // A peer that stops reading must not block cancellation or timeout.
        thread::Builder::new().spawn(move || {
            for request in requests {
                if input.write_all(&request).is_err() {
                    break;
                }
            }
        })?;
        thread::Builder::new().spawn(move || {
            let mut reader = BufReader::new(output);
            let mut frame = Vec::new();
            loop {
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
        if bytes.len() > 4 * 1024 * 1024 {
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

    fn result(mut frame: Value, id: u32, console: bool) -> io::Result<Value> {
        // Never echo raw provider diagnostics or request bodies.
        if frame["id"] == id && frame.get("error").is_some() {
            return Err(io::Error::other(
                match frame["error"]["data"]["status"].as_u64() {
                    Some(429) if frame["error"]["data"]["errorName"] == "provider.free-limit" => {
                        if console {
                            "OpenCode Console is connected. Zen’s free usage limit has been reached. Wait for the reset or choose a paid Zen model in Model settings. Charges may apply."
                        } else {
                            "OpenCode Zen free usage limit reached in public mode. Wait for the reset or sign in to OpenCode Console for more model options."
                        }
                    }
                    Some(429) => "OpenCode Zen rate limit reached. Try again later.",
                    Some(401 | 403) => {
                        "OpenCode Zen rejected access. Reconnect OpenCode Console and check the selected model."
                    }
                    _ => {
                        "OpenCode could not answer. Check Zen model access and network connectivity."
                    }
                },
            ));
        }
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
        Self::configured(command, stop, None, false, None)
    }

    fn configured(
        command: &[&str],
        stop: &AtomicBool,
        model: Option<&str>,
        network: bool,
        account: Option<&auth::Account>,
    ) -> io::Result<Self> {
        if stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut session = Self::launch(command, model, network, account)?;
        session.send(
            1,
            "initialize",
            json!({"protocolVersion":1,"clientCapabilities":{}}),
        )?;
        let hello = Self::result(session.receive(stop)?, 1, session.access.is_some())?;
        if hello["protocolVersion"] != 1 || !hello["agentCapabilities"].is_object() {
            return Err(invalid());
        }
        // V1 uses a different permissions schema. Never disclose a prompt
        // through a CLI that does not implement the V2 configuration.
        if command == OPENCODE
            && (hello["agentInfo"]["name"] != "OpenCode"
                || !hello["agentInfo"]["version"]
                    .as_str()
                    .is_some_and(|v| v.starts_with("2.")))
        {
            return Err(io::Error::other(
                "Install OpenCode v2 to use this provider.",
            ));
        }
        session.send(2, "session/new", json!({"cwd":"/work","mcpServers":[]}))?;
        let opened = Self::result(session.receive(stop)?, 2, session.access.is_some())?;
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
        if let Some(expected) = model {
            if !session.models.iter().any(|id| id == expected) {
                return Err(invalid());
            }
            let selected = |response: &Value| {
                response["configOptions"].as_array().is_some_and(|options| {
                    options.iter().any(|o| {
                        o["category"] == "model"
                            && o["type"] == "select"
                            && o["currentValue"] == expected
                    })
                })
            };
            if !selected(&opened) {
                session.send(
                    0,
                    "session/set_config_option",
                    json!({
                        "sessionId":session.id, "configId":"model", "value":expected
                    }),
                )?;
                // OpenCode publishes configuration and command updates before the reply.
                let changed = loop {
                    let frame = session.receive(stop)?;
                    if frame.get("id").is_some() {
                        break Self::result(frame, 0, session.access.is_some())?;
                    }
                    if frame["method"] != "session/update"
                        || frame["params"]["sessionId"] != session.id
                        || frame.get("error").is_some()
                        || frame.get("result").is_some()
                        || !matches!(
                            frame["params"]["update"]["sessionUpdate"].as_str(),
                            Some("available_commands_update" | "config_option_update")
                        )
                    {
                        return Err(invalid());
                    }
                };
                if !selected(&changed) {
                    return Err(io::Error::other(
                        "OpenCode could not select the requested model. Refresh the catalog.",
                    ));
                }
            }
        }
        Ok(session)
    }

    fn prompt(&self, text: &str, stop: &AtomicBool) -> io::Result<String> {
        self.prompt_id(text, stop, 3, None)
    }

    fn prompt_id(
        &self,
        text: &str,
        stop: &AtomicBool,
        id: u32,
        events: Option<&mpsc::Sender<Event>>,
    ) -> io::Result<String> {
        self.check(stop)?;
        if let Some(expected) = &self.expected {
            check_subject(expected)?;
            self.check(stop)?;
        }
        self.send(
            id,
            "session/prompt",
            json!({"sessionId":self.id,"prompt":[{"type":"text","text":text}]}),
        )?;
        let mut answer = String::new();
        let mut preview = super::preview::SummaryPreview::default();
        loop {
            let frame = self.receive(stop)?;
            if frame.get("id").is_some() {
                let result = Self::result(frame, id, self.access.is_some())?;
                if result["stopReason"] != "end_turn" || answer.trim().is_empty() {
                    return Err(invalid());
                }
                if self
                    .access
                    .as_ref()
                    .is_some_and(|token| answer.contains(token))
                {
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
                    if answer.len() + chunk.len() > 128 * 1024 {
                        return Err(invalid());
                    }
                    answer.push_str(chunk);
                    if let Some(tx) = events
                        && let Some(text) =
                            preview.push(chunk, self.access.as_deref().unwrap_or(""))
                    {
                        let _ = tx.send(Event::Preview(text));
                    }
                }
                Some("usage_update") => {
                    if let Some(tx) = events {
                        let _ = tx.send(Event::Usage(super::TokenUsage {
                            context: update["used"].as_u64(),
                            window: update["size"].as_u64(),
                            ..Default::default()
                        }));
                    }
                }
                // Never display thought chunks, titles, commands or usage as answers.
                Some(
                    "agent_thought_chunk" | "session_info_update" | "available_commands_update",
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

#[cfg(test)]
#[derive(Clone, Default)]
pub(super) struct AccountFixture {
    subject: Arc<std::sync::Mutex<String>>,
    pub transport_starts: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
thread_local! {
    static ACCOUNT_FIXTURE: std::cell::RefCell<Option<AccountFixture>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
impl AccountFixture {
    pub fn install() -> Self {
        let fixture = Self::default();
        fixture.set_subject("zen:public");
        ACCOUNT_FIXTURE.with(|slot| *slot.borrow_mut() = Some(fixture.clone()));
        fixture
    }

    pub fn set_subject(&self, subject: &str) {
        *self.subject.lock().unwrap() = subject.to_owned();
    }

    fn subject(&self) -> String {
        self.subject.lock().unwrap().clone()
    }
}

/// Live access requires an explicit Zen model.
pub struct OpenCode {
    expected: Option<String>,
    review_model: Option<String>,
    command: &'static [&'static str],
    #[cfg(test)]
    account_fixture: Option<AccountFixture>,
}

impl OpenCode {
    pub(super) fn review(model: &str, subject: &str) -> Self {
        Self {
            review_model: Some(model.to_owned()),
            ..Self::live(subject)
        }
    }
    pub(super) fn live(subject: &str) -> Self {
        Self {
            command: OPENCODE,
            expected: Some(subject.to_owned()),
            review_model: None,
            #[cfg(test)]
            account_fixture: ACCOUNT_FIXTURE.with(|slot| slot.borrow().clone()),
        }
    }
}
impl Adapter for OpenCode {
    fn start(&self, ctx: ProviderContext<'_>) -> Box<dyn Iterator<Item = Event> + Send> {
        let model = self
            .review_model
            .clone()
            .or_else(|| ctx.settings.model.clone());
        if self.expected.is_some()
            && let Err(error) = validate_model(model.as_deref())
        {
            return Box::new(std::iter::once(Event::Failed(error.to_string())));
        }
        let review = self.review_model.as_ref().map(|_| {
            json!({
                "request":ctx.prompt, "references":ctx.files,
                "format":"Return the batch object directly. No summary wrapper, Markdown or tools."
            })
            .to_string()
        });
        let research = ctx.research.is_some();
        let input = super::cursor::TurnInput::from_context(&ctx);
        let expected = self.expected.clone();
        let command = self.command;
        #[cfg(test)]
        let account_fixture = self.account_fixture.clone();
        let (worker, done) = super::Worker::pair();
        let (send, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        thread::spawn(move || {
            let _done = done;
            let response = (|| {
                #[cfg(test)]
                if let Some(fixture) = account_fixture {
                    if expected.as_deref() != Some(&fixture.subject()) {
                        return Err(changed());
                    }
                    fixture.transport_starts.fetch_add(1, Ordering::Relaxed);
                    return Session::configured(
                        &[
                            "/usr/bin/python3",
                            "-I",
                            "-c",
                            include_str!("acp/fake.py"),
                            "account",
                        ],
                        &cancelled,
                        model.as_deref(),
                        false,
                        None,
                    );
                }
                let account = if let Some(expected) = &expected {
                    let current = auth::account(true)?;
                    if identity(current.as_ref()) != *expected {
                        return Err(changed());
                    }
                    current
                } else {
                    None
                };
                Session::configured(
                    command,
                    &cancelled,
                    model.as_deref(),
                    expected.is_some(),
                    account.as_ref(),
                )
            })()
            .and_then(|mut s| {
                if research {
                    s.deadline = Instant::now() + super::WORKSPACE_TIMEOUT;
                }
                if let Some(text) = review {
                    return s
                        .prompt(&text, &cancelled)
                        .map(|answer| (answer, Event::Complete));
                }
                let mut id = 2;
                input.exchange(&cancelled, s.deadline, &send, |prompt| {
                    id += 1;
                    s.prompt_id(prompt, &cancelled, id, Some(&send))
                })
            });
            match response {
                Ok((answer, event)) => {
                    let _ = send.send(Event::Answer(answer));
                    let _ = send.send(event);
                }
                Err(error) => {
                    let _ = send.send(Event::Failed(error.to_string()));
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

#[cfg(all(test, feature = "acp-prototype"))]
pub(super) fn scripted(review: bool) -> OpenCode {
    OpenCode {
        expected: None,
        account_fixture: None,
        review_model: review.then(|| "fixture/model".into()),
        command: &[
            "/usr/bin/python3",
            "-I",
            "-c",
            include_str!("acp/fake.py"),
            "document",
        ],
    }
}

#[cfg(all(test, feature = "acp-prototype"))]
pub(super) fn installed_fixture() -> OpenCode {
    OpenCode {
        expected: None,
        account_fixture: None,
        review_model: None,
        command: &["/usr/bin/python3", "-I", "-c", include_str!("acp/model.py")],
    }
}

#[cfg(all(test, feature = "acp-prototype"))]
mod tests {
    use super::*;
    const FAKE: &str = include_str!("acp/fake.py");
    #[test]
    fn rejects_wrong_reply_ids_and_ambiguous_envelopes() {
        let frame = json!({"id":3,"error":{"message":"private","data":{"status":429,"errorName":"provider.free-limit"}}});
        for console in [false, true] {
            let error = Session::result(frame.clone(), 3, console)
                .unwrap_err()
                .to_string();
            assert!(error.contains("free usage limit") && !error.contains("private"));
            assert_eq!(error.contains("sign in"), !console);
            assert_eq!(error.contains("Console is connected"), console);
        }
        for frame in [
            json!({"id":2,"result":{}}),
            json!({"id":1,"method":"fs/write_text_file","result":{}}),
            json!({"id":1,"error":{},"result":{}}),
            json!({"id":1,"result":"unstructured"}),
        ] {
            assert!(Session::result(frame, 1, false).is_err());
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
        let catalog = catalog(discover().unwrap(), false).unwrap();
        let choice = &catalog.models.last().unwrap().model;
        assert!(zen(choice));
        let stop = AtomicBool::new(false);
        Session::configured(OPENCODE, &stop, Some(choice), false, None).unwrap();
        assert!(validate_model(Some("some-other-provider/model")).is_err());
        assert!(validate_model(Some("opencode/../bad")).is_err());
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
    fn contained_peer_streams_only_the_summary() {
        let (tx, rx) = mpsc::channel();
        let reply = fake("stream")
            .prompt_id("Example", &AtomicBool::new(false), 3, Some(&tx))
            .unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Preview(s)) if s == "Hello"));
        assert!(matches!(rx.try_recv(), Ok(Event::Preview(s)) if s == " there"));
        assert!(rx.try_recv().is_err());
        assert_eq!(
            reply,
            r#"{"summary":"Hello there","replacement":"private"}"#
        );
    }

    #[test]
    #[ignore = "requires Linux bubblewrap and Python"]
    fn contained_peer_and_invalid_actions() {
        let stop = AtomicBool::new(false);
        assert_eq!(fake("ok").prompt("Example", &stop).unwrap(), "Safe answer");
        let mut echo = fake("ok");
        echo.access = Some("Safe answer".into());
        assert!(echo.prompt("Example", &stop).is_err());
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
