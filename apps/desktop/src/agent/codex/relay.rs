//! One private socket or named pipe and a bounded sequence of fixed HTTPS
//! Responses requests.
use super::*;
#[cfg(windows)]
use crate::platform::windows::sandbox::{Container, PipeServer, PipeStream};
#[cfg(target_os = "linux")]
use std::fs;
use std::io::{BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
#[cfg(target_os = "linux")]
use std::os::unix::{
    fs::{DirBuilderExt, PermissionsExt},
    net::{UnixListener, UnixStream},
};
use std::thread::{self, JoinHandle};

#[cfg(target_os = "linux")]
type Listener = UnixListener;
#[cfg(target_os = "linux")]
type Stream = UnixStream;
#[cfg(windows)]
type Listener = PipeServer;
#[cfg(windows)]
type Stream = PipeStream;

const URL: &str = "https://api.openai.com/v1/responses";
pub(super) const MAX_BODY: usize = 1024 * 1024;
const AGGREGATE: usize = 3 * 1024 * 1024;
const HEADER_LIMIT: usize = 16 * 1024;
const STALL: Duration = Duration::from_secs(2);
const UPLOAD_LIMIT: u64 = 110;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Policy {
    Ordinary,
    Research,
    Document,
}

impl Policy {
    pub(super) fn accepts(self) -> usize {
        match self {
            Policy::Ordinary => 1,
            Policy::Research => 6,
            Policy::Document => usize::from(crate::workspace::research::DOCUMENT_CALLS) + 1,
        }
    }

    #[cfg(test)]
    pub(super) fn parse(value: &str) -> io::Result<Self> {
        match value {
            "1" => Ok(Policy::Ordinary),
            "6" => Ok(Policy::Research),
            _ => Err(io::Error::other("The relay policy is invalid.")),
        }
    }
}

enum Upstream {
    Live,
    Fixture(Arc<dyn Fn(&[u8]) -> io::Result<Vec<u8>> + Send + Sync>),
    #[cfg(test)]
    Synthetic(Arc<dyn Fn(&[u8]) -> io::Result<Vec<u8>> + Send + Sync>),
    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    Staged(Arc<dyn Fn(&[u8]) -> io::Result<StagedResponse> + Send + Sync>),
}

#[cfg(test)]
pub(super) struct StagedResponse {
    pub head: Vec<u8>,
    pub tail: Vec<u8>,
    pub release: Arc<AtomicBool>,
}

#[cfg(target_os = "linux")]
struct OwnedDir(PathBuf);

#[cfg(target_os = "linux")]
impl OwnedDir {
    fn create(dir: PathBuf) -> io::Result<Self> {
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }
}

#[cfg(target_os = "linux")]
impl Drop for OwnedDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Relay {
    #[cfg(target_os = "linux")]
    pub(super) dir: PathBuf,
    /// The pipe the launcher opens and the container it is shared with.
    #[cfg(windows)]
    pub(super) pipe: String,
    #[cfg(windows)]
    pub(super) container: Arc<Container>,
    pub(super) accepts: usize,
    #[cfg(test)]
    pub(super) done: Arc<AtomicBool>,
    #[cfg(test)]
    stop: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    owned: Option<OwnedDir>,
}

impl Relay {
    pub(super) fn start(
        token: &str,
        deadline: Instant,
        stop: Arc<AtomicBool>,
        policy: Policy,
    ) -> io::Result<Self> {
        Self::build(token, policy, deadline, Upstream::Live, stop)
    }

    pub(super) fn start_fixture(
        policy: Policy,
        deadline: Instant,
        stop: Arc<AtomicBool>,
        upstream: Arc<dyn Fn(&[u8]) -> io::Result<Vec<u8>> + Send + Sync>,
    ) -> io::Result<Self> {
        Self::build(
            "synthetic",
            policy,
            deadline,
            Upstream::Fixture(upstream),
            stop,
        )
    }

    #[cfg(test)]
    pub(super) fn start_synthetic(
        policy: Policy,
        deadline: Instant,
        stop: Arc<AtomicBool>,
        upstream: Arc<dyn Fn(&[u8]) -> io::Result<Vec<u8>> + Send + Sync>,
    ) -> io::Result<Self> {
        Self::build(
            "synthetic",
            policy,
            deadline,
            Upstream::Synthetic(upstream),
            stop,
        )
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn start_staged(
        policy: Policy,
        deadline: Instant,
        stop: Arc<AtomicBool>,
        upstream: Arc<dyn Fn(&[u8]) -> io::Result<StagedResponse> + Send + Sync>,
    ) -> io::Result<Self> {
        Self::build(
            "synthetic",
            policy,
            deadline,
            Upstream::Staged(upstream),
            stop,
        )
    }

    fn build(
        token: &str,
        policy: Policy,
        deadline: Instant,
        upstream: Upstream,
        stop: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        let (owned, listener) = {
            let dir = Path::new("/tmp").join(format!("offish-turn-{}", auth::random()?));
            let owned = OwnedDir::create(dir)?;
            let listener = install(&owned.0)?;
            (owned, listener)
        };
        #[cfg(windows)]
        let (container, pipe, listener) = {
            let container = Arc::new(Container::create("turn")?);
            let pipe = format!(r"\\.\pipe\offish-turn-{}", auth::random()?);
            let listener = PipeServer::create(&pipe, container.sid())?;
            (container, pipe, listener)
        };
        let done = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut relay = Self {
            #[cfg(target_os = "linux")]
            dir: owned.0.clone(),
            #[cfg(windows)]
            pipe,
            #[cfg(windows)]
            container,
            accepts: policy.accepts(),
            #[cfg(test)]
            done: done.clone(),
            #[cfg(test)]
            stop: stop.clone(),
            shutdown: shutdown.clone(),
            worker: None,
            #[cfg(target_os = "linux")]
            owned: Some(owned),
        };
        let token = token.to_owned();
        let limit = policy.accepts();
        relay.worker = Some(thread::Builder::new().spawn(move || {
            let _finished = Finish(done);
            serve(
                listener, limit, deadline, &token, &stop, &shutdown, upstream,
            );
        })?);
        Ok(relay)
    }
}

struct Finish(Arc<AtomicBool>);

impl Drop for Finish {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "linux")]
fn install(dir: &Path) -> io::Result<UnixListener> {
    let launcher = dir.join("launcher");
    fs::write(
        &launcher,
        include_bytes!(concat!(env!("OUT_DIR"), "/codex-relay-launcher")),
    )?;
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o500))?;
    let listener = UnixListener::bind(dir.join("responses.sock"))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        #[cfg(target_os = "linux")]
        drop(self.owned.take());
    }
}

#[cfg(target_os = "linux")]
fn accept(listener: &mut Listener, _more: bool) -> io::Result<Stream> {
    listener.accept().map(|(stream, _)| stream)
}

#[cfg(windows)]
fn accept(listener: &mut Listener, more: bool) -> io::Result<Stream> {
    listener.accept(more)
}

fn serve(
    mut listener: Listener,
    limit: usize,
    deadline: Instant,
    token: &str,
    stop: &AtomicBool,
    shutdown: &AtomicBool,
    mut upstream: Upstream,
) {
    let mut used = 0usize;
    for index in 0..limit {
        if ready(deadline, stop, shutdown).is_err() {
            break;
        }
        let stream = loop {
            if ready(deadline, stop, shutdown).is_err() {
                return;
            }
            match accept(&mut listener, index + 1 < limit) {
                Ok(stream) => break stream,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(RECHECK),
                Err(_) => return,
            }
        };
        match forward(
            stream,
            token,
            stop,
            shutdown,
            deadline,
            AGGREGATE - used,
            &mut upstream,
        ) {
            Ok(size) => used = used.saturating_add(size),
            Err(_) => break,
        }
    }
}

fn ready(deadline: Instant, stop: &AtomicBool, shutdown: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) || shutdown.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    if Instant::now() >= deadline {
        Err(io::Error::other("Codex timed out."))
    } else {
        Ok(())
    }
}

fn curl_budget(deadline: Instant) -> io::Result<u64> {
    let remaining = deadline.saturating_duration_since(Instant::now()).as_secs();
    if remaining == 0 {
        return Err(io::Error::other("Codex timed out."));
    }
    Ok(remaining.min(UPLOAD_LIMIT))
}

fn request(
    stream: &mut impl BufRead,
    stop: &AtomicBool,
    shutdown: &AtomicBool,
    deadline: Instant,
    remaining: usize,
) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut stall = None;
    while !head.ends_with(b"\r\n\r\n") {
        ready(deadline, stop, shutdown)?;
        let room = HEADER_LIMIT
            .checked_sub(head.len())
            .filter(|n| *n > 0)
            .ok_or_else(protocol_error)?;
        let chunk = match stream.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if waited(&error) => {
                let start = stall.get_or_insert_with(Instant::now);
                if start.elapsed() >= STALL {
                    return Err(protocol_error());
                }
                continue;
            }
            Err(_) => return Err(protocol_error()),
        };
        stall = None;
        if chunk.is_empty() {
            return Err(protocol_error());
        }
        let end = chunk
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(chunk.len(), |index| index + 1);
        if end > room {
            return Err(protocol_error());
        }
        head.extend_from_slice(&chunk[..end]);
        stream.consume(end);
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    if !req.parse(&head).is_ok_and(|status| status.is_complete())
        || req.method != Some("POST")
        || req.path != Some("/v1/responses")
    {
        return Err(protocol_error());
    }
    let mut len = None;
    for header in req.headers.iter() {
        if header.name.eq_ignore_ascii_case("Content-Length") {
            if len.is_some() {
                return Err(protocol_error());
            }
            len = Some(
                std::str::from_utf8(header.value)
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|value| (1..=MAX_BODY).contains(value))
                    .ok_or_else(protocol_error)?,
            );
        } else if header.name.eq_ignore_ascii_case("Transfer-Encoding")
            || header.name.eq_ignore_ascii_case("Content-Encoding")
        {
            return Err(protocol_error());
        }
    }
    let len = len.ok_or_else(protocol_error)?;
    if len > remaining {
        return Err(protocol_error());
    }
    let mut body = vec![0; len];
    let mut rest = &mut body[..];
    stall = None;
    while !rest.is_empty() {
        ready(deadline, stop, shutdown)?;
        match stream.read(rest) {
            Ok(0) => return Err(protocol_error()),
            Ok(count) => {
                stall = None;
                rest = &mut rest[count..];
            }
            Err(error) if waited(&error) => {
                let start = stall.get_or_insert_with(Instant::now);
                if start.elapsed() >= STALL {
                    return Err(protocol_error());
                }
            }
            Err(_) => return Err(protocol_error()),
        }
    }
    Ok(body)
}

fn waited(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

fn http_failed(response: &[u8]) -> bool {
    let mut lines = response.split(|&byte| byte == b'\n');
    let status = lines.next().unwrap_or_default();
    let code = status
        .split(|&byte| byte == b' ')
        .nth(1)
        .unwrap_or_default();
    matches!(code.first(), Some(b'4' | b'5'))
}

fn forward(
    #[allow(unused_mut)] mut stream: Stream,
    token: &str,
    stop: &AtomicBool,
    shutdown: &AtomicBool,
    deadline: Instant,
    remaining: usize,
    upstream: &mut Upstream,
) -> io::Result<usize> {
    #[cfg(target_os = "linux")]
    stream.set_read_timeout(Some(Duration::from_millis(200)))?;
    #[cfg(target_os = "linux")]
    let reader = &stream;
    #[cfg(windows)]
    let reader = &mut stream;
    let body = request(
        &mut BufReader::new(reader),
        stop,
        shutdown,
        deadline,
        remaining,
    )?;
    ready(deadline, stop, shutdown)?;
    match upstream {
        Upstream::Live => upload_live(stream, token, &body, stop, shutdown, deadline)?,
        Upstream::Fixture(handler) => {
            let response = handler(&body)?;
            ready(deadline, stop, shutdown)?;
            let mut stream = stream;
            stream.write_all(&response)?;
            if http_failed(&response) {
                return Err(protocol_error());
            }
        }
        #[cfg(test)]
        Upstream::Synthetic(handler) => {
            let response = handler(&body)?;
            ready(deadline, stop, shutdown)?;
            let mut stream = stream;
            stream.write_all(&response)?;
            if http_failed(&response) {
                return Err(protocol_error());
            }
        }
        #[cfg(test)]
        Upstream::Staged(handler) => {
            let staged = handler(&body)?;
            ready(deadline, stop, shutdown)?;
            let mut stream = stream;
            stream.write_all(&staged.head)?;
            stream.flush()?;
            if http_failed(&staged.head) {
                return Err(protocol_error());
            }
            while !staged.release.load(Ordering::Acquire) {
                ready(deadline, stop, shutdown)?;
                thread::sleep(super::RECHECK);
            }
            stream.write_all(&staged.tail)?;
            stream.flush()?;
        }
    }
    Ok(body.len())
}

fn upload_live(
    stream: Stream,
    token: &str,
    body: &[u8],
    stop: &AtomicBool,
    shutdown: &AtomicBool,
    deadline: Instant,
) -> io::Result<()> {
    let max_time = curl_budget(deadline)?;
    // curl constructs the destination, TLS identity and headers from host
    // configuration. Child-supplied headers and redirects cannot select an upstream.
    #[cfg(target_os = "linux")]
    let mut curl = Command::new("/usr/bin/curl");
    #[cfg(windows)]
    let mut curl = Command::new(crate::platform::windows::secret::system_curl());
    curl.env_clear();
    #[cfg(windows)]
    {
        crate::platform::windows::process::system_env(&mut curl);
        crate::platform::windows::process::hide_console(&mut curl);
    }
    curl.env("OFFISH_TURN_TOKEN", token).args([
        "--disable",
        "--proto",
        "=https",
        "--silent",
        "--no-buffer",
        "--http1.1",
        "--include",
        "--raw",
        "--fail-with-body",
        "--connect-timeout",
        "10",
        "--max-time",
    ]);
    curl.arg(max_time.to_string()).args([
        "--header",
        "Content-Type: application/json",
        "--header",
        "Accept: text/event-stream",
        "--header",
        "Connection: close",
        "--header",
        "Expect:",
        "--variable",
        "%OFFISH_TURN_TOKEN",
        "--expand-header",
        "Authorization: Bearer {{OFFISH_TURN_TOKEN}}",
        "--data-binary",
        "@-",
        URL,
    ]);
    #[cfg(target_os = "linux")]
    let output = OwnedFd::from(stream);
    #[cfg(windows)]
    let output = stream.into_file();
    let mut child = curl
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()?;
    upload(&mut child, body, stop, shutdown, deadline)
}

fn upload(
    child: &mut Child,
    body: &[u8],
    stop: &AtomicBool,
    shutdown: &AtomicBool,
    deadline: Instant,
) -> io::Result<()> {
    let result = (|| {
        let stdin = child.stdin.take().expect("piped curl input");
        #[cfg(target_os = "linux")]
        let mut stdin = {
            nonblocking(&stdin)?;
            stdin
        };
        #[cfg(windows)]
        let mut stdin = crate::platform::windows::process::PolledWriter::new(stdin);
        let mut remaining = body;
        while !remaining.is_empty() {
            ready(deadline, stop, shutdown)?;
            match stdin.write(remaining) {
                Ok(0) => return Err(protocol_error()),
                Ok(count) => remaining = &remaining[count..],
                Err(error) if waited(&error) => thread::sleep(RECHECK),
                Err(error) => return Err(error),
            }
        }
        drop(stdin);
        loop {
            ready(deadline, stop, shutdown)?;
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(protocol_error())
                };
            }
            thread::sleep(RECHECK);
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::Mutex;

    fn future() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn rejects_a_relay_policy_other_than_one_or_six() {
        assert_eq!(Policy::parse("1").unwrap(), Policy::Ordinary);
        assert_eq!(Policy::parse("6").unwrap(), Policy::Research);
        assert_eq!(Policy::Ordinary.accepts(), 1);
        assert_eq!(Policy::Research.accepts(), 6);
        assert_eq!(Policy::Document.accepts(), 13);
        for value in ["", "0", "2", "7", "01", "6 "] {
            assert!(Policy::parse(value).is_err(), "{value}");
        }
    }

    #[test]
    fn the_built_launcher_rejects_an_invalid_policy_before_binding() {
        let launcher = Path::new(env!("OUT_DIR")).join(if cfg!(windows) {
            "codex-relay-launcher.exe"
        } else {
            "codex-relay-launcher"
        });
        for value in ["", "2", "7"] {
            let output = Command::new(&launcher)
                .env_clear()
                .env("OFFISH_RELAY_ACCEPTS", value)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{value}");
        }
    }

    #[test]
    fn accepts_one_bounded_responses_body() {
        for (head, accepted) in [
            ("POST /v1/responses HTTP/1.1\r\nContent-Length: 2", true),
            (
                "CONNECT example.org:443 HTTP/1.1\r\nContent-Length: 2",
                false,
            ),
            ("POST /other HTTP/1.1\r\nContent-Length: 2", false),
            (
                "POST https://example.org/v1/responses HTTP/1.1\r\nContent-Length: 2",
                false,
            ),
            (
                "POST /v1/responses HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 2",
                false,
            ),
            (
                "POST /v1/responses HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 2",
                false,
            ),
            (
                "POST /v1/responses HTTP/1.1\r\nContent-Length: 1048577",
                false,
            ),
            ("POST /v1/responses HTTP/1.1\r\nContent-Length: 8", false),
        ] {
            let raw = format!("{head}\r\n\r\n{{}}");
            let got = request(
                &mut raw.as_bytes(),
                &AtomicBool::new(false),
                &AtomicBool::new(false),
                future(),
                MAX_BODY,
            );
            assert_eq!(got.ok(), accepted.then(|| b"{}".to_vec()), "{head}");
        }
    }

    #[test]
    fn aggregate_budget_is_refused_before_the_body_is_allocated() {
        let raw = "POST /v1/responses HTTP/1.1\r\nContent-Length: 4\r\n\r\nabcd";
        let got = request(
            &mut raw.as_bytes(),
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            future(),
            3,
        );
        assert!(got.is_err());
    }

    #[test]
    fn curl_budget_stays_inside_the_turn_and_the_upload_cap() {
        let near = curl_budget(Instant::now() + Duration::from_secs(50)).unwrap();
        assert!((49..=50).contains(&near), "{near}");
        assert_eq!(
            curl_budget(Instant::now() + Duration::from_secs(200)).unwrap(),
            110
        );
        assert!(curl_budget(Instant::now() + Duration::from_millis(200)).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancellation_reaps_the_active_upload() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "cat >/dev/null && echo ready && exec sleep 20"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready_line = BufReader::new(child.stdout.take().unwrap());
        let stop = AtomicBool::new(false);
        let shutdown = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope
                .spawn(|| upload(&mut child, b"synthetic request", &stop, &shutdown, future()));
            let mut line = String::new();
            ready_line.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            stop.store(true, Ordering::Release);
            assert_eq!(
                worker.join().unwrap().unwrap_err().to_string(),
                cancelled().to_string()
            );
        });
        assert!(!child.try_wait().unwrap().unwrap().success());
    }

    fn synthetic(
        policy: Policy,
        deadline: Instant,
    ) -> (Relay, Arc<Mutex<Vec<Vec<u8>>>>, Arc<AtomicBool>) {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let recorded = bodies.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let relay = Relay::start_synthetic(
            policy,
            deadline,
            stop.clone(),
            Arc::new(move |body| {
                recorded.lock().unwrap().push(body.to_vec());
                Ok(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec())
            }),
        )
        .unwrap();
        (relay, bodies, stop)
    }

    #[cfg(target_os = "linux")]
    fn endpoint(relay: &Relay) -> PathBuf {
        relay.dir.join("responses.sock")
    }

    #[cfg(windows)]
    fn endpoint(relay: &Relay) -> PathBuf {
        PathBuf::from(&relay.pipe)
    }

    /// The directory owned by the relay: its socket folder or container storage.
    #[cfg(target_os = "linux")]
    fn storage(relay: &Relay) -> PathBuf {
        relay.dir.clone()
    }

    #[cfg(windows)]
    fn storage(relay: &Relay) -> PathBuf {
        relay.container.folder().to_path_buf()
    }

    #[cfg(target_os = "linux")]
    fn connect(path: &Path) -> io::Result<Stream> {
        let stream = UnixStream::connect(path)?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        Ok(stream)
    }

    #[cfg(windows)]
    fn connect(path: &Path) -> io::Result<Stream> {
        let mut stream = PipeStream::connect(path.to_str().unwrap())?;
        stream.set_read_timeout(Duration::from_secs(2));
        Ok(stream)
    }

    fn post(path: &Path, payload: &[u8]) -> io::Result<()> {
        let mut stream = connect(path)?;
        let head = format!(
            "POST /v1/responses HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(payload)?;
        let mut response = [0; 64];
        let _ = stream.read(&mut response)?;
        Ok(())
    }

    #[test]
    fn ordinary_policy_forwards_one_request_and_stops() {
        let (relay, bodies, stop) = synthetic(Policy::Ordinary, future());
        let socket = endpoint(&relay);
        post(&socket, b"{\"n\":1}").unwrap();
        let second = post(&socket, b"{\"n\":2}");
        thread::sleep(Duration::from_millis(100));
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert!(second.is_err());
        assert!(!stop.load(Ordering::Acquire));
        drop(relay);
        assert!(!stop.load(Ordering::Acquire));
        assert!(connect(&socket).is_err());
    }

    #[test]
    fn research_policy_forwards_three_requests_then_stops_at_the_cap() {
        let (relay, bodies, _) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        for index in 1..=6 {
            post(&socket, format!("{{\"n\":{index}}}").as_bytes()).unwrap();
        }
        let extra = post(&socket, b"{\"n\":7}");
        assert_eq!(bodies.lock().unwrap().len(), 6);
        assert!(extra.is_err());
        let seen = bodies.lock().unwrap().clone();
        assert_eq!(seen[0], b"{\"n\":1}");
        assert_eq!(seen[2], b"{\"n\":3}");
        drop(relay);
    }

    #[test]
    fn malformed_and_oversized_followups_end_the_relay() {
        let (relay, bodies, _) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        post(&socket, b"{\"n\":1}").unwrap();
        let mut stream = connect(&socket).unwrap();
        stream
            .write_all(b"GET /v1/responses HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        wait_until_done(&relay);
        assert!(post(&socket, b"{\"n\":3}").is_err());
        assert_eq!(bodies.lock().unwrap().len(), 1);
        drop(relay);

        let (relay, bodies, _) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        post(&socket, b"{\"n\":1}").unwrap();
        let mut stream = connect(&socket).unwrap();
        let huge = format!(
            "POST /v1/responses HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        stream.write_all(huge.as_bytes()).unwrap();
        wait_until_done(&relay);
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert!(post(&socket, b"{\"n\":3}").is_err());
        drop(relay);
    }

    #[test]
    fn aggregate_exhaustion_does_not_reach_the_upstream() {
        let (relay, bodies, _) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        let block = vec![b'x'; MAX_BODY];
        for _ in 0..3 {
            post(&socket, &block).unwrap();
        }
        assert_eq!(bodies.lock().unwrap().len(), 3);
        let mut stream = connect(&socket).unwrap();
        stream
            .write_all(b"POST /v1/responses HTTP/1.1\r\nContent-Length: 1\r\n\r\nz")
            .unwrap();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(bodies.lock().unwrap().len(), 3);
        drop(relay);
    }

    #[test]
    fn a_slow_partial_body_ends_the_relay() {
        let (relay, bodies, stop) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        let dir = storage(&relay);
        let mut stream = connect(&socket).unwrap();
        stream
            .write_all(b"POST /v1/responses HTTP/1.1\r\nContent-Length: 20\r\n\r\npart")
            .unwrap();
        thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        stop.store(true, Ordering::Release);
        wait_until_done(&relay);
        assert!(started.elapsed() < STALL);
        assert!(bodies.lock().unwrap().is_empty());
        assert!(dir.exists());
        assert!(post(&socket, b"{\"n\":2}").is_err());
        drop(relay);
    }

    #[test]
    fn cancellation_stops_an_upload_and_the_gap_before_the_next_request() {
        let entered = Arc::new(AtomicBool::new(false));
        let entered_flag = entered.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let recorded = calls.clone();
        let relay = Relay::start_synthetic(
            Policy::Research,
            future(),
            stop,
            Arc::new(move |body| {
                recorded.fetch_add(1, Ordering::Release);
                if body == b"{\"hold\":1}" {
                    entered_flag.store(true, Ordering::Release);
                    while !stop_flag.load(Ordering::Acquire) {
                        thread::sleep(RECHECK);
                    }
                    return Err(cancelled());
                }
                Ok(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec())
            }),
        )
        .unwrap();
        let socket = endpoint(&relay);
        let sender = thread::spawn({
            let socket = socket.clone();
            move || post(&socket, b"{\"hold\":1}")
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while !entered.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(RECHECK);
        }
        assert!(entered.load(Ordering::Acquire));
        relay.stop.store(true, Ordering::Release);
        let _ = sender.join();
        wait_until_done(&relay);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert!(storage(&relay).exists());
        drop(relay);

        let (relay, bodies, stop) = synthetic(Policy::Research, future());
        let socket = endpoint(&relay);
        let dir = storage(&relay);
        post(&socket, b"{\"n\":1}").unwrap();
        stop.store(true, Ordering::Release);
        wait_until_done(&relay);
        assert!(post(&socket, b"{\"n\":2}").is_err());
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert!(dir.exists());
        drop(relay);
        assert!(!dir.exists());
    }

    #[test]
    fn cancelling_an_idle_relay_stops_it_before_drop() {
        let (relay, _, stop) = synthetic(Policy::Research, future());
        let dir = storage(&relay);
        let socket = endpoint(&relay);
        stop.store(true, Ordering::Release);
        wait_until_done(&relay);
        assert!(connect(&socket).is_err());
        assert!(dir.exists());
        drop(relay);
        assert!(!dir.exists());
    }

    #[test]
    fn an_upstream_http_error_is_returned_and_ends_the_relay() {
        let stop = Arc::new(AtomicBool::new(false));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let recorded = bodies.clone();
        let relay = Relay::start_synthetic(
            Policy::Research,
            future(),
            stop,
            Arc::new(move |body| {
                recorded.lock().unwrap().push(body.to_vec());
                Ok(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail".to_vec())
            }),
        )
        .unwrap();
        let socket = endpoint(&relay);
        let mut stream = connect(&socket).unwrap();
        stream
            .write_all(b"POST /v1/responses HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        assert!(response.windows(3).any(|bytes| bytes == b"502"));
        assert!(response.windows(4).any(|bytes| bytes == b"fail"));
        wait_until_done(&relay);
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert!(post(&socket, b"{\"n\":2}").is_err());
        drop(relay);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_create_does_not_remove_an_existing_directory() {
        let root = std::env::temp_dir().join(format!(
            "offish-relay-own-{}-{}",
            std::process::id(),
            auth::random().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let existing = root.join("taken");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("keep"), b"keep").unwrap();
        assert!(OwnedDir::create(existing.clone()).is_err());
        assert_eq!(fs::read(existing.join("keep")).unwrap(), b"keep");

        let created = root.join("owned");
        let owned = OwnedDir::create(created.clone()).unwrap();
        fs::create_dir(created.join("responses.sock")).unwrap();
        assert!(install(&created).is_err());
        drop(owned);
        assert!(!created.exists());
        assert_eq!(fs::read(existing.join("keep")).unwrap(), b"keep");
        let _ = fs::remove_dir_all(&root);
    }

    fn wait_until_done(relay: &Relay) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !relay.done.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(RECHECK);
        }
        assert!(relay.done.load(Ordering::Acquire));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a static C compiler and a Linux bubblewrap installation"]
    fn the_production_launcher_forwards_three_requests_under_the_research_policy() {
        let source = r#"
#include <arpa/inet.h>
#include <netinet/in.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
static int once(const char *body, int allow_empty, int truncated) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in addr;
    struct timeval tv;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons(17931);
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (fd < 0 || connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) return 1;
    char head[128];
    int n = snprintf(head, sizeof(head), "POST /v1/responses HTTP/1.1\r\nContent-Length: %zu\r\n\r\n", strlen(body) + truncated);
    if (write(fd, head, (size_t)n) != n || write(fd, body, strlen(body)) < 0) return 2;
    if (truncated && shutdown(fd, SHUT_WR) != 0) return 4;
    tv.tv_sec = 1;
    tv.tv_usec = 0;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    size_t got = 0;
    for (;;) {
        char buf[128];
        ssize_t read_count = read(fd, buf, sizeof(buf));
        if (read_count == 0) break;
        if (read_count < 0) return 13;
        got += (size_t)read_count;
    }
    close(fd);
    if (!allow_empty && got == 0) return 3;
    return 0;
}
int main(int argc, char **argv) {
    if (argc > 1 && argv[1][0] == 'e') return once("{\"err\":1}", 1, 0);
    if (argc > 1 && argv[1][0] == 't') return once("{}", 1, 1);
    return once("{\"n\":1}", 0, 0) || once("{\"n\":2}", 0, 0) || once("{\"n\":3}", 0, 0);
}
"#;
        let scratch = std::env::temp_dir().join(format!(
            "offish-relay-client-{}-{}",
            std::process::id(),
            auth::random().unwrap()
        ));
        let _scratch = OwnedDir::create(scratch.clone()).unwrap();
        let source_path = scratch.join("client.c");
        let client = scratch.join("client");
        fs::write(&source_path, source).unwrap();
        let compiled = Command::new("cc")
            .args(["-static", "-o"])
            .arg(&client)
            .arg(&source_path)
            .status()
            .unwrap();
        assert!(compiled.success());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let recorded = bodies.clone();
        let inflight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let inflight_worker = inflight.clone();
        let peak_worker = peak.clone();
        let relay = Relay::start_synthetic(
            Policy::Research,
            Instant::now() + Duration::from_secs(20),
            Arc::new(AtomicBool::new(false)),
            Arc::new(move |body| {
                let current = inflight_worker.fetch_add(1, Ordering::AcqRel) + 1;
                peak_worker.fetch_max(current, Ordering::AcqRel);
                recorded.lock().unwrap().push(body.to_vec());
                inflight_worker.fetch_sub(1, Ordering::AcqRel);
                if body == b"{\"err\":1}" {
                    Err(io::Error::other("upstream"))
                } else {
                    Ok(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                            .to_vec(),
                    )
                }
            }),
        )
        .unwrap();
        let success = run_launcher(&client, &relay, None);
        assert!(success.success(), "status {success}");
        assert_eq!(
            bodies.lock().unwrap().as_slice(),
            [
                b"{\"n\":1}".to_vec(),
                b"{\"n\":2}".to_vec(),
                b"{\"n\":3}".to_vec()
            ]
        );
        assert_eq!(peak.load(Ordering::Acquire), 1);
        let failed = run_launcher(&client, &relay, Some("e"));
        assert!(failed.success(), "status {failed}");
        assert_eq!(bodies.lock().unwrap().len(), 4);
        assert_eq!(bodies.lock().unwrap()[3], b"{\"err\":1}");
        assert_eq!(peak.load(Ordering::Acquire), 1);
        wait_until_done(&relay);
        assert!(post(&endpoint(&relay), b"{\"n\":5}").is_err());
        drop(relay);

        let (relay, bodies, _) = synthetic(Policy::Research, future());
        let truncated = run_launcher(&client, &relay, Some("truncated"));
        assert!(truncated.success(), "truncated request status {truncated}");
        wait_until_done(&relay);
        assert!(bodies.lock().unwrap().is_empty());
    }

    #[cfg(target_os = "linux")]
    fn run_launcher(client: &Path, relay: &Relay, arg: Option<&str>) -> std::process::ExitStatus {
        let mut command = super::super::sandbox(client, Some(relay)).unwrap();
        if let Some(arg) = arg {
            command.arg(arg);
        }
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("launcher client timed out");
            }
            thread::sleep(RECHECK);
        }
    }

    #[test]
    #[ignore = "live synthetic Ask requires explicit Secret Service and provider access"]
    fn signed_in_synthetic_ask() {
        assert_eq!(
            env::var("OFFISH_TEST_LIVE_CODEX").as_deref(),
            Ok("1"),
            "Set OFFISH_TEST_LIVE_CODEX=1 to authorize the synthetic provider request."
        );
        let data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::home_dir().unwrap().join(".local/share"));
        let accounts = auth::AccountStore::new(data.join("org.offish.desktop/siwc"));
        let stop = Arc::new(AtomicBool::new(false));
        let binary = binary().unwrap();
        verify_version(&binary, &stop).unwrap();
        let token = accounts.access_token().unwrap();
        let reply = turn(
            &binary,
            &token,
            json!({"request":"What is two plus two? Reply with the digit only.","document":null,"references":[]}),
            Mode::Ask,
            (MODEL.into(), None, "default".into()),
            &stop,
            None,
            |_| {},
            None,
            None,
            &mut super::NativeProgress::NotStarted,
            &mut |_| {},
        )
        .unwrap();
        assert!(reply.summary.contains('4') && reply.requires_edit == Some(false));
    }
}
