use crate::platform;
use serde_json::json;
use std::{
    fs::OpenOptions,
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 256 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) struct Trace {
    directory: PathBuf,
    attempt: String,
}

impl Trace {
    pub(super) fn new(directory: &Path) -> Option<Self> {
        if !cfg!(debug_assertions)
            || (!cfg!(test)
                && std::env::var_os("OFFISH_DEBUG_PROVIDER_SESSIONS").as_deref()
                    != Some(std::ffi::OsStr::new("1")))
        {
            return None;
        }
        Some(Self {
            directory: directory.to_owned(),
            attempt: format!(
                "{}-{}-{}",
                std::process::id(),
                now_ms(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ),
        })
    }

    pub(super) fn event(
        &self,
        event: &'static str,
        resume: bool,
        launch: Option<(usize, Option<usize>)>,
    ) {
        let (step, history_entries) = launch.unzip();
        let row = json!({
            "version": 1,
            "time_unix_ms": now_ms(),
            "platform": std::env::consts::OS,
            "provider": "cursor",
            "attempt": self.attempt,
            "event": event,
            "route": if resume { "resume" } else { "fresh" },
            "step": step,
            "history_entries": history_entries.flatten(),
        });
        if let Err(error) = append(&self.directory, format!("{row}\n").as_bytes()) {
            eprintln!(
                "Offish provider debug log write failed ({:?}).",
                error.kind()
            );
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn append(directory: &Path, row: &[u8]) -> io::Result<()> {
    let directory = platform::open_nofollow(directory, true)?;
    if !platform::private(&directory)? {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    let _lock = platform::lock(&directory)?;
    let path = platform::descriptor(&directory).join("provider-sessions.debug.ndjson");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = platform::open_with(&mut options, &path, false, true)?;
    let metadata = platform::stat(&file)?;
    use platform::MetadataExt;
    if !metadata.is_file() || metadata.nlink() != 1 || !platform::private(&file)? {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    if metadata.len() + row.len() as u64 > LIMIT {
        file.set_len(0)?;
    }
    file.seek(SeekFrom::End(0))?;
    file.write_all(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_restarts_when_size_limit_is_reached() {
        let directory = std::env::temp_dir().join(format!(
            "offish-debug-log-{}-{}",
            std::process::id(),
            now_ms()
        ));
        platform::create_private_dir(&directory, false).unwrap();
        let path = directory.join("provider-sessions.debug.ndjson");
        append(&directory, b"{}\n").unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(LIMIT).unwrap();
        drop(file);
        append(&directory, b"{\"event\":\"launched\"}\n").unwrap();
        let contents = std::fs::read_to_string(path).unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        assert_eq!(contents, "{\"event\":\"launched\"}\n");
    }
}
