//! Resolve chat references locally. No client-supplied quote or file path is trusted.
use crate::agent::{
    ActiveWorkspace, HistoryStore, InlineAttachment, Mode, Provider, Request, Snippet,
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
}

#[derive(Clone)]
pub(crate) struct Context {
    pub path: String,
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
    if (amend
        && (comments.len() != 1 || !request.inline.is_empty() || comments[0].finding_id == "all"))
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
            "Use Ask with up to eight review findings and selected passages only.",
        ));
    }
    let review = history.saved_review(provider, subject)?;
    let saved = review.reopen(workspace, private)?;
    if saved.historical {
        return Err(stale());
    }
    let summary = saved.summary;
    let entire = comments.iter().any(|c| c.finding_id == "all");
    if entire && comments.len() != 1 {
        return Err(io::Error::other(
            "Choose the entire report or individual findings.",
        ));
    }
    let mut items = Vec::new();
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
            use crate::agent::{ContextReader, Selection, SourceMap, checked_source};
            let [span] = item.evidence.as_slice() else {
                return Err(stale());
            };
            let (_, root, path) = workspace.route(&review.path)?;
            let (source, revision) = checked_source(
                &mut ContextReader::new(private),
                root,
                path,
                Some(&review.revision),
            )?;
            if item.ambiguous
                || span.revision != revision
                || source.get(span.start..span.end) != Some(item.finding.quote.as_str())
            {
                return Err(stale());
            }
            let range = SourceMap::new(&source)?.editor_range(span.start..span.end)?;
            request.selection = Some(Selection {
                path: review.path.clone(),
                base: Some(revision),
                from: Some(range.start),
                to: Some(range.end),
            });
        }
        items.push(serde_json::json!({"finding":item.finding,"comment":c.comment,"batches":item.batches,"ambiguous":item.ambiguous}));
    }
    let text=serde_json::json!({"scope":if entire{"entire report"}else{"selected findings"},"partial":summary.partial,"completed":summary.completed,"total":summary.total,"selected":items}).to_string();
    if text.len() > 32 * 1024 {
        return Err(io::Error::other(
            "Review context too large. Select fewer findings.",
        ));
    }
    request.research = None;
    let context = Context {
        path: review.path.clone(),
        revision: review.revision.clone(),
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
