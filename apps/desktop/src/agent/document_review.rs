//! Explicit review of a saved Markdown file. See ADR-0029.
use crate::markdown::outline::Outline;
use serde::{Deserialize, Serialize};
use std::io;

const CORE: usize = 16 * 1024;
const OVERLAP: usize = 512;
const LIMIT: usize = 128;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Span {
    pub context: usize,
    pub start: usize,
    pub end: usize,
}

pub fn partition(text: &str, revision: &str) -> io::Result<Vec<Span>> {
    let size =
        || io::Error::other("Review requires a nonempty document fitting 128 batches of 16 KiB.");
    if text.is_empty() || text.len() > LIMIT * CORE {
        return Err(size());
    }
    let outline = Outline::parse(text, revision)?;
    let boundary = |i: usize| {
        text.is_char_boundary(i) && !(i > 0 && text.as_bytes().get(i - 1..=i) == Some(b"\r\n"))
    };
    let mut spans = Vec::new();
    let mut start = 0;
    while start < text.len() {
        if spans.len() == LIMIT {
            return Err(size());
        }
        let mut end = (start + CORE).min(text.len());
        if end < text.len() {
            let sections = outline.sections();
            let i = sections.partition_point(|s| s.span.end <= end);
            if i > 0 {
                let split = sections[i - 1].span.end;
                if split >= start + CORE / 2
                    && text.len() - split <= (LIMIT - spans.len() - 1) * CORE
                {
                    end = split;
                }
            }
        }
        while !boundary(end) {
            end -= 1
        }
        let mut context = start.saturating_sub(OVERLAP);
        while !boundary(context) {
            context += 1
        }
        spans.push(Span {
            context,
            start,
            end,
        });
        start = end;
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_partition() {
        let text = format!(
            "---\r\ntitle: T\r\n---\r\n# Terms\r\n| A |\r\n|---|\r\n{}\r\n# Annex A\r\n{}",
            "| 😀 |\r\n".repeat(4500),
            "é".repeat(CORE)
        );
        let spans = partition(&text, "rev").unwrap();
        assert_eq!(spans, partition(&text, "rev").unwrap());
        let mut joined = String::new();
        for s in spans {
            assert_eq!(s.start, joined.len());
            assert!(s.start - s.context <= OVERLAP && s.end - s.start <= CORE);
            assert!(!text[s.context..].starts_with('\n'));
            joined.push_str(&text[s.start..s.end]);
        }
        assert_eq!(joined, text);
        assert!(partition("", "r").is_err());
        assert!(partition(&"a".repeat(CORE * LIMIT + 1), "r").is_err());
    }
}

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub quote: String,
    pub note: String,
    pub reference: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    batch: usize,
    findings: Vec<Finding>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Completed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Batch {
    pub span: Span,
    pub state: State,
    pub attempts: u8,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Review {
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Summary>,
    pub path: String,
    pub revision: String,
    pub provider: String,
    pub account: String,
    pub batches: Vec<Batch>,
}

impl Review {
    pub fn new(
        path: String,
        revision: String,
        provider: String,
        account: String,
        text: &str,
    ) -> io::Result<Self> {
        let batches = partition(text, &revision)?
            .into_iter()
            .map(|span| Batch {
                span,
                state: State::Pending,
                attempts: 0,
                findings: vec![],
            })
            .collect();
        use ring::rand::{SecureRandom, SystemRandom};
        let mut bytes = [0u8; 16];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("Cannot identify review."))?;
        Ok(Self {
            id: bytes.iter().map(|b| format!("{b:02x}")).collect(),
            snapshot: None,
            path,
            revision,
            provider,
            account,
            batches,
        })
    }

    pub fn next_batch(&self) -> Option<usize> {
        self.batches
            .iter()
            .position(|b| matches!(b.state, State::Pending | State::Failed) && b.attempts < 2)
    }

    /// Drive exactly one request. Persist the conservative failure state first
    /// so even a crash after sending consumes an attempt.
    pub fn step(
        &mut self,
        text: &str,
        stop: &AtomicBool,
        reserve: impl FnOnce(&Self) -> io::Result<()>,
        send: impl FnOnce(usize, &str, &str) -> io::Result<String>,
    ) -> io::Result<()> {
        let cancelled = || {
            if stop.load(Ordering::Acquire) {
                Err(io::Error::other("Review stopped."))
            } else {
                Ok(())
            }
        };
        cancelled()?;
        let i = self
            .next_batch()
            .ok_or_else(|| io::Error::other("No remaining review batches."))?;
        let batch = &mut self.batches[i];
        let s = &batch.span;
        let invalid =
            || io::Error::other("Invalid review batch or response. No coverage credited.");
        let context = text.get(s.context..s.start).ok_or_else(invalid)?;
        let core = text.get(s.start..s.end).ok_or_else(invalid)?;
        batch.attempts += 1;
        batch.state = if batch.attempts == 2 {
            State::Skipped
        } else {
            State::Failed
        };
        reserve(self)?;
        cancelled()?;
        let raw = send(i, context, core)?;
        cancelled()?;
        if raw.len() > 8192 {
            return Err(invalid());
        }
        let reply: Reply = serde_json::from_str(&raw).map_err(|_| invalid())?;
        if reply.batch != i
            || reply.findings.len() > 3
            || reply.findings.iter().any(|f| {
                f.quote.trim().is_empty()
                    || f.quote.len() > 256
                    || !core.contains(&f.quote)
                    || f.note.trim().is_empty()
                    || f.note.len() > 512
                    || f.reference
                        .as_ref()
                        .is_some_and(|r| r.trim().is_empty() || r.len() > 128)
            })
        {
            return Err(invalid());
        }
        let batch = &mut self.batches[i];
        batch.findings = reply.findings;
        batch.state = State::Completed;
        Ok(())
    }
}

#[cfg(test)]
mod runner_tests {
    use super::*;
    #[test]
    fn serial_review() {
        let text = "a".repeat(CORE * 2 + 10);
        let mut job =
            Review::new("x.md".into(), "r".into(), "codex".into(), "a".into(), &text).unwrap();
        let stop = AtomicBool::new(false);
        for bad in [
            "{}",
            r#"{"batch":0,"findings":[{"quote":"invented","note":"n"}]}"#,
        ] {
            assert!(
                job.step(
                    &text,
                    &stop,
                    |_| Ok(()),
                    |i, _, _| {
                        assert_eq!(i, 0);
                        Ok(bad.into())
                    }
                )
                .is_err()
            );
        }
        assert_eq!(job.batches[0].state, State::Skipped);
        assert!(
            job.step(
                &text,
                &stop,
                |_| Ok(()),
                |i, _, _| {
                    assert_eq!(i, 1);
                    stop.store(true, Ordering::Release);
                    Ok("{}".into())
                }
            )
            .is_err()
        );
        assert_eq!(job.batches[1].state, State::Failed);
        assert!(
            job.step(&text, &stop, |_| panic!(), |_, _, _| panic!())
                .is_err()
        );
        stop.store(false, Ordering::Release);
        for expected in [1, 2] {
            job.step(
                &text,
                &stop,
                |_| Ok(()),
                |i, before, core| {
                    assert_eq!(i, expected);
                    assert!(before.len() <= OVERLAP && core.len() <= CORE);
                    Ok(
                        serde_json::json!({"batch":i,"findings":[{"quote":"a","note":"n"}]})
                            .to_string(),
                    )
                },
            )
            .unwrap();
        }
        assert!(job.next_batch().is_none());
        assert_eq!(job.batches[1].findings.len(), 1);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Evidence {
    pub id: String,
    pub revision: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResultItem {
    #[serde(default)]
    pub status: FindingStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub amendments: Vec<Amendment>,
    pub id: String,
    pub evidence: Vec<Evidence>,
    pub ambiguous: bool,
    pub finding: Finding,
    pub batches: Vec<usize>,
    pub conflict: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Summary {
    pub review_id: String,
    pub completed: usize,
    pub total: usize,
    pub processed_bytes: usize,
    pub total_bytes: usize,
    pub omissions: Vec<(usize, State, Span)>,
    pub findings: Vec<ResultItem>,
    pub unresolved: Vec<String>,
    pub partial: bool,
    pub resumable: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    #[default]
    Open,
    Hidden,
    Dismissed,
    Resolved,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Amendment {
    pub operation: String,
    pub state: String,
    pub revision: String,
}

impl Review {
    pub fn summarize(&self, text: &str) -> io::Result<Summary> {
        use sha2::{Digest, Sha256};
        let digest = |data: Vec<u8>| {
            Sha256::digest(data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        use std::collections::BTreeSet;
        let review_id = if self.id.is_empty() {
            format!(
                "legacy-{}",
                digest(serde_json::to_vec(&(
                    &self.account,
                    &self.provider,
                    &self.path,
                    &self.revision
                ))?)
            )
        } else {
            self.id.clone()
        };
        let mut findings: Vec<ResultItem> = vec![];
        let mut references = BTreeSet::new();
        let mut omissions = vec![];
        let mut processed_bytes = 0;
        for (i, b) in self.batches.iter().enumerate() {
            if b.state != State::Completed {
                omissions.push((i, b.state.clone(), b.span.clone()));
                continue;
            }
            processed_bytes += b.span.end - b.span.start;
            for finding in &b.findings {
                if let Some(target) = &finding.reference {
                    references.insert(target.to_lowercase());
                }
                if let Some(item) = findings.iter_mut().find(|f| f.finding == *finding) {
                    if !item.batches.contains(&i) {
                        item.batches.push(i);
                    }
                    continue;
                }
                let mut conflict = false;
                for prior in &mut findings {
                    if prior.finding.quote == finding.quote && prior.finding.note != finding.note {
                        prior.conflict = true;
                        conflict = true;
                    }
                }
                let id = digest(serde_json::to_vec(&(&review_id, finding))?);
                let prior = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.findings.iter().find(|f| f.id == id));
                findings.push(ResultItem {
                    status: prior.map(|f| f.status).unwrap_or_default(),
                    amendments: prior.map(|f| f.amendments.clone()).unwrap_or_default(),
                    id,
                    evidence: vec![],
                    ambiguous: false,
                    finding: finding.clone(),
                    batches: vec![i],
                    conflict,
                });
            }
        }
        for item in &mut findings {
            for &i in &item.batches {
                let span = &self.batches[i].span;
                let core = text
                    .get(span.start..span.end)
                    .ok_or_else(|| io::Error::other("Review source changed."))?;
                let q = &item.finding.quote;
                // Comparing both directions catches overlapping occurrences too.
                if let Some(at) = core.find(q)
                    && !q.is_empty()
                    && core.rfind(q) == Some(at)
                {
                    let start = span.start + at;
                    item.evidence.push(Evidence {
                        id: format!("{}-{i}", item.id),
                        revision: self.revision.clone(),
                        start,
                        end: start + q.len(),
                    });
                } else {
                    item.ambiguous = true;
                }
            }
        }
        let annex = regex::Regex::new(
            r"(?i)\b(?:annex|appendix|schedule|exhibit)\s+(?:[a-z]|[0-9]+(?:\.[0-9]+)*)\b",
        )
        .unwrap();
        for hit in annex.find_iter(text) {
            references.insert(
                hit.as_str()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase(),
            );
            if references.len() > 32 {
                break;
            }
        }
        let mut unresolved = vec![];
        if references.len() > 32 {
            unresolved.push("Reference check limited to 32 targets.".into());
        }
        let outline = Outline::parse(text, &self.revision)?;
        for target in references.into_iter().take(32) {
            let mut matching = outline
                .sections()
                .iter()
                .filter(|s| crate::workspace::research::matches_reference(s, &target));
            let Some(section) = matching.next() else {
                unresolved.push(target);
                continue;
            };
            if matching.next().is_some()
                || omissions
                    .iter()
                    .any(|(_, _, s)| s.start < section.span.end && s.end > section.span.start)
            {
                unresolved.push(target);
            }
        }
        let total = self.batches.len();
        Ok(Summary {
            review_id,
            completed: total - omissions.len(),
            total,
            processed_bytes,
            total_bytes: text.len(),
            partial: !omissions.is_empty()
                || !unresolved.is_empty()
                || findings.iter().any(|f| f.conflict),
            omissions,
            findings,
            unresolved,
            resumable: self.next_batch().is_some(),
        })
    }
}

#[test]
fn synthesis_retains_disagreements_and_missing_annex() {
    let text = "# Clause 1\nSee Annex A.";
    let mut r = Review::new("x.md".into(), "r".into(), "codex".into(), "id".into(), text).unwrap();
    assert_eq!(r.summarize(text).unwrap().processed_bytes, 0);
    r.step(text,&AtomicBool::new(false),|_|Ok(()),|_,_,_|Ok(serde_json::json!({"batch":0,
        "findings":(["valid","valid","expired"].map(|note|serde_json::json!({"quote":"See Annex A.","note":note})))}).to_string())).unwrap();
    let result = r.summarize(text).unwrap();
    assert!(result.partial && result.omissions.is_empty());
    assert_eq!(result.processed_bytes, text.len());
    assert_eq!(result.unresolved, ["annex a"]);
    assert_eq!(result.findings.len(), 2);
    assert!(
        result
            .findings
            .iter()
            .all(|f| f.conflict && f.batches == [0])
    );
    let text = "# Clause 1\nSee Annex A.\n# Annex A\nDetails";
    let mut r = Review::new("x.md".into(), "r".into(), "codex".into(), "id".into(), text).unwrap();
    r.batches[0].state = State::Completed;
    assert!(!r.summarize(text).unwrap().partial);
}

pub mod transport;

#[test]
fn evidence_survives_restart_without_guessing() {
    let text = format!("😀aaa{}😀", "x".repeat(CORE - 7));
    let new = || {
        Review::new(
            "x.md".into(),
            "r".into(),
            "codex".into(),
            "account".into(),
            &text,
        )
        .unwrap()
    };
    let mut r = new();
    for (i, b) in r.batches.iter_mut().enumerate() {
        b.state = State::Completed;
        for q in if i == 0 {
            vec!["😀", "aa"]
        } else {
            vec!["😀"]
        } {
            b.findings.push(Finding {
                quote: q.into(),
                note: "Risk".into(),
                reference: None,
            });
        }
    }
    let s = r.summarize(&text).unwrap();
    assert_eq!(s.findings[0].evidence.len(), 2);
    assert_eq!(s.findings[0].evidence[1].start, CORE);
    assert!(s.findings[1].ambiguous && s.findings[1].evidence.is_empty());
    assert_ne!(s.review_id, new().id);
    let mut saved = serde_json::to_value(&r).unwrap();
    let restored: Review = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(s, restored.summarize(&text).unwrap());
    saved.as_object_mut().unwrap().remove("id");
    let legacy: Review = serde_json::from_value(saved).unwrap();
    assert!(
        legacy
            .summarize(&text)
            .unwrap()
            .review_id
            .starts_with("legacy-")
    );
}

pub(crate) mod discussion;
