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
