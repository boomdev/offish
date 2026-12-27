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
        self.emit(
            event,
            resume,
            json!({"step":step,"history_entries":history_entries.flatten()}),
        );
    }

    pub(super) fn reply(
        &self,
        reply: &super::ReplyStream,
        step: usize,
        resume: bool,
        included: usize,
    ) {
        let result = reply.result.as_deref().unwrap_or_default();
        let body = super::strip_fence(result);
        let (values, offset) = super::value_count(body);
        self.emit(
            "reply",
            resume,
            json!({
                "step":step+1,"frames":reply.frames,"assistant_frames":reply.assistant_frames,
                "result_frames":reply.result_frames,"conflict":reply.conflicting_results,
                "bytes":result.len(),"values":values,"parsed_bytes":offset,
                "fenced":result.trim().starts_with("```"), "inline_documents":included
            }),
        );
    }

    pub(super) fn research(&self, step: usize, resume: bool, activity: &Research) {
        self.emit(
            "research",
            resume,
            json!({"step":step+1,"dispatch":activity}),
        );
    }

    fn emit(&self, event: &'static str, resume: bool, mut row: serde_json::Value) {
        let meta = json!({
            "version": 1,
            "time_unix_ms": now_ms(),
            "platform": std::env::consts::OS,
            "provider": "cursor",
            "attempt": self.attempt,
            "event": event,
            "route": if resume { "resume" } else { "fresh" },
        });
        row.as_object_mut()
            .unwrap()
            .extend(meta.as_object().unwrap().clone());
        if let Err(error) = append(&self.directory, format!("{row}\n").as_bytes()) {
            eprintln!(
                "Offish provider debug log write failed ({:?}).",
                error.kind()
            );
        }
    }
}

// Keep only known operations and numeric offsets. Provider requests, IDs,
// paths, queries, excerpts and arbitrary response fields never enter the log.
#[derive(serde::Serialize)]
pub(super) struct Research {
    operation: &'static str,
    requested: [Option<usize>; 3],
    start: Option<u64>,
    end: Option<u64>,
    more: bool,
}

impl Research {
    pub(super) fn record(request: &super::ResearchRequest, note: &str) -> Self {
        use super::ResearchRequest::*;
        let (operation, requested) = match request {
            ReadSheet(_) => ("Worksheet cells", [None; 3]),
            SearchText(_) => ("Search", [None; 3]),
            ReadExcerpt {
                start_line,
                end_line,
                offset,
                ..
            } => ("Excerpt", [Some(*start_line), Some(*end_line), *offset]),
            ReadDocument { start, end, .. } => ("Document", [Some(*start), Some(*end), None]),
            DocumentOutline { from, .. } => ("Headings only", [*from, None, None]),
            ReadSection { start, offset, .. } => ("Section", [Some(*start), None, *offset]),
            LookupReference { from, .. } => ("Reference lookup", [*from, None, None]),
        };
        let result = serde_json::from_str::<serde_json::Value>(note).unwrap_or_default();
        Self {
            operation,
            requested,
            start: result["start"].as_u64(),
            end: result["end"].as_u64(),
            more: !result["next"].is_null() || result["truncated"] == true,
        }
    }

    pub(super) fn label(&self) -> String {
        let range = match (self.start, self.end) {
            (Some(start), Some(end)) => format!(" · bytes {start}–{end}"),
            _ => String::new(),
        };
        format!(
            "Offish tools · {}{range}{}",
            self.operation,
            if self.more { " · more available" } else { "" }
        )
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
