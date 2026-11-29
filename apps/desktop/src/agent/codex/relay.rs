//! One private socket and one fixed HTTPS Responses request per approved turn.
use super::*;
use std::io::{BufRead, BufReader};
use std::os::fd::OwnedFd;
use std::os::unix::{
    fs::DirBuilderExt,
    net::{UnixListener, UnixStream},
};
use std::thread::{self, JoinHandle};

const URL: &str = "https://api.openai.com/v1/responses";
const MAX_BODY: usize = 1024 * 1024;

pub(super) struct Relay {
    pub(super) dir: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Relay {
    pub(super) fn start(token: &str) -> io::Result<Self> {
        let dir = Path::new("/tmp").join(format!("offish-turn-{}", auth::random()?));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let mut relay = Self {
            dir,
            stop: Arc::new(AtomicBool::new(false)),
            worker: None,
        };
        let launcher = relay.dir.join("launcher");
        fs::write(
            &launcher,
            include_bytes!(concat!(env!("OUT_DIR"), "/codex-relay-launcher")),
        )?;
        fs::set_permissions(launcher, fs::Permissions::from_mode(0o500))?;
        let listener = UnixListener::bind(relay.dir.join("responses.sock"))?;
        listener.set_nonblocking(true)?;
        let stop = relay.stop.clone();
        let token = token.to_owned();
        relay.worker = Some(thread::Builder::new().spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = forward(stream, &token, &stop);
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(RECHECK),
                    Err(_) => break,
                }
            }
        })?);
        Ok(relay)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn request(stream: &mut impl BufRead, stop: &AtomicBool) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        check(stop)?;
        // Bound reads even when a peer omits the line terminator.
        let room = 16384usize
            .checked_sub(head.len())
            .filter(|n| *n > 0)
            .ok_or_else(protocol_error)?;
        let chunk = stream.fill_buf()?;
        if chunk.is_empty() {
            return Err(protocol_error());
        }
        let end = chunk
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(chunk.len(), |i| i + 1);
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
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|v| (1..=MAX_BODY).contains(v))
                    .ok_or_else(protocol_error)?,
            );
        } else if header.name.eq_ignore_ascii_case("Transfer-Encoding")
            || header.name.eq_ignore_ascii_case("Content-Encoding")
        {
            return Err(protocol_error());
        }
    }
    let mut body = vec![0; len.ok_or_else(protocol_error)?];
    let mut rest = &mut body[..];
    while !rest.is_empty() {
        check(stop)?;
        let count = stream.read(rest)?;
        if count == 0 {
            return Err(protocol_error());
        }
        rest = &mut rest[count..];
    }
    Ok(body)
}

fn forward(stream: UnixStream, token: &str, stop: &AtomicBool) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let body = request(&mut BufReader::new(&stream), stop)?;
    check(stop)?;
    // curl constructs the destination, TLS identity and headers from host
    // configuration. Child-supplied headers and redirects cannot select an upstream.
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear().env("OFFISH_TURN_TOKEN", token).args([
        "--disable",
        "--proto",
        "=https",
        "--silent",
        "--no-buffer",
        "--http1.1",
        "--include",
        "--raw",
        "--connect-timeout",
        "10",
        "--max-time",
        "110",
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
    let mut child = curl
        .stdin(Stdio::piped())
        .stdout(OwnedFd::from(stream))
        .stderr(Stdio::null())
        .spawn()?;
    upload(&mut child, &body, stop)
}

fn upload(child: &mut Child, body: &[u8], stop: &AtomicBool) -> io::Result<()> {
    let result = (|| {
        let mut stdin = child.stdin.take().expect("piped curl input");
        nonblocking(&stdin)?;
        let mut remaining = body;
        while !remaining.is_empty() {
            check(stop)?;
            match stdin.write(remaining) {
                Ok(0) => return Err(protocol_error()),
                Ok(count) => remaining = &remaining[count..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(RECHECK),
                Err(e) => return Err(e),
            }
        }
        drop(stdin);
        loop {
            check(stop)?;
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
            let got = request(&mut raw.as_bytes(), &AtomicBool::new(false));
            assert_eq!(got.ok(), accepted.then(|| b"{}".to_vec()), "{head}");
        }
    }

    #[test]
    fn cancellation_reaps_the_active_upload() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "cat >/dev/null && echo ready && exec sleep 20"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = BufReader::new(child.stdout.take().unwrap());
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(|| upload(&mut child, b"synthetic request", &stop));
            let mut line = String::new();
            ready.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            stop.store(true, Ordering::Release);
            assert_eq!(
                worker.join().unwrap().unwrap_err().to_string(),
                cancelled().to_string()
            );
        });
        assert!(!child.try_wait().unwrap().unwrap().success());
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
        let stop = AtomicBool::new(false);
        let binary = binary().unwrap();
        verify_version(&binary, &stop).unwrap();
        let token = accounts.access_token().unwrap();
        let reply = turn(&binary, &token,
            json!({"request":"What is two plus two? Reply with the digit only.","document":null,"references":[]}),
            Mode::Ask, (MODEL.into(), None, "default".into()), &stop, || {}).unwrap();
        assert!(reply.summary.contains('4') && reply.requires_edit == Some(false));
    }
}
