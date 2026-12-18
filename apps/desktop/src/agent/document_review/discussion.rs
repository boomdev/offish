//! Resolve chat references locally. No client-supplied quote or file path is trusted.
use crate::agent::{
    ActiveWorkspace, HistoryStore, InlineAttachment, Mode, Provider, Request, Snippet,
};
use crate::agent::{
    Captured, ContextReader, PROFILE_VERSION, SourceEdit, SourceEdits, Staged, capture,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Comment {
    pub review_id: String,
    pub finding_id: String,
    pub comment: String,
    pub base: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Context {
    pub path: String,
    pub(in crate::agent) targets: Vec<(String, Captured)>,
    pub revision: String,
    provider: String,
    subject: String,
    digest: [u8; 32],
}
fn stale() -> io::Error {
    io::Error::other("The review or document changed. Reopen the saved review.")
}
impl Context {
    pub fn revalidate(&self, history: &HistoryStore) -> io::Result<()> {
        let r = history.saved_review(&self.provider, &self.subject)?;
        let digest: [u8; 32] = Sha256::digest(serde_json::to_vec(&r)?).into();
        if self.digest != digest {
            return Err(stale());
        }
        Ok(())
    }
}

pub(crate) fn prepare(
    request: &mut Request,
    account: Option<&str>,
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    history: &HistoryStore,
) -> io::Result<(Context, Snippet)> {
    let provider = match request.provider {
        Provider::Codex => "codex",
        Provider::Cursor => "cursor",
        _ => return Err(stale()),
    };
    let subject = account.ok_or_else(stale)?;
    let comments = std::mem::take(&mut request.review);
    let amend = request.mode == Mode::Edit;
    if comments.is_empty()
        || (amend && (comments.len() > 4 || !request.inline.is_empty()))
        || comments.len() > 8
        || request.selection.is_some()
        || request.pdf_correction.is_some()
        || request.folder.is_some()
        || !request.mentions.is_empty()
        || request
            .inline
            .iter()
            .any(|a| !matches!(a, InlineAttachment::Selection { .. }))
    {
        return Err(io::Error::other(
            "Discuss up to eight findings or amend up to four clauses without other attachments.",
        ));
    }
    let mut review = history.saved_review(provider, subject)?;
    let saved = review.reopen(workspace, private)?;
    let summary = saved.summary;
    let entire = comments.iter().any(|c| c.finding_id == "all");
    if entire && (amend || comments.len() != 1) {
        return Err(io::Error::other(
            "Choose the entire report or individual findings.",
        ));
    }
    let mut items = Vec::new();
    let mut targets: Vec<(String, Captured)> = Vec::new();
    for c in comments {
        if c.review_id != summary.review_id || c.comment.len() > 1024 {
            return Err(stale());
        }
        if entire {
            items.push(serde_json::json!({"comment":c.comment,"findings":summary.findings,"omissions":summary.omissions,"unresolved":summary.unresolved}));
            continue;
        }
        let item = summary
            .findings
            .iter()
            .find(|f| f.id == c.finding_id)
            .ok_or_else(stale)?;
        if amend {
            use crate::agent::{Selection, SourceMap, checked_source};
            let [span] = item.evidence.as_slice() else {
                return Err(stale());
            };
            let (_, root, path) = workspace.route(&review.path)?;
            let (source, revision) = checked_source(
                &mut ContextReader::new(private),
                root,
                path,
                Some(&saved.current_revision),
            )?;
            if item.ambiguous
                || span.revision != review.revision
                || c.base.as_ref() != Some(&revision)
            {
                return Err(stale());
            }
            let quote = item.finding.quote.as_str();
            let bytes = if saved.historical {
                let changed = || {
                    io::Error::other(
                        "The original clause changed or is ambiguous. Review the current document before editing.",
                    )
                };
                let start = source.find(quote).ok_or_else(changed)?;
                if source.rfind(quote) != Some(start) {
                    return Err(changed());
                }
                start..start + quote.len()
            } else {
                span.start..span.end
            };
            if source.get(bytes.clone()) != Some(quote) {
                return Err(stale());
            }
            let range = SourceMap::new(&source)?.editor_range(bytes)?;
            let selection = Selection {
                path: review.path.clone(),
                base: Some(revision),
                from: Some(range.start),
                to: Some(range.end),
            };
            let target = capture(
                workspace,
                &mut ContextReader::new(private),
                selection,
                Mode::Edit,
            )?;
            if targets
                .iter()
                .any(|(_, t)| t.from < target.to && target.from < t.to)
            {
                return Err(io::Error::other(
                    "Choose distinct, non-overlapping clauses.",
                ));
            }
            if targets.is_empty() {
                request.selection = Some(Selection {
                    path: target.path.clone(),
                    base: Some(target.base.clone()),
                    from: Some(range.start),
                    to: Some(range.end),
                });
            }
            targets.push((item.id.clone(), target));
        }
        items.push(serde_json::json!({"finding":item,"comment":c.comment}));
    }
    let text = serde_json::json!({
        "historical": saved.historical, "report_revision": review.revision,
        "current_revision": saved.current_revision,
        "scope": if entire { "entire report" } else { "selected findings" },
        "partial": summary.partial, "completed": summary.completed,
        "total": summary.total, "selected": items
    })
    .to_string();
    if text.len() > 32 * 1024 {
        return Err(io::Error::other(
            "Review context too large. Select fewer findings.",
        ));
    }
    // A pre-snapshot review can only be reopened at its original revision.
    // Materialize the verified IDs before a turn records pending hunks.
    if amend && review.snapshot.is_none() {
        let _lease = history.acquire_turn_lease()?;
        let previous = review.clone();
        review.snapshot = Some(summary);
        history.save_document_review(history.generation()?, Some(&previous), &review)?;
    }
    request.research = None;
    let context = Context {
        targets,
        path: review.path.clone(),
        revision: saved.current_revision,
        provider: provider.into(),
        subject: subject.into(),
        digest: Sha256::digest(serde_json::to_vec(&review)?).into(),
    };
    Ok((
        context,
        Snippet {
            path: "review.json".into(),
            label: Some("Saved review findings".into()),
            text,
        },
    ))
}

impl Context {
    // The adapter returns its normal bounded replacement field. For a group
    // only the replacement strings are model-controlled, never the ranges.
    pub fn stage(
        &self,
        id: &str,
        edit: SourceEdit,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<Staged> {
        let invalid = || {
            io::Error::other("Expected one replacement per selected clause. Try fewer amendments.")
        };
        let (_, first) = self.targets.first().ok_or_else(invalid)?;
        if edit.from != first.from || edit.to != first.to || edit.expected != first.text {
            return Err(invalid());
        }
        let replacements = if self.targets.len() == 1 {
            vec![edit.replacement]
        } else {
            serde_json::from_str::<Vec<String>>(&edit.replacement).map_err(|_| invalid())?
        };
        if replacements.len() != self.targets.len() {
            return Err(invalid());
        }
        let mut hunks = Vec::new();
        for ((key, target), replacement) in self.targets.iter().zip(replacements) {
            let mut change = SourceEdit {
                from: target.from,
                to: target.to,
                expected: target.text.clone(),
                replacement,
            };
            if target.crlf {
                change.replacement = change
                    .replacement
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n");
            }
            let (_, change) = target.validate_edit(change, workspace, private)?;
            hunks.push(crate::agent::Hunk {
                id: key.clone(),
                edit: change,
            });
        }
        hunks.sort_by_key(|h| h.edit.from);
        let source = first.current_source(workspace, private)?;
        SourceEdits {
            profile: PROFILE_VERSION,
            edits: hunks.iter().map(|h| h.edit.clone()).collect(),
        }
        .apply(&source, 16 * 1024 * 1024)?;
        let (_, _, relative) = workspace.route(&self.path)?;
        Ok(Staged::Edit {
            path: self.path.clone(),
            fixture_chat: None,
            proposal: crate::agent::Proposal {
                operation_id: id.into(),
                path: relative.into(),
                base_revision: self.revision.clone(),
                profile: PROFILE_VERSION,
                hunks,
                source_reference: None,
            },
        })
    }
}
