//! Experimental ACP v1 client. No desktop driver, credentials or session ledger.
use serde_json::{Value, json};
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
        let mut child=Command::new("/usr/bin/bwrap").env_clear().current_dir("/")
            .args("--unshare-all --die-with-parent --new-session --clearenv --setenv HOME /home/test --setenv PATH /usr/bin --setenv OPENCODE_DISABLE_MODELS_FETCH true --setenv OPENCODE_DISABLE_AUTOUPDATE true --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/lib /lib --symlink usr/lib /lib64 --proc /proc --dev /dev --tmpfs /tmp --dir /home/test --tmpfs /work --remount-ro /work --chdir /work".split_ascii_whitespace())
            .args(command)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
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
        self.tx.try_send(bytes).map_err(|_| invalid())
    }

    fn receive(&self) -> io::Result<Value> {
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(invalid)?;
        self.rx.recv_timeout(left).map_err(|_| invalid())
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

    fn open(command: &[&str]) -> io::Result<Self> {
        let mut session = Self::launch(command)?;
        session.send(
            1,
            "initialize",
            json!({"protocolVersion":1,"clientCapabilities":{}}),
        )?;
        let hello = Self::result(session.receive()?, 1)?;
        if hello["protocolVersion"] != 1 || !hello["agentCapabilities"].is_object() {
            return Err(invalid());
        }
        session.send(2, "session/new", json!({"cwd":"/work","mcpServers":[]}))?;
        let opened = Self::result(session.receive()?, 2)?;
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
}

/// Probe an isolated, unconfigured installation. Catalog entries imply no authorization.
pub fn discover() -> io::Result<Vec<String>> {
    Ok(std::mem::take(&mut Session::open(OPENCODE)?.models))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FAKE: &str = include_str!("acp/fake.py");
    #[test]
    #[ignore = "requires Linux bubblewrap and Python"]
    fn fake_handshake() {
        let s = Session::open(&["/usr/bin/python3", "-I", "-c", FAKE]).unwrap();
        assert_eq!(s.models, ["fixture/model"]);
        assert_eq!(s.id, "fresh");
    }
    #[test]
    #[ignore = "requires installed OpenCode and bubblewrap"]
    fn installed_catalog() {
        assert!(!discover().unwrap().is_empty());
    }
}
