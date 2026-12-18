//! Provider-neutral, allowlisted context. The preview is the serialized payload.
use super::{
    Message, Outcome, PROMPT_BYTES,
    document_review::{FindingStatus, transport::Saved},
};
use serde::Serialize;
use std::{io, sync::LazyLock};

const LIMIT: usize = 12 * 1024;

fn safe(text: &str) -> bool {
    static SENSITIVE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?ix)(?:bearer\s+|basic\s+[a-z0-9+/]{12}|-----BEGIN|(?:password|passwd|secret|authorization|cookie|(?:api|private|access)[-_\s]?key|token)[^\w\n]{0,5}[:=]|(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-|AKIA|eyJ)[a-z0-9_./+-]{6,}|[a-z0-9_+/-]{40,}|://[^/\s]+@|<\s*/?(?:think|analysis|tool)|tool[_\s-]?(?:call|result|output)|jsonrpc)"
    ).unwrap()
    });
    !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        && !SENSITIVE.is_match(text)
}

#[derive(Serialize, Default)]
struct Omitted {
    objective: bool,
    decisions: usize,
    findings: usize,
    sources: usize,
}

#[derive(Serialize)]
struct Decision {
    state: String,
    about: String,
}

#[derive(Serialize, Clone, PartialEq, Eq)]
pub(super) struct Reference {
    pub path: String,
    pub start: usize,
    pub end: usize,
    #[serde(skip)]
    pub revision: String,
}

#[derive(Serialize)]
pub(super) struct Record {
    version: u8,
    objective: Option<String>,
    review_partial: Option<bool>,
    question: String,
    decisions: Vec<Decision>,
    open_findings: Vec<String>,
    sources: Vec<Reference>,
    omitted: Omitted,
}

impl Record {
    pub fn new(question: &str, messages: &[Message]) -> io::Result<Self> {
        if question.len() > PROMPT_BYTES || !safe(question.trim()) {
            return Err(io::Error::other(
                "Enter a question of up to 2 KiB without credentials or tool logs.",
            ));
        }
        let first = messages
            .iter()
            .find(|m| matches!(m.outcome, Outcome::Complete));
        let objective = first
            .map(|m| m.prompt.trim())
            .filter(|p| p.len() <= PROMPT_BYTES && safe(p))
            .map(str::to_owned);
        let mut record = Self {
            version: 1,
            review_partial: None,
            question: question.into(),
            omitted: Omitted {
                objective: first.is_some() && objective.is_none(),
                ..Default::default()
            },
            objective,
            decisions: vec![],
            open_findings: vec![],
            sources: vec![],
        };
        if !record.fits() {
            record.omitted.objective =
                record.objective.take().is_some() || record.omitted.objective;
            if !record.fits() {
                return Err(io::Error::other(
                    "Shorten the question before switching providers.",
                ));
            }
        }
        Ok(record)
    }

    // Reserve room for growth of the counters, including when a field is dropped.
    fn fits(&self) -> bool {
        serde_json::to_vec_pretty(self).is_ok_and(|bytes| bytes.len() <= LIMIT - 96)
    }

    pub fn decision(&mut self, state: &str, about: &str) {
        self.omitted.decisions += 1;
        if !matches!(state, "accepted" | "rejected" | "pending" | "conflict")
            || about.len() > PROMPT_BYTES
            || !safe(about)
        {
            return;
        }
        self.decisions.push(Decision {
            state: state.into(),
            about: about.into(),
        });
        if self.fits() {
            self.omitted.decisions -= 1;
        } else {
            self.decisions.pop();
        }
    }

    pub fn review(&mut self, report: &Saved) {
        let summary = &report.summary;
        self.review_partial = Some(summary.partial);
        let mut references = Vec::new();
        for item in &summary.findings {
            if item.status == FindingStatus::Hidden {
                self.omitted.decisions += item.amendments.len();
                continue;
            }
            for change in item.amendments.iter().rev() {
                self.decision(&change.state, &item.finding.note);
            }
        }
        for item in &summary.findings {
            self.omitted.findings += 1;
            let locations = if report.historical {
                report
                    .locations
                    .get(&item.id)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            } else {
                item.evidence.as_slice()
            };
            let [span] = locations else {
                continue;
            };
            if item.status != FindingStatus::Open
                || item.ambiguous
                || span.revision != report.current_revision
                || !safe(&item.finding.note)
                || item.amendments.iter().any(|a| a.state == "accepted")
            {
                continue;
            }
            self.open_findings.push(item.finding.note.clone());
            if !self.fits() {
                self.open_findings.pop();
                continue;
            }
            self.omitted.findings -= 1;
            references.push(Reference {
                path: report.path.clone(),
                start: span.start,
                end: span.end,
                revision: span.revision.clone(),
            });
        }
        for r in references {
            self.reference(r);
        }
    }

    pub fn reference(&mut self, r: Reference) {
        if self.sources.contains(&r) {
            return;
        }
        self.omitted.sources += 1;
        if !safe(&r.path) || r.path.len() > 512 || r.start >= r.end || r.revision.is_empty() {
            return;
        }
        self.sources.push(r);
        if self.fits() {
            self.omitted.sources -= 1;
        } else {
            self.sources.pop();
        }
    }

    pub fn finish(self) -> io::Result<(String, Vec<Reference>)> {
        let text = serde_json::to_string_pretty(&self)?;
        if text.len() > LIMIT {
            return Err(io::Error::other("Context exceeds the transfer limit."));
        }
        Ok((text, self.sources))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Provider;
    fn message(prompt: &str) -> Message {
        Message {
            provider: Provider::Codex,
            id: "native_handle".into(),
            prompt: prompt.into(),
            answer: "private answer and raw tool output".into(),
            references: 1,
            shareable: false,
            outcome: Outcome::Complete,
            sources: vec![],
        }
    }
    #[test]
    fn portable_record_excludes_private_data() {
        for secret in [
            "Authorization: Bearer abc",
            "token=secret",
            "sk-123456abcdef",
            "<think>private",
            "tool_result: blob",
            "https://u:pass@example.org",
            "-----BEGIN PRIVATE KEY-----",
        ] {
            assert!(Record::new(secret, &[]).is_err());
            let mut r = Record::new("Continue?", &[message(secret)]).unwrap();
            r.decision("accepted", secret);
            let (json, _) = r.finish().unwrap();
            assert!(
                !json.contains(secret)
                    && !json.contains("private answer")
                    && !json.contains("native_handle")
            );
        }
    }
    #[test]
    fn portable_record_preserves_priority_and_unicode() {
        let mut r = Record::new("Next?", &[message("Review as supplier 🌍")]).unwrap();
        r.decision("accepted", "Notice period");
        for i in 0..300 {
            r.reference(Reference {
                path: format!("root-0/contract-{i}.md"),
                start: 1,
                end: 8,
                revision: "private_revision".into(),
            });
        }
        let (json, refs) = r.finish().unwrap();
        assert!(json.len() <= LIMIT && !json.contains("private_revision") && !refs.is_empty());
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["objective"], "Review as supplier 🌍");
        assert_eq!(v["question"], "Next?");
        assert_eq!(v["decisions"][0]["state"], "accepted");
        assert!(v["omitted"]["sources"].as_u64().unwrap() > 0);
        assert!(Record::new(&"🌍".repeat(513), &[]).is_err());
    }
}
