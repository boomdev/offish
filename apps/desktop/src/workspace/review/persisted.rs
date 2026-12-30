//! Source records for pending single-document AI revisions.

use super::*;

const MARKDOWN_PREFIX: &str = "<!-- offish:ai-review ";
const SHEET_PREFIX: &str = "# offish:ai-review ";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    author: String,
    body_hash: String,
    date: String,
    chat_id: u32,
    proposal: Proposal,
}

#[derive(Serialize)]
pub struct PendingEdit {
    pub proposal: Proposal,
    pub body_bytes: usize,
    pub author: String,
    pub date: String,
    pub stale: bool,
}

#[derive(Serialize)]
pub struct Decision {
    pub disk: Document,
    pub checkpoint_id: Option<u64>,
    pub conflict: bool,
    #[serde(skip)]
    pub operation_id: String,
    #[serde(skip)]
    pub chat_id: u32,
}

fn framing(path: &str) -> (&'static str, &'static str) {
    if is_sheet(Path::new(path)) {
        (SHEET_PREFIX, "")
    } else {
        (MARKDOWN_PREFIX, " -->")
    }
}

fn split_record<'a>(path: &str, text: &'a str) -> io::Result<Option<(&'a str, Record)>> {
    let (prefix, suffix) = framing(path);
    let Some((head, line)) = text.rsplit_once('\n') else {
        return Ok(None);
    };
    let Some(payload) = line.strip_prefix(prefix) else {
        return Ok(None);
    };
    let payload = payload
        .strip_suffix(suffix)
        .ok_or_else(|| invalid("Malformed AI revision record."))?;
    let separator = if head.ends_with('\r') { "\r\n\r" } else { "\n" };
    let body = head
        .strip_suffix(separator)
        .ok_or_else(|| invalid("Malformed AI revision separator."))?;
    let record: Record = serde_json::from_str(payload).map_err(io::Error::other)?;
    if record.version != 1
        || record.author != "AI"
        || record.proposal.hunks.is_empty()
        || record.proposal.source_reference.is_some()
    {
        return Err(invalid("Unsupported AI revision record."));
    }
    Ok(Some((body, record)))
}

pub(super) fn document_body<'a>(path: &str, text: &'a str) -> io::Result<&'a str> {
    Ok(split_record(path, text)?.map_or(text, |(body, _)| body))
}

fn encode_record(path: &str, body: &str, record: &Record) -> io::Result<String> {
    let (prefix, suffix) = framing(path);
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let payload = serde_json::to_string(record)?
        .replace("--", "\\u002d\\u002d")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    Ok(format!("{body}{newline}{newline}{prefix}{payload}{suffix}"))
}

fn body_hash(body: &str) -> String {
    Sha256::digest(body.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Workspace {
    pub fn pending_ai_edit(&self, path: &str) -> io::Result<Option<PendingEdit>> {
        let disk = self.read(path)?;
        let Some(text) = disk.text else {
            return Ok(None);
        };
        let Some((body, record)) = split_record(path, &text)? else {
            return Ok(None);
        };
        let stale = body_hash(body) != record.body_hash;
        let mut proposal = record.proposal;
        proposal.path = path.into();
        proposal.base_revision = disk.revision;
        if !stale {
            let ids: Vec<_> = proposal.hunks.iter().map(|hunk| hunk.id.clone()).collect();
            proposal.select(body, &ids)?;
        }
        Ok(Some(PendingEdit {
            proposal,
            body_bytes: body.len(),
            author: record.author,
            date: record.date,
            stale,
        }))
    }

    pub fn stage_ai_edit(
        &self,
        path: &str,
        proposal: &Proposal,
        chat_id: u32,
        date: String,
    ) -> io::Result<Save> {
        self.stage_ai_review(path, proposal, chat_id, date, true)
    }

    pub(super) fn stage_ai_review(
        &self,
        path: &str,
        proposal: &Proposal,
        chat_id: u32,
        date: String,
        editable: bool,
    ) -> io::Result<Save> {
        if proposal.path != path
            || proposal.source_reference.is_some()
            || !(is_sheet(Path::new(path)) || is_markdown(Path::new(path)))
        {
            return Err(invalid(
                "The AI revision does not target an editable document.",
            ));
        }
        let disk = self.read(path)?;
        if disk.revision != proposal.base_revision {
            return Ok(Save::Conflict { disk });
        }
        let body = disk
            .text
            .ok_or_else(|| invalid("The document is unavailable."))?;
        if split_record(path, &body)?.is_some()
            || is_markdown(Path::new(path)) && crate::export::review::has_tracked_ai(&body)
        {
            return Err(invalid(
                "Resolve the pending AI revisions before adding another proposal.",
            ));
        }
        let ids: Vec<_> = proposal.hunks.iter().map(|hunk| hunk.id.clone()).collect();
        let (output, _) = proposal.select(&body, &ids)?;
        if is_sheet(Path::new(path)) {
            if ids.len() != 1 {
                return Err(invalid("Expected one spreadsheet batch."));
            }
            crate::sheet::validate_save(&body, &output)?;
        }
        let mut proposal = proposal.clone();
        if is_markdown(Path::new(path))
            && let [hunk] = proposal.hunks.as_slice()
        {
            let parts = crate::markdown::review_diff::split(&body, &output, &hunk.edit);
            if parts.len() > 1
                && proposal
                    .batch(parts.iter().cloned())
                    .apply(&body, LIMIT as usize)
                    .is_ok_and(|candidate| candidate == output)
            {
                proposal.hunks = parts
                    .into_iter()
                    .enumerate()
                    .map(|(index, edit)| Hunk {
                        id: format!("markdown-{}", index + 1),
                        edit,
                    })
                    .collect();
            }
        }
        if editable && is_markdown(Path::new(path)) {
            let group = body_hash(&format!(
                "{} {}",
                proposal.operation_id, proposal.base_revision
            ));
            if let Some(tracked) = crate::markdown::tracked_ai::stage(
                &body,
                &output,
                proposal.hunks.iter().map(|hunk| hunk.edit.clone()),
                &group,
                &date,
            ) {
                return self.save(path, &proposal.base_revision, &tracked);
            }
        }
        let record = Record {
            version: 1,
            author: "AI".into(),
            body_hash: body_hash(&body),
            date,
            chat_id,
            proposal,
        };
        self.save(
            path,
            &record.proposal.base_revision,
            &encode_record(path, &body, &record)?,
        )
    }

    pub fn decide_ai_edit(
        &self,
        path: &str,
        base: &str,
        selected: &[String],
        accept: bool,
        dependencies: Option<&[crate::sheet::LinkStamp]>,
    ) -> io::Result<Decision> {
        let disk = self.read(path)?;
        if disk.revision != base {
            return Ok(Decision {
                disk,
                checkpoint_id: None,
                conflict: true,
                operation_id: String::new(),
                chat_id: 0,
            });
        }
        let text = disk
            .text
            .as_deref()
            .ok_or_else(|| invalid("The document is unavailable."))?;
        let (body, mut record) =
            split_record(path, text)?.ok_or_else(|| invalid("No AI revisions are pending."))?;
        record.proposal.path = path.into();
        record.proposal.base_revision = base.into();
        if selected.is_empty()
            || selected.iter().collect::<BTreeSet<_>>().len() != selected.len()
            || selected
                .iter()
                .any(|id| !record.proposal.hunks.iter().any(|hunk| &hunk.id == id))
        {
            return Err(invalid("Choose distinct pending AI revisions."));
        }
        if accept && body_hash(body) != record.body_hash {
            return Err(invalid(
                "The document changed outside this review. Reject the pending revisions first.",
            ));
        }
        let proposal = record.proposal.clone();
        let (updated, remaining) = if accept {
            proposal.select(body, selected)?
        } else {
            (
                body.to_owned(),
                proposal
                    .hunks
                    .iter()
                    .filter(|hunk| !selected.contains(&hunk.id))
                    .cloned()
                    .collect(),
            )
        };
        record.proposal.hunks = remaining;
        if accept {
            record.body_hash = body_hash(&updated);
        }
        let output = if record.proposal.hunks.is_empty() {
            updated
        } else {
            encode_record(path, &updated, &record)?
        };
        let decision = |disk, checkpoint_id, conflict| Decision {
            disk,
            checkpoint_id,
            conflict,
            operation_id: proposal.operation_id.clone(),
            chat_id: record.chat_id,
        };
        if accept {
            match self.accept_candidate(
                &proposal,
                selected,
                dependencies,
                |_| Ok((output.clone(), Vec::new())),
                |_| Ok(()),
            )? {
                Acceptance::Conflict { disk } => Ok(decision(disk, None, true)),
                Acceptance::Accepted {
                    revision,
                    checkpoint_id,
                    ..
                } => Ok(decision(
                    Document {
                        text: Some(output),
                        revision,
                        reason: None,
                    },
                    Some(checkpoint_id),
                    false,
                )),
            }
        } else {
            match self.save(path, base, &output)? {
                Save::Conflict { disk } => Ok(decision(disk, None, true)),
                Save::Saved { revision } => Ok(decision(
                    Document {
                        text: Some(output),
                        revision,
                        reason: None,
                    },
                    None,
                    false,
                )),
            }
        }
    }
}
