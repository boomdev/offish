//! Host-owned native workspace turns. Connectors launch providers; Offish
//! owns the snapshot, grant checks, settled diff, review and cleanup.
use super::{Event, Mode, ProviderContext};
use crate::workspace::research::{
    Evidence, Grant, SourceRef,
    projection::{Manifest, ScopeWatch},
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::time::Duration;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Weak, atomic::AtomicBool, mpsc},
    time::Instant,
};
#[cfg(target_os = "linux")]
use std::{
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
};

pub(in crate::agent) mod review;
#[cfg(all(test, windows))]
mod windows_qualify;
pub(in crate::agent) use review::ReviewGuard;

#[cfg(target_os = "linux")]
const RECHECK: Duration = Duration::from_millis(25);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::agent) struct Quote {
    pub(in crate::agent) path: String,
    pub(in crate::agent) line: usize,
    pub(in crate::agent) quote: String,
}

impl Quote {
    pub(in crate::agent) fn verify(
        &self,
        manifest: &Manifest,
        index: usize,
    ) -> io::Result<SourceRef> {
        let invalid =
            || io::Error::other("The quotation could not be verified against the saved source.");
        let file = manifest.files.get(&self.path).ok_or_else(invalid)?;
        let line = file
            .text
            .lines()
            .nth(self.line.checked_sub(1).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        if self.quote.trim().is_empty() || line != self.quote {
            return Err(invalid());
        }
        let start = line.as_ptr() as usize - file.text.as_ptr() as usize;
        Ok(SourceRef {
            path: self.path.clone(),
            line: self.line,
            end_line: self.line,
            evidence: Some(Evidence {
                id: (index + 1).to_string(),
                revision: file.revision.clone(),
                start,
                end: start + line.len(),
                cited: true,
            }),
        })
    }
}

pub(in crate::agent) struct ResultSet {
    pub manifest: Manifest,
    pub changes: std::collections::BTreeMap<String, String>,
    pub citations: Vec<SourceRef>,
    pub answer: String,
}

pub(in crate::agent) struct Task {
    pub(in crate::agent) question: serde_json::Value,
    pub(in crate::agent) files: Vec<crate::workspace::context::Snippet>,
    pub(in crate::agent) selection: Option<crate::agent::Captured>,
    pub(in crate::agent) mode: Mode,
}

impl Task {
    pub(in crate::agent) fn new(context: &ProviderContext<'_>) -> Self {
        let mut question = json!({
            "request":context.prompt,
            "conversation_history":context.followup,
            "review_decisions":context.working,
            "folders":context.folders,
            "creation_folder":context.creation_folder.map(|folder|&folder.key),
            "edit_target":context.selection.map(|s|json!({
                "path":s.path,"whole_body":s.whole,"from_byte":s.from,"to_byte":s.to,
                "passage":(!s.whole && s.text.len() <= crate::agent::DOCUMENT_BYTES).then_some(s.text.as_str())
            })),
        });
        question["citation_format"] = json!(
            "In summary put [[cite:1]] immediately after each supported claim, using the one-based position in your citations array. Repeat a marker where needed. Do not list sources separately."
        );
        if context.request_title {
            question["title_instructions"] = json!(super::TITLE_GUIDANCE);
        }
        Self {
            question,
            files: context.files.to_vec(),
            selection: context.selection.cloned(),
            mode: context.mode,
        }
    }

    pub(in crate::agent) fn prompt(
        &self,
        grant: &Grant,
        manifest: &Manifest,
    ) -> io::Result<String> {
        let mut input = self.question.clone();
        let stale = || {
            io::Error::other(
                "An attachment changed or is unavailable in the private workspace. Check the saved files and send again.",
            )
        };
        let mut paths = Vec::new();
        let mut attachments = Vec::new();
        for file in &self.files {
            if let Some(saved) = manifest.files.get(&file.path) {
                if saved.text != file.text {
                    return Err(stale());
                }
                paths.push(&file.path);
            } else if crate::workspace::research::supported_text(&file.path) {
                return Err(stale());
            } else {
                // Preserve separately approved small non-workspace formats.
                attachments.push(file);
            }
        }
        for reference in &grant.documents {
            let source = &reference.source;
            if manifest
                .files
                .get(&source.path)
                .is_none_or(|file| file.revision != source.revision)
            {
                return Err(stale());
            }
            paths.push(&source.path);
        }
        if let Some(target) = &self.selection
            && manifest
                .files
                .get(&target.path)
                .is_none_or(|file| file.revision != target.base)
        {
            return Err(stale());
        }
        input["roots"] = json!(grant.routes());
        input["attached_paths"] = json!(paths);
        input["additional_attachments"] = json!(attachments);
        Ok(input.to_string())
    }
}

/// Live grant and exclusion watch for one private snapshot.
#[derive(Clone)]
pub(in crate::agent) struct Scope {
    pub(in crate::agent) access: Weak<()>,
    pub(in crate::agent) watch: Arc<ScopeWatch>,
}

impl Scope {
    pub(in crate::agent) fn check(&self) -> io::Result<()> {
        if self.access.upgrade().is_none() {
            return Err(io::Error::other("Workspace access was revoked."));
        }
        self.watch.check()
    }
}

pub(in crate::agent) struct Snapshot {
    pub manifest: Manifest,
    pub scope: Scope,
    pub tree: PathBuf,
}

impl Snapshot {
    pub(in crate::agent) fn open(
        grant: &Grant,
        tree: &Path,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<Self> {
        let (manifest, watch) = grant.project(tree, stop, deadline)?;
        Ok(Self {
            manifest,
            scope: Scope {
                access: grant.pilot_access(),
                watch: Arc::new(watch),
            },
            tree: tree.to_owned(),
        })
    }

    /// Diff only after every writer has stopped. Provider answers and tool
    /// events are not evidence of what changed.
    pub(in crate::agent) fn settle(
        self,
        grant: &Grant,
        stop: &AtomicBool,
        deadline: Instant,
        mode: Mode,
        mut answer: String,
        quotes: Vec<Quote>,
        events: Option<&mpsc::Sender<Event>>,
    ) -> io::Result<ResultSet> {
        self.scope.check()?;
        self.manifest.verify(grant, stop, deadline)?;
        if let Some(events) = events {
            let _ = events.send(Event::Activity(
                "Native workspace · Checking proposed changes…".into(),
            ));
        }
        let changes = self.manifest.changes(&self.tree)?;
        if mode == Mode::Ask && !changes.is_empty() {
            return Err(io::Error::other(
                "The provider changed the read-only workspace.",
            ));
        }
        let citations = verify_quotes(&self.manifest, quotes, &mut answer);
        Ok(ResultSet {
            manifest: self.manifest,
            changes,
            citations,
            answer,
        })
    }
}

pub(in crate::agent) fn verify_quotes(
    manifest: &Manifest,
    quotes: Vec<Quote>,
    summary: &mut String,
) -> Vec<SourceRef> {
    let mut citations = vec![];
    let mut unverifiable = false;
    for (index, quote) in quotes.iter().enumerate() {
        match quote.verify(manifest, index) {
            Ok(source) => citations.push(source),
            Err(_) => unverifiable = true,
        }
    }
    if unverifiable {
        summary
            .push_str("\n\nOffish could not verify one or more citations against the saved files.");
    }
    citations
}

pub(in crate::agent) fn reply_text(
    mode: Mode,
    requires_edit: Option<bool>,
    summary: String,
) -> String {
    if mode == Mode::Ask && requires_edit == Some(true) {
        super::EDIT_MODE_GUIDANCE.into()
    } else {
        summary
    }
}

// Keep a pipe open for exactly the lifetime of the private copy. The helper
// still removes the entire directory on ordinary exit, including setup errors.
pub(in crate::agent) struct CopyCleanup {
    #[cfg(target_os = "linux")]
    child: Child,
    #[cfg(windows)]
    dir: PathBuf,
}

impl CopyCleanup {
    pub(in crate::agent) fn start(dir: &Path) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let shell = dir.join("bash");
            fs::write(
                &shell,
                include_bytes!(concat!(env!("OUT_DIR"), "/codex-workspace-shell")),
            )?;
            fs::set_permissions(&shell, fs::Permissions::from_mode(0o500))?;

            let mut guard = Command::new(shell);
            guard
                .current_dir(dir)
                .env_clear()
                .arg("--watch-private-copy")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            // A concurrent fork may keep the writer open until its next exec,
            // even with O_CLOEXEC. Retry only this local pre-dispatch helper.
            let until = Instant::now() + Duration::from_secs(1);
            loop {
                match guard.spawn() {
                    Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && Instant::now() < until => {
                        std::thread::sleep(RECHECK);
                    }
                    result => return result.map(|child| Self { child }),
                }
            }
        }
        #[cfg(windows)]
        {
            Ok(Self {
                dir: dir.to_owned(),
            })
        }
    }
}
impl Drop for CopyCleanup {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            // wait() closes the child's stdin first.
            let _ = self.child.wait();
        }
        #[cfg(windows)]
        {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

pub(in crate::agent) struct NativeOutput {
    pub snapshot: Snapshot,
    pub answer: String,
    pub quotes: Vec<Quote>,
    pub mode: Mode,
    pub cleanup: Option<CopyCleanup>,
    pub hold: Option<Box<dyn Send>>,
    pub deadline: Instant,
}

/// Host-supervised native turn. Settlement happens only after `work` returns,
/// which is after the connector has reaped the provider and its writers.
pub(in crate::agent) fn spawn_native(
    research: Option<std::sync::Arc<std::sync::Mutex<Grant>>>,
    failure: &'static str,
    work: impl FnOnce(
        &Grant,
        &mpsc::Sender<Event>,
        &std::sync::Arc<AtomicBool>,
    ) -> io::Result<NativeOutput>
    + Send
    + 'static,
    validate: impl Fn(&ResultSet) -> io::Result<()> + Send + 'static,
) -> Box<dyn Iterator<Item = Event> + Send> {
    let (send, events) = mpsc::channel();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let (worker, done) = super::Worker::pair();
    std::thread::spawn(move || {
        let _done = done;
        let result: io::Result<ResultSet> = (|| {
            let grant = research
                .as_ref()
                .ok_or_else(|| io::Error::other("The workspace grant has expired."))?
                .lock()
                .map_err(|_| io::Error::other("The workspace grant has expired."))?;
            let NativeOutput {
                snapshot,
                answer,
                quotes,
                mode,
                cleanup,
                hold,
                deadline,
            } = work(&grant, &send, &worker_stop)?;
            let settled = snapshot.settle(
                &grant,
                &worker_stop,
                deadline,
                mode,
                answer,
                quotes,
                Some(&send),
            )?;
            validate(&settled)?;
            drop(cleanup);
            drop(hold);
            Ok(settled)
        })();
        let event = match result {
            Ok(result) => Event::Workspace(Box::new(result)),
            Err(error) => Event::Failed(format!("{failure} {error} No changes were applied.")),
        };
        let _ = send.send(event);
    });
    super::publish_worker(worker);
    Box::new(NativeEvents { events, stop })
}

struct NativeEvents {
    events: mpsc::Receiver<Event>,
    stop: std::sync::Arc<AtomicBool>,
}
impl Iterator for NativeEvents {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => Some(Event::Pending),
            Err(mpsc::TryRecvError::Disconnected) => None,
        }
    }
}
impl Drop for NativeEvents {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(any(test, windows))]
pub(in crate::agent) fn private_dir(prefix: &str) -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    crate::platform::create_private_dir(&root, false)?;
    crate::platform::canonicalize(&root)
}
