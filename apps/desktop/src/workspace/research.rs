//! Bounded search and excerpt reads inside one approved research scope.

mod pages;
mod sections;
pub(crate) use pages::{SEARCH_GUIDANCE, SearchQuery};
pub(crate) use sections::matches_reference;
pub(crate) use sections::{ResearchRequest, SECTION_GUIDANCE};

use super::search::rules;
use super::{descriptor, identity, is_markdown, open, revision};
use crate::platform::{self, MetadataExt, Stat};
use crate::workspaces::ActiveWorkspace;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

pub(crate) const DOCUMENT_CALLS: u8 = 12;
struct Snapshot {
    path: String,
    stat: Stat,
    text: std::sync::Arc<String>,
}

const VISITS: usize = 2_000;
const DISK: u64 = 8 * 1024 * 1024;
const RESULT: usize = 8 * 1024;
const TOTAL: usize = 64 * 1024;
const QUERY: usize = 256;

pub(crate) fn exhausted(budget: &str) -> io::Error {
    io::Error::other(format!(
        "The {budget} budget is exhausted. Coverage may be incomplete. Ask about one section or attach a passage."
    ))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub id: String,
    pub revision: String,
    pub start: usize,
    pub end: usize,
    pub cited: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SourceRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
    pub path: String,
    pub line: usize,
    pub end_line: usize,
}

#[derive(Clone)]
pub struct Capture {
    pub id: String,
    pub path: String,
    pub revision: String,
    pub text: String,
    pub from: usize,
    pub to: usize,
    pub crlf: bool,
}

#[derive(Serialize)]
pub(crate) struct RouteLabel {
    path: String,
    name: String,
}

#[derive(Serialize)]
pub(crate) struct DocumentReference {
    pub id: String,
    pub label: String,
    pub bytes: u64,
    #[serde(skip)]
    pub(crate) source: super::context::MarkdownSource,
}

pub struct Grant {
    workspace_id: u64,
    root_access: std::sync::Weak<()>,
    turn_access: std::sync::Weak<()>,
    pub(crate) documents: Vec<DocumentReference>,
    roots: Vec<ScopeRoot>,
    private: Vec<PathBuf>,
    private_ids: Vec<(u64, u64)>,
    pub label: String,
    routes: Vec<RouteLabel>,
    pub find_target: bool,
    pub(crate) explicit_capture: bool,
    calls: u8,
    snapshot: Option<Snapshot>,
    recent_ranges: Vec<(String, usize, usize)>,
    visited: usize,
    disk: u64,
    result_bytes: usize,
    seen_calls: Vec<String>,
    search_pages: Vec<pages::Continuation>,
    pub sources: Vec<SourceRef>,
    pub capture: Option<Capture>,
    pub(crate) group_captures: Vec<Capture>,
}

struct ScopeRoot {
    index: usize,
    prefix: String,
    root_dir: File,
    root_path: PathBuf,
    root_identity: (u64, u64),
    expected: PathBuf,
    scope_identity: (u64, u64),
}

impl Grant {
    pub fn prepare(
        workspace: &ActiveWorkspace,
        private_paths: &[PathBuf],
        scope: &str,
        folder: Option<&str>,
        find_target: bool,
    ) -> io::Result<Self> {
        let private: Vec<_> = private_paths
            .iter()
            .filter_map(|path| crate::workspace::search::resolved_location(path))
            .collect();
        let private_ids = private
            .iter()
            .filter_map(|path| {
                platform::stat_path(path)
                    .ok()
                    .map(|metadata| identity(&metadata))
            })
            .collect();
        let roots = match scope {
            "workspace" => workspace_roots(workspace)?,
            "folder" => folder_root(
                workspace,
                folder.ok_or_else(|| {
                    io::Error::other("Choose a saved folder before researching it.")
                })?,
            )?,
            _ => {
                return Err(io::Error::other(
                    "Choose no research, a saved folder, or the workspace.",
                ));
            }
        };
        if roots.is_empty() {
            return Err(io::Error::other(
                "Open a workspace folder before researching.",
            ));
        }
        let mut grant = Self {
            workspace_id: workspace.record.id,
            root_access: workspace.root_access(),
            turn_access: Default::default(),
            documents: Vec::new(),
            roots,
            private,
            private_ids,
            label: String::new(),
            routes: Vec::new(),
            find_target,
            explicit_capture: false,
            calls: 0,
            snapshot: None,
            recent_ranges: Vec::new(),
            visited: 0,
            disk: 0,
            result_bytes: 0,
            seen_calls: Vec::new(),
            search_pages: Vec::new(),
            sources: Vec::new(),
            capture: None,
            group_captures: Vec::new(),
        };
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        for index in (0..grant.roots.len()).rev() {
            match grant.open_scope(index, "", true, &stop, deadline) {
                Ok(_) => {}
                Err(error) if scope == "workspace" && excluded_error(&error) => {
                    grant.roots.remove(index);
                }
                Err(error) => return Err(error),
            }
        }
        if grant.roots.is_empty() {
            return Err(io::Error::other(
                "No workspace folders are available for AI research.",
            ));
        }
        let routes: Vec<_> = grant
            .roots
            .iter()
            .map(|root| RouteLabel {
                path: root.route(),
                name: display_scope(workspace, root),
            })
            .collect();
        let label = routes
            .iter()
            .map(|route| route.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Ok(Self {
            label,
            routes,
            ..grant
        })
    }

    pub(crate) fn bind_document(
        &mut self,
        workspace: &ActiveWorkspace,
        source: super::context::MarkdownSource,
    ) -> io::Result<()> {
        use ring::rand::{SecureRandom, SystemRandom};
        self.check_routed_path(&source.path)?;
        // Until DC-13 each read validates the entire saved snapshot. Allow at
        // least one validation per named document within a fresh grant.
        let bound_bytes: u64 = self.documents.iter().map(|doc| doc.bytes).sum();
        if source.bytes > DISK.saturating_sub(bound_bytes) {
            return Err(io::Error::other(
                "These Markdown references exceed the 8 MiB research budget. Attach fewer files or select a passage.",
            ));
        }
        let mut random = [0u8; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| io::Error::other("Could not create a document reference."))?;
        self.documents.push(DocumentReference {
            id: random.iter().map(|byte| format!("{byte:02x}")).collect(),
            label: workspace.reference_label(&source.path)?,
            bytes: source.bytes,
            source,
        });
        Ok(())
    }

    pub fn revalidate(&self, workspace: &ActiveWorkspace) -> io::Result<()> {
        if self.workspace_id != workspace.record.id {
            return Err(changed());
        }
        for root in &self.roots {
            let route = root.route();
            let (_, current, relative) = workspace.route(&route)?;
            if relative != root.prefix {
                return Err(changed());
            }
            let live = platform::real_path(&current.root)?;
            if live != root.root_path
                || identity(&platform::stat(&current.root)?) != root.root_identity
            {
                return Err(changed());
            }
            let mut handle = current.root.try_clone()?;
            if !root.prefix.is_empty() {
                for name in root.prefix.split('/') {
                    handle = open(&descriptor(&handle).join(name), true)?;
                }
            }
            if platform::real_path(&handle)? != root.expected
                || identity(&platform::stat(&handle)?) != root.scope_identity
            {
                return Err(changed());
            }
        }
        Ok(())
    }

    pub fn summary(&self, destination: &str) -> String {
        let intent = if self.find_target {
            " Codex may choose one saved Markdown file inside this scope."
        } else {
            ""
        };
        format!(
            "Codex may receive excerpts it chooses from {} for this turn.{intent} Destination: {destination}.",
            self.label
        )
    }

    pub(crate) fn routes(&self) -> &[RouteLabel] {
        &self.routes
    }

    pub(crate) fn check_routed_path(&self, path: &str) -> io::Result<()> {
        self.locate(path).map(|_| ())
    }

    pub(crate) fn list_mentioned_folder(
        &mut self,
        prompt: &str,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> Option<String> {
        let words = |text: &str| {
            text.split(|character: char| !character.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        };
        let prompt = words(prompt);
        if !prompt.iter().any(|word| {
            matches!(
                word.as_str(),
                "file" | "files" | "list" | "folder" | "inside" | "contains"
            )
        }) {
            return None;
        }
        let mut matches = self.routes.iter().filter(|route| {
            let key = words(&route.path);
            if !key.is_empty() && prompt.windows(key.len()).any(|part| part == key) {
                return true;
            }
            let name = words(&route.name);
            !name.is_empty()
                && name != ["workspace"]
                && prompt.windows(name.len()).any(|part| part == name)
        });
        let directory = matches.next()?.path.clone();
        if matches.next().is_some() {
            return None;
        }
        let listing = self.list_directory(&directory, stop, deadline).ok()?;
        // A single saved text file can answer a question about what the folder
        // contains without requiring a second provider tool call.
        let mut files = listing.lines().skip(1).filter_map(|line| {
            let entry: serde_json::Value = serde_json::from_str(line).ok()?;
            if entry["kind"] != "file" {
                return None;
            }
            entry["path"]
                .as_str()
                .filter(|path| supported_text(path))
                .map(str::to_owned)
        });
        if !listing.ends_with("[truncated]")
            && let Some(file) = files.next()
            && files.next().is_none()
            && let Ok(excerpt) = self.read("offish-folder-preview", &file, 1, 16, stop, deadline)
        {
            return Some(format!("{listing}\n{excerpt}"));
        }
        Some(listing)
    }

    fn list_directory(
        &mut self,
        directory: &str,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<String> {
        let (index, relative) = match self.roots.iter().position(|root| root.route() == directory) {
            Some(index) => (index, String::new()),
            None => self.locate(directory)?,
        };
        let (handle, _) = self.open_scope(index, &relative, true, stop, deadline)?;
        let mut reply = format!("Visible saved entries in {directory}:\n");
        let mut listed = 0;
        let mut truncated = false;
        for entry in fs::read_dir(descriptor(&handle))? {
            self.ready(stop, deadline)?;
            if self.visited >= VISITS {
                truncated = true;
                break;
            }
            self.visited += 1;
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| visible(name)) else {
                continue;
            };
            let kind = entry.file_type()?;
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let path = if relative.is_empty() {
                name.to_owned()
            } else {
                format!("{relative}/{name}")
            };
            let child = match self.open_scope(index, &path, kind.is_dir(), stop, deadline) {
                Ok((child, _)) => child,
                Err(error) if excluded_error(&error) => continue,
                Err(error) => return Err(error),
            };
            if kind.is_file() && platform::stat(&child)?.nlink() != 1 {
                continue;
            }
            let item = serde_json::json!({
                "path": self.roots[index].routed(&path),
                "kind": if kind.is_dir() { "folder" } else { "file" }
            });
            let row = format!("{item}\n");
            if listed == 24 || reply.len() + row.len() + 32 > RESULT {
                truncated = true;
                break;
            }
            reply.push_str(&row);
            listed += 1;
        }
        if truncated {
            reply.push_str("[truncated]");
        } else if listed == 0 {
            reply.push_str("No visible saved entries.");
        }
        self.bounded_reply(reply)
    }

    pub(crate) fn activate_documents(&mut self) -> std::sync::Arc<()> {
        let access = std::sync::Arc::new(());
        self.turn_access = std::sync::Arc::downgrade(&access);
        access
    }

    fn document_access(&self, stop: &AtomicBool, deadline: Instant) -> io::Result<()> {
        self.ready(stop, deadline)?;
        if self.turn_access.strong_count() == 0 || self.root_access.strong_count() == 0 {
            return Err(changed());
        }
        Ok(())
    }

    /// Both adapters may request a corrected offset with a fresh budgeted call.
    /// All other failures terminate the turn without provider-visible file details.
    pub(crate) fn document_reply(
        &mut self,
        call: &str,
        id: &str,
        range: std::ops::Range<usize>,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<(bool, String)> {
        match self.read_document(call, id, range, stop, deadline) {
            Err(error)
                if error.kind() == io::ErrorKind::InvalidInput
                    && self.documents.iter().any(|doc| doc.id == id) =>
            {
                let note = self.bounded_reply("Invalid byte range. Choose UTF-8 and CRLF boundaries within the document size.".into())?;
                Ok((false, note))
            }
            result => result.map(|text| (true, text)),
        }
    }

    /// Read a half-open UTF-8 byte range from this turn's opaque document ID.
    /// The serialized reply, including escapes and metadata, shares the research budget.
    pub fn read_document(
        &mut self,
        call_id: &str,
        id: &str,
        range: std::ops::Range<usize>,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<String> {
        self.begin(call_id, stop, deadline)?;
        let index = self.document_index(id, stop, deadline)?;
        let source = &self.documents[index].source;
        if range.end as u64 > source.bytes
            || range.start > range.end
            || (range.is_empty() && range.end as u64 != source.bytes)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid document byte range.",
            ));
        }
        let key = (id.to_owned(), range.start, range.end);
        if self.recent_ranges.iter().filter(|r| **r == key).count() >= 4 {
            return Err(exhausted("repeated range"));
        }
        self.recent_ranges.push(key);
        let text = self.document_text(index, stop, deadline)?;
        self.range_reply(index, &text, range, false, stop, deadline)
    }

    fn document_index(&self, id: &str, stop: &AtomicBool, deadline: Instant) -> io::Result<usize> {
        self.document_access(stop, deadline)?;
        self.documents
            .iter()
            .position(|doc| doc.id == id)
            .ok_or_else(|| io::Error::other("Unknown document reference."))
    }

    fn document_text(
        &mut self,
        index: usize,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<std::sync::Arc<String>> {
        let path = self.documents[index].source.path.clone();
        if let Some(saved) = self.snapshot.as_ref().filter(|s| s.path == path) {
            let check = self
                .locate(&path)
                .and_then(|(i, rel)| self.open_scope(i, &rel, false, stop, deadline))
                .and_then(|(file, _)| platform::stat(&file));
            if let Ok(now) = check {
                let old = &saved.stat;
                if now.is_file()
                    && now.nlink() == 1
                    && identity(&now) == identity(old)
                    && now.len() == old.len()
                    && now.mtime() == old.mtime()
                    && now.mtime_nsec() == old.mtime_nsec()
                    && now.ctime() == old.ctime()
                    && now.ctime_nsec() == old.ctime_nsec()
                {
                    self.document_access(stop, deadline)?;
                    return Ok(saved.text.clone());
                }
            }
            self.snapshot = None;
            self.documents.remove(index);
            return Err(changed());
        }
        self.snapshot = None;
        let (text, metadata) = match self.load(&path, stop, deadline) {
            Ok(saved) => saved,
            Err(error) => {
                self.documents.remove(index);
                return Err(error);
            }
        };
        let source = &self.documents[index].source;
        if text.len() as u64 != source.bytes
            || revision(&metadata, text.as_bytes()) != source.revision
        {
            self.documents.remove(index);
            return Err(io::Error::other("The document changed. Attach it again."));
        }
        self.document_access(stop, deadline)?;
        let text = std::sync::Arc::new(text);
        self.snapshot = Some(Snapshot {
            path,
            stat: metadata,
            text: text.clone(),
        });
        Ok(text)
    }

    pub(crate) fn resolve_citations(&mut self, answer: &str) -> String {
        let marker = regex::Regex::new(r"\[\[cite:([^\]\n]*)\]\]").unwrap();
        marker
            .replace_all(answer, |caps: &regex::Captures<'_>| {
                for (i, source) in self.sources.iter_mut().enumerate() {
                    if let Some(ev) = &mut source.evidence
                        && ev.id == caps[1]
                    {
                        ev.cited = true;
                        return format!("[Source {}]", i + 1);
                    }
                }
                "[unverified citation]".to_string()
            })
            .into_owned()
    }

    fn range_reply(
        &mut self,
        index: usize,
        text: &str,
        range: std::ops::Range<usize>,
        section: bool,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<String> {
        let doc = &self.documents[index];
        let id = &doc.id;
        let path = doc.source.path.clone();
        let revision = doc.source.revision.clone();
        let limit = if section { range.end } else { text.len() };
        let boundary = |at: usize| {
            text.is_char_boundary(at)
                && !(at > 0 && text.as_bytes().get(at - 1..=at) == Some(b"\r\n"))
        };
        if !boundary(range.start) || !boundary(range.end) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A document range cannot split UTF-8 or CRLF.",
            ));
        }
        let evidence_id = format!("{}-{}", id, self.calls);
        let start = range.start;
        let mut end = range.end.min(start + RESULT);
        let room = RESULT.min(TOTAL.saturating_sub(self.result_bytes));
        let reply = loop {
            while !boundary(end) {
                end -= 1;
            }
            if end == start && !range.is_empty() {
                return Err(exhausted("research result"));
            }
            let json = serde_json::json!({
                "evidence": (end>start).then_some(&evidence_id), "id": id, "start": start, "end": end, "text": &text[start..end],
                "next": (end < limit).then_some(end),
                "truncated": end < range.end,
            })
            .to_string();
            if json.len() <= room {
                break json;
            }
            if end == start {
                return Err(exhausted("research result"));
            }
            // Escaped control characters can expand to six times the source length.
            end = start + (end - start) * room / json.len();
        };
        let line = 1 + text[..start].bytes().filter(|&b| b == b'\n').count();
        let end_line = line
            + text.as_bytes()[start..end.saturating_sub(1).max(start)]
                .iter()
                .copied()
                .filter(|&b| b == b'\n')
                .count();
        self.document_access(stop, deadline)?;
        let reply = self.bounded_reply(reply)?;
        if end > start {
            self.sources.push(SourceRef {
                evidence: Some(Evidence {
                    id: evidence_id,
                    revision,
                    start,
                    end,
                    cited: false,
                }),
                path,
                line,
                end_line,
            });
        }
        Ok(reply)
    }

    pub fn read(
        &mut self,
        call_id: &str,
        path: &str,
        start_line: usize,
        end_line: usize,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<String> {
        self.begin(call_id, stop, deadline)?;
        if start_line == 0 || end_line < start_line {
            return Err(io::Error::other("The line range is invalid."));
        }
        let (text, metadata) = self.load(path, stop, deadline)?;
        let line_count = text.lines().count();
        let full = start_line == 1
            && end_line >= line_count
            && if self.explicit_capture {
                end_line == 1_000_000
            } else {
                line_count > 0
            };
        if (!full || !self.find_target) && end_line - start_line > 40 {
            return Err(io::Error::other("The line range is invalid."));
        }
        self.ready(stop, deadline)?;
        if self.find_target && full {
            if self.capture.is_none()
                || self.explicit_capture
                    && self.group_captures.len() < super::review::changesets::MAX_FILES
                    && !self
                        .group_captures
                        .iter()
                        .any(|capture| capture.path == path)
            {
                return self.capture_reply(path, &text, &metadata);
            }
            if self.explicit_capture {
                return self.bounded_reply(
                    "That target was already captured or the changeset capture budget was reached."
                        .into(),
                );
            }
        }
        let excerpt = text
            .lines()
            .skip(start_line - 1)
            .take(end_line - start_line + 1)
            .collect::<Vec<_>>()
            .join("\n");
        if excerpt.is_empty() {
            return self.bounded_reply("No matching lines.".into());
        }
        let Some((shown, end_line)) =
            self.preview(path, start_line, end_line.min(line_count), &excerpt)
        else {
            return self.bounded_reply("[truncated]".into());
        };
        if self.result_bytes + shown.len() > TOTAL {
            return self.bounded_reply("[truncated]".into());
        }
        let shown = self.bounded_reply(shown)?;
        self.sources.push(SourceRef {
            evidence: None,
            path: path.to_owned(),
            line: start_line,
            end_line,
        });
        Ok(shown)
    }

    fn begin(&mut self, call_id: &str, stop: &AtomicBool, deadline: Instant) -> io::Result<()> {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::other("Research was cancelled."));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Codex timed out."));
        }
        if call_id.is_empty()
            || call_id.len() > 128
            || self.seen_calls.iter().any(|seen| seen == call_id)
        {
            return Err(io::Error::other("The tool call is invalid or repeated."));
        }
        if self.calls
            >= if self.documents.is_empty() {
                5
            } else {
                DOCUMENT_CALLS
            }
        {
            return Err(exhausted("research"));
        }
        self.calls += 1;
        self.seen_calls.push(call_id.to_owned());
        Ok(())
    }

    fn ready(&self, stop: &AtomicBool, deadline: Instant) -> io::Result<()> {
        if stop.load(Ordering::Acquire) {
            return Err(io::Error::other("Research was cancelled."));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Codex timed out."));
        }
        Ok(())
    }

    fn preview(
        &self,
        path: &str,
        line: usize,
        end_line: usize,
        text: &str,
    ) -> Option<(String, usize)> {
        let header = format!("{path}:{line}-{end_line} ");
        let notice = " [truncated]";
        if header.len() >= RESULT {
            return None;
        }
        let mut room = RESULT - header.len();
        let truncated = text.len() > room;
        if truncated && room > notice.len() {
            room -= notice.len();
        }
        let body = trim_utf8(text, room);
        let end_line = line + body.lines().count().saturating_sub(1);
        let rendered = format!(
            "{path}:{line}-{end_line} {body}{}",
            if truncated { notice } else { "" }
        );
        (!body.is_empty() && rendered.len() <= RESULT).then_some((rendered, end_line))
    }

    fn bounded_reply(&mut self, reply: String) -> io::Result<String> {
        if self.result_bytes + reply.len() > TOTAL {
            return Err(exhausted("research result"));
        }
        self.result_bytes += reply.len();
        Ok(reply)
    }

    fn capture_reply(&mut self, path: &str, text: &str, metadata: &Stat) -> io::Result<String> {
        if !is_markdown(Path::new(path)) {
            return self.bounded_reply("No eligible saved file.".into());
        }
        let Some((from, to)) = editable_span(text) else {
            return self.bounded_reply("No eligible saved file.".into());
        };
        let body = &text[from..to];
        if body.len() > 48 * 1024 {
            return self
                .bounded_reply("The saved file does not fit in the research budget.".into());
        }
        let start_line = text[..from].lines().count() + 1;
        let occupied = body.lines().count().max(1);
        let end_line = start_line + occupied - 1;
        let id = format!("capture-{}", self.calls);
        let reply = format!("{path}:{start_line}-{end_line}\n{body}\ncapture_id={id}");
        if self.result_bytes + reply.len() > TOTAL {
            return self
                .bounded_reply("The saved file does not fit in the research budget.".into());
        }
        let reply = self.bounded_reply(reply)?;
        self.sources.push(SourceRef {
            evidence: None,
            path: path.to_owned(),
            line: start_line,
            end_line,
        });
        let capture = Capture {
            id,
            path: path.to_owned(),
            revision: revision(metadata, text.as_bytes()),
            text: body.to_owned(),
            from,
            to,
            crlf: text.contains("\r\n"),
        };
        if self.explicit_capture {
            self.group_captures.push(capture.clone());
        }
        if self.capture.is_none() {
            self.capture = Some(capture);
        }
        Ok(reply)
    }

    fn load(
        &mut self,
        path: &str,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<(String, Stat)> {
        let (index, relative) = self.locate(path)?;
        let (file, _) = self.open_scope(index, &relative, false, stop, deadline)?;
        let metadata = platform::stat(&file)?;
        if !supported_text(path) {
            return Err(io::Error::other("That file is not supported text."));
        }
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::other("That path is not a readable file."));
        }
        let room = DISK.saturating_sub(self.disk);
        if metadata.len() > room {
            return Err(exhausted("research disk"));
        }
        let mut bytes = Vec::new();
        let mut reader = file.try_clone()?.take(metadata.len().saturating_add(1));
        let mut block = [0; 65536];
        loop {
            self.ready(stop, deadline)?;
            let n = reader.read(&mut block)?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&block[..n]);
        }
        self.disk = self.disk.saturating_add(bytes.len() as u64);
        if self.disk > DISK {
            return Err(exhausted("research disk"));
        }
        let text = stable_text(&file, &metadata, bytes)?;
        Ok((text, metadata))
    }

    fn locate(&self, path: &str) -> io::Result<(usize, String)> {
        let index = self
            .roots
            .iter()
            .position(|root| {
                path == root.route() || path.starts_with(&format!("{}/", root.route()))
            })
            .ok_or_else(|| io::Error::other("That path is outside the research scope."))?;
        let scope = &self.roots[index];
        let relative = path
            .strip_prefix(&scope.route())
            .unwrap_or("")
            .trim_start_matches('/');
        if relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(io::Error::other("That path is outside the research scope."));
        }
        Ok((index, relative.to_owned()))
    }

    fn walk(
        &mut self,
        index: usize,
        directory: &str,
        stop: &AtomicBool,
        deadline: Instant,
        mut visit: impl FnMut(&str, &str, &Stat) -> io::Result<bool>,
    ) -> io::Result<()> {
        let mut pending = vec![directory.to_owned()];
        while let Some(relative) = pending.pop() {
            self.ready(stop, deadline)?;
            let (directory_handle, rules) =
                match self.open_scope(index, &relative, true, stop, deadline) {
                    Ok(opened) => opened,
                    Err(error) if excluded_error(&error) => continue,
                    Err(error) => return Err(error),
                };
            // Filesystem enumeration order can change between pages. Charge
            // visits before buffering entries so sorting stays bounded.
            let mut entries = Vec::new();
            for entry in fs::read_dir(descriptor(&directory_handle))? {
                self.ready(stop, deadline)?;
                self.visited += 1;
                if self.visited > VISITS {
                    return Err(exhausted("research visit"));
                }
                entries.push(entry?);
            }
            entries.sort_unstable_by_key(|entry| entry.file_name());
            let pending_start = pending.len();
            for entry in entries {
                self.ready(stop, deadline)?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if !visible(name) {
                    continue;
                }
                let path = if relative.is_empty() {
                    name.to_owned()
                } else {
                    format!("{relative}/{name}")
                };
                let kind = entry.file_type()?;
                if kind.is_symlink() {
                    continue;
                }
                let is_dir = kind.is_dir();
                let root_relative = self.roots[index].full(&path);
                if rules::excluded(&rules, &root_relative, name, is_dir) {
                    continue;
                }
                let routed = self.roots[index].routed(&path);
                if is_dir {
                    pending.push(path);
                    continue;
                }
                if !supported_text(&path) {
                    continue;
                }
                let (file, _) = match self.open_scope(index, &path, false, stop, deadline) {
                    Ok(opened) => opened,
                    Err(error) if excluded_error(&error) => continue,
                    Err(error) => return Err(error),
                };
                let metadata = platform::stat(&file)?;
                if !metadata.is_file() || metadata.nlink() != 1 {
                    continue;
                }
                let room = DISK.saturating_sub(self.disk);
                if metadata.len() > room {
                    return Err(exhausted("research disk"));
                }
                let mut bytes = Vec::new();
                file.try_clone()?.take(room).read_to_end(&mut bytes)?;
                self.disk = self.disk.saturating_add(bytes.len() as u64);
                let Ok(text) = stable_text(&file, &metadata, bytes) else {
                    continue;
                };
                if !visit(&routed, &text, &metadata)? {
                    return Ok(());
                }
            }
            pending[pending_start..].reverse();
        }
        Ok(())
    }

    fn open_scope(
        &self,
        index: usize,
        relative: &str,
        directory: bool,
        stop: &AtomicBool,
        deadline: Instant,
    ) -> io::Result<(File, Vec<rules::DirectoryRules>)> {
        self.ready(stop, deadline)?;
        let scope = &self.roots[index];
        let live = platform::real_path(&scope.root_dir)?;
        let metadata = platform::stat(&scope.root_dir)?;
        if scope
            .root_path
            .components()
            .any(|part| part.as_os_str() == ".git")
            || self.private.iter().any(|private| live.starts_with(private))
            || self.private_ids.contains(&identity(&metadata))
        {
            return Err(io::Error::other("That path is excluded."));
        }
        if live != scope.root_path || identity(&metadata) != scope.root_identity {
            return Err(changed());
        }
        let mut handle = scope.root_dir.try_clone()?;
        let mut rules = vec![rules::DirectoryRules::read(&handle, "")?];
        let mut prefix = String::new();
        if !scope.prefix.is_empty() {
            let names: Vec<_> = scope.prefix.split('/').collect();
            for name in names {
                descend(
                    self,
                    scope,
                    &mut handle,
                    &mut rules,
                    &mut prefix,
                    name,
                    true,
                )?;
            }
        }
        if platform::real_path(&handle)? != scope.expected
            || identity(&platform::stat(&handle)?) != scope.scope_identity
        {
            return Err(changed());
        }
        if relative.is_empty() {
            return Ok((handle, rules));
        }
        let names: Vec<_> = relative.split('/').collect();
        for (step, name) in names.iter().enumerate() {
            descend(
                self,
                scope,
                &mut handle,
                &mut rules,
                &mut prefix,
                name,
                step + 1 < names.len() || directory,
            )?;
        }
        Ok((handle, rules))
    }
}

fn descend(
    grant: &Grant,
    scope: &ScopeRoot,
    handle: &mut File,
    rules: &mut Vec<rules::DirectoryRules>,
    prefix: &mut String,
    name: &str,
    is_dir: bool,
) -> io::Result<()> {
    if !visible(name) {
        return Err(io::Error::other("That path is outside the research scope."));
    }
    let next = if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    };
    if rules::excluded(rules, &next, name, is_dir) {
        return Err(io::Error::other("That path is excluded."));
    }
    *handle = open(&descriptor(&*handle).join(name), is_dir)
        .map_err(|_| io::Error::other("That path is outside the research scope."))?;
    let location = platform::real_path(handle)?;
    let metadata = platform::stat(handle)?;
    let inside = location == scope.expected || location.starts_with(&scope.expected);
    let inside_root = location.starts_with(&scope.root_path);
    if grant
        .private
        .iter()
        .any(|private| location.starts_with(private))
        || grant.private_ids.contains(&identity(&metadata))
    {
        return Err(io::Error::other("That path is excluded."));
    }
    if !inside_root
        || (prefix.len() >= scope.prefix.len() && !inside)
        || if is_dir {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(io::Error::other("That path is outside the research scope."));
    }
    *prefix = next;
    if is_dir {
        rules.push(rules::DirectoryRules::read(handle, prefix)?);
    }
    Ok(())
}

impl ScopeRoot {
    fn route(&self) -> String {
        if self.prefix.is_empty() {
            format!("root-{}", self.index)
        } else {
            format!("root-{}/{}", self.index, self.prefix)
        }
    }

    fn full(&self, relative: &str) -> String {
        if self.prefix.is_empty() {
            relative.to_owned()
        } else if relative.is_empty() {
            self.prefix.clone()
        } else {
            format!("{}/{relative}", self.prefix)
        }
    }

    fn routed(&self, relative: &str) -> String {
        if self.prefix.is_empty() {
            format!("root-{}/{relative}", self.index)
        } else if relative.is_empty() {
            format!("root-{}/{}", self.index, self.prefix)
        } else {
            format!("root-{}/{}/{relative}", self.index, self.prefix)
        }
    }
}

fn workspace_roots(workspace: &ActiveWorkspace) -> io::Result<Vec<ScopeRoot>> {
    let mut roots = Vec::new();
    for (index, current) in workspace.available_roots() {
        roots.push(bind_root(index, current, "")?);
    }
    Ok(roots)
}

fn folder_root(workspace: &ActiveWorkspace, folder: &str) -> io::Result<Vec<ScopeRoot>> {
    let (index, current, relative) = workspace.route(folder)?;
    Ok(vec![bind_root(index, current, relative)?])
}

fn bind_root(index: usize, current: &super::Workspace, prefix: &str) -> io::Result<ScopeRoot> {
    let root_dir = current.root.try_clone()?;
    let root_path = platform::real_path(&root_dir)?;
    let root_identity = identity(&platform::stat(&root_dir)?);
    let mut handle = root_dir.try_clone()?;
    if !prefix.is_empty() {
        for name in prefix.split('/') {
            handle = open(&descriptor(&handle).join(name), true)?;
        }
    }
    Ok(ScopeRoot {
        index,
        prefix: prefix.to_owned(),
        root_dir,
        root_path,
        root_identity,
        expected: platform::real_path(&handle)?,
        scope_identity: identity(&platform::stat(&handle)?),
    })
}

fn changed() -> io::Error {
    io::Error::other("The research scope changed. Prepare the context again.")
}

fn excluded_error(error: &io::Error) -> bool {
    error.to_string() == "That path is excluded."
}

fn supported_text(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    is_markdown(Path::new(name)) || name.ends_with(".txt")
}

fn editable_span(source: &str) -> Option<(usize, usize)> {
    if source.contains('\0') {
        return None;
    }
    let metadata_end = crate::markdown::front_matter_range(source)
        .map(|range| range.end)
        .unwrap_or(if source.starts_with('\u{feff}') { 3 } else { 0 });
    (metadata_end <= source.len()).then_some((metadata_end, source.len()))
}

fn stable_text(file: &File, metadata: &Stat, bytes: Vec<u8>) -> io::Result<String> {
    let after = platform::stat(file)?;
    if metadata.len() != after.len()
        || metadata.mtime() != after.mtime()
        || metadata.mtime_nsec() != after.mtime_nsec()
        || metadata.ctime() != after.ctime()
        || metadata.ctime_nsec() != after.ctime_nsec()
    {
        return Err(io::Error::other(
            "File changed while being read. Try again.",
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| io::Error::other("The file is not UTF-8."))?;
    if text.contains('\0') {
        return Err(io::Error::other("The file is not UTF-8 text."));
    }
    Ok(text)
}

fn trim_utf8(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn display_scope(workspace: &ActiveWorkspace, root: &ScopeRoot) -> String {
    let entries = workspace.root_entries();
    let label = entries
        .into_iter()
        .find(|entry| entry.name == format!("root-{}", root.index))
        .and_then(|entry| entry.label)
        .unwrap_or_else(|| format!("root-{}", root.index));
    if root.prefix.is_empty() {
        label
    } else {
        format!("{label}/{}", root.prefix)
    }
}

fn visible(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('\0')
        && name != "."
        && name != ".."
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::{ActiveWorkspace, SavedWorkspace};
    use std::time::Duration;

    #[test]
    fn a_second_search_follows_the_lead_and_skips_canaries() {
        let temp = crate::platform::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("offish-research-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let root = temp.join("pilot");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/alpha.md"), "The lead says SEE-BETA.\n").unwrap();
        fs::write(
            root.join("notes/beta.md"),
            "Beta confirms the pilot date.\n",
        )
        .unwrap();
        fs::write(root.join("notes/secret.md"), "PRIVATE-CANARY\n").unwrap();
        fs::write(root.join(".offishignore"), "notes/secret.md\n").unwrap();
        fs::write(root.join("outside.txt"), "OUTSIDE-CANARY\n").unwrap();
        crate::platform::test_symlink(&root.join("outside.txt"), &root.join("notes/link.md"));
        fs::write(temp.join("private.txt"), "PRIVATE-PATH\n").unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 7,
                roots: vec![root.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut grant = Grant::prepare(
            &workspace,
            &[temp.join("private.txt")],
            "workspace",
            None,
            false,
        )
        .unwrap();
        let first = grant.search("c1", "SEE-BETA", &stop, deadline).unwrap();
        assert!(first.contains("root-0/notes/alpha.md"));
        assert!(!first.contains("PRIVATE-CANARY"));
        assert!(!first.contains("OUTSIDE-CANARY"));
        let second = grant.search("c2", "pilot date", &stop, deadline).unwrap();
        assert!(second.contains("root-0/notes/beta.md"));
        let read = grant
            .read("c3", "root-0/notes/beta.md", 1, 1, &stop, deadline)
            .unwrap();
        assert!(read.contains("Beta confirms"));
        assert!(
            grant
                .read("c3", "root-0/notes/beta.md", 1, 1, &stop, deadline)
                .is_err()
        );
        assert!(
            grant
                .read("c4", "root-0/notes/link.md", 1, 1, &stop, deadline)
                .is_err()
        );
        assert!(
            grant
                .read("c5", "root-0/../outside.txt", 1, 1, &stop, deadline)
                .is_err()
        );
        stop.store(true, Ordering::Release);
        assert!(grant.search("c6", "pilot", &stop, deadline).is_err());
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn folder_scope_ignores_siblings_hidden_names_and_hard_links() {
        let temp = crate::platform::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("offish-research-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let root = temp.join("pilot");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/alpha.md"), "Folder lead SEE-BETA.\n").unwrap();
        fs::write(root.join("sibling.md"), "Sibling SEE-BETA.\n").unwrap();
        fs::write(root.join("notes/.hidden.md"), "HIDDEN-CANARY\n").unwrap();
        fs::write(temp.join("outside.txt"), "HARD-CANARY\n").unwrap();
        fs::hard_link(temp.join("outside.txt"), root.join("notes/hard.md")).unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 8,
                roots: vec![root.clone()],
                custom_name: Some("Pilot".into()),
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut grant =
            Grant::prepare(&workspace, &[], "folder", Some("root-0/notes"), true).unwrap();
        let summary = grant.summary("the offline test provider");
        assert!(summary.contains("notes"), "{summary}");
        assert!(summary.contains("offline test provider"), "{summary}");
        let found = grant.search("s1", "SEE-BETA", &stop, deadline).unwrap();
        assert!(found.contains("root-0/notes/alpha.md"));
        assert!(!found.contains("sibling.md"));
        assert!(!found.contains("HIDDEN-CANARY"));
        assert!(!found.contains("HARD-CANARY"));
        assert!(grant.search("s1", "SEE-BETA", &stop, deadline).is_err());
        assert!(
            grant
                .search("long", &"q".repeat(300), &stop, deadline)
                .is_err()
        );
        let captured = grant
            .read("s2", "root-0/notes/alpha.md", 1, 1, &stop, deadline)
            .unwrap();
        assert!(captured.contains("Folder lead"));
        assert_eq!(
            grant.capture.as_ref().unwrap().path,
            "root-0/notes/alpha.md"
        );
        let bytes = fs::read(root.join("notes/alpha.md")).unwrap();
        assert_eq!(grant.capture.as_ref().unwrap().text.as_bytes(), bytes);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn one_root_ancestor_ignore_moved_scope_and_utf8_budget() {
        let temp = crate::platform::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("offish-research-scope-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let first = temp.join("a");
        let second = temp.join("b");
        fs::create_dir_all(first.join("notes")).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(first.join(".offishignore"), "notes/hidden.md\n").unwrap();
        fs::write(first.join("notes/hidden.md"), "ANCESTOR-IGNORE-CANARY\n").unwrap();
        fs::write(first.join("notes/visible.md"), "Visible lead.\n").unwrap();
        fs::write(second.join("other.md"), "UNAPPROVED-ROOT-CANARY\n").unwrap();
        fs::write(
            first.join("notes/utf8.md"),
            format!("A{}", "é".repeat(4096)),
        )
        .unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 9,
                roots: vec![first.clone(), second],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut root_grant =
            Grant::prepare(&workspace, &[], "folder", Some("root-0"), false).unwrap();
        assert!(
            root_grant
                .read("r1", "root-1/other.md", 1, 1, &stop, deadline)
                .is_err()
        );
        let mut notes =
            Grant::prepare(&workspace, &[], "folder", Some("root-0/notes"), false).unwrap();
        assert!(
            notes
                .read("n1", "root-0/notes/hidden.md", 1, 1, &stop, deadline)
                .is_err()
        );
        let found = notes.search("n2", "Visible", &stop, deadline).unwrap();
        assert!(found.contains("root-0/notes/visible.md"));
        assert!(!found.contains("ANCESTOR-IGNORE-CANARY"));
        let listing = root_grant
            .search("list", "root-0/notes/", &stop, deadline)
            .unwrap();
        assert!(listing.contains("root-0/notes/visible.md"));
        assert!(!listing.contains("hidden.md"));
        assert!(!listing.contains("root-1"));
        assert_eq!(root_grant.disk, 0, "listing must not read file contents");
        assert!(
            root_grant
                .search("outside", "root-1/", &stop, deadline)
                .is_err()
        );
        let excerpt = notes
            .read("n3", "root-0/notes/utf8.md", 1, 1, &stop, deadline)
            .unwrap();
        assert!(excerpt.len() <= 8 * 1024);
        assert!(excerpt.is_char_boundary(excerpt.len()));
        fs::rename(first.join("notes"), first.join("moved")).unwrap();
        assert!(
            notes
                .read("n4", "root-0/notes/visible.md", 1, 1, &stop, deadline)
                .is_err()
        );
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn reply_budget_git_root_and_editable_capture_stay_bounded() {
        let temp = crate::platform::canonicalize(&std::env::temp_dir())
            .unwrap()
            .join(format!("offish-research-bounds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let root = temp.join("pilot");
        let git = root.join(".git");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(&git).unwrap();
        fs::write(git.join("config"), "GIT-INTERNAL-CANARY\n").unwrap();
        fs::write(
            root.join("notes/budget-a.md"),
            format!("BUDGET {}\n", "x".repeat(5000)),
        )
        .unwrap();
        fs::write(
            root.join("notes/budget-b.md"),
            format!("BUDGET {}\n", "y".repeat(5000)),
        )
        .unwrap();
        fs::write(root.join("notes/key.pem"), "UNSUPPORTED-TEXT-FILE-CANARY\n").unwrap();
        let body = format!("Body line\r\n{}", "More\r\n".repeat(50));
        fs::write(
            root.join("notes/front.md"),
            format!("\u{feff}---\r\nowner: metadata\r\n---\r\n{body}"),
        )
        .unwrap();
        let workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 11,
                roots: vec![root.clone()],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery"),
        );
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut budget =
            Grant::prepare(&workspace, &[], "folder", Some("root-0/notes"), false).unwrap();
        let reply = budget.search("budget", "BUDGET", &stop, deadline).unwrap();
        assert!(reply.len() <= 8 * 1024, "{}", reply.len());
        assert_eq!(budget.result_bytes, reply.len());
        assert!(reply.contains("budget-a.md") || reply.contains("[truncated]"));
        assert!(!reply.contains("UNSUPPORTED"));
        assert!(
            budget
                .read("pem", "root-0/notes/key.pem", 1, 1, &stop, deadline)
                .is_err()
        );
        let excerpt = budget
            .read("range", "root-0/notes/budget-a.md", 1, 41, &stop, deadline)
            .unwrap();
        assert!(excerpt.starts_with("root-0/notes/budget-a.md:1-1 "));
        assert_eq!(budget.sources.last().unwrap().end_line, 1);
        assert!(Grant::prepare(&workspace, &[root], "folder", Some("root-0"), false).is_err());
        let mut edit =
            Grant::prepare(&workspace, &[], "folder", Some("root-0/notes"), true).unwrap();
        let captured = edit
            .read("capture", "root-0/notes/front.md", 1, 80, &stop, deadline)
            .unwrap();
        let capture = edit.capture.unwrap();
        assert!(captured.contains("capture_id="));
        assert!(!capture.text.starts_with('\u{feff}'));
        assert!(!capture.text.contains("owner: metadata"));
        assert!(capture.text.starts_with("Body line\r\n"));
        assert!(capture.crlf);
        assert!(capture.from > 0);
        assert!(capture.text.lines().count() > 41);
        let git_workspace = ActiveWorkspace::open(
            SavedWorkspace {
                id: 12,
                roots: vec![git],
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: Vec::new(),
                active_document: None,
            },
            &temp.join("recovery-git"),
        );
        assert!(
            Grant::prepare(&git_workspace, &[], "workspace", None, false)
                .and_then(|mut grant| grant.read("git", "root-0/config", 1, 1, &stop, deadline))
                .is_err()
        );
        let _ = fs::remove_dir_all(&temp);
    }
}
