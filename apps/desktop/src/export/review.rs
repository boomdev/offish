//! The portable Markdown markers shared by document import and export.

use pulldown_cmark::{Event, Options, Parser};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap, ops::Range};

pub(crate) const TOC: &str = "<!-- offish:toc -->";
const PREFIX: &str = "<!-- offish:";
const SUFFIX: &str = " -->";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Toc,
    ReviewMeta,
    CommentStart,
    CommentEnd,
    InsertionStart,
    InsertionEnd,
    DeletionStart,
    DeletionEnd,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Data {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[derive(Serialize)]
struct Marker {
    kind: Kind,
    #[serde(flatten)]
    data: Data,
    active: bool,
}

fn parse(marker: &str) -> Option<Marker> {
    let body = marker.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if body.contains(['<', '>', '|']) || body.contains("--") || body.contains(['\n', '\r']) {
        return None;
    }
    let (name, payload) = body.split_once(' ').unwrap_or((body, ""));
    let kind = match name {
        "toc" => Kind::Toc,
        "review-meta" => Kind::ReviewMeta,
        "comment-start" => Kind::CommentStart,
        "comment-end" => Kind::CommentEnd,
        "insertion-start" => Kind::InsertionStart,
        "insertion-end" => Kind::InsertionEnd,
        "deletion-start" => Kind::DeletionStart,
        "deletion-end" => Kind::DeletionEnd,
        _ => return None,
    };
    let data: Data = if matches!(kind, Kind::Toc | Kind::InsertionEnd | Kind::DeletionEnd) {
        if !payload.is_empty() {
            return None;
        }
        Data::default()
    } else {
        serde_json::from_str(payload).ok()?
    };
    let valid = match kind {
        Kind::CommentStart => {
            data.id.as_ref().is_some_and(|id| !id.is_empty()) && data.text.is_some()
        }
        Kind::CommentEnd => {
            data.id.as_ref().is_some_and(|id| !id.is_empty())
                && data.author.is_none()
                && data.date.is_none()
                && data.text.is_none()
        }
        Kind::InsertionStart | Kind::DeletionStart => data.text.is_none(),
        Kind::ReviewMeta => {
            data.id.as_ref().is_some_and(|id| !id.is_empty()) && data.text.is_none()
        }
        _ => true,
    };
    valid.then_some(Marker {
        kind,
        data,
        active: kind == Kind::Toc,
    })
}

fn markers(markdown: &str) -> Vec<(Range<usize>, Marker)> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut markers = Vec::new();
    for (event, span) in Parser::new_ext(markdown, options).into_offset_iter() {
        if !matches!(event, Event::Html(_) | Event::InlineHtml(_)) {
            continue;
        }
        let mut start = span.start;
        while let Some(relative) = markdown[start..span.end].find(PREFIX) {
            start += relative;
            let Some(end) = markdown[start..span.end].find("-->") else {
                break;
            };
            let end = start + end + 3;
            if let Some(marker) = parse(&markdown[start..end]) {
                if !matches!(marker.kind, Kind::Toc | Kind::ReviewMeta)
                    || standalone(markdown, start..end)
                {
                    let mut from = start;
                    if marker.kind == Kind::ReviewMeta {
                        if markdown[..start].ends_with("\r\n\r\n") {
                            from -= 4;
                        } else if markdown[..start].ends_with("\n\n") {
                            from -= 2;
                        }
                    }
                    markers.push((from..end, marker));
                }
            }
            start = end;
        }
    }
    markers
}

pub(crate) fn has_tracked_ai(source: &str) -> bool {
    source.contains("\"id\":\"ai-")
        && markers(source).iter().any(|(_, marker)| {
            matches!(marker.kind, Kind::InsertionStart | Kind::DeletionStart)
                && marker.data.author.as_deref() == Some("AI")
                && marker
                    .data
                    .id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("ai-"))
        })
}

/// Verify that each generated pair is visible to the Markdown marker reader,
/// has both ends, and does not nest inside another review annotation.
pub(crate) fn valid_tracked_ai(source: &str, ids: &[(String, bool, bool)]) -> bool {
    let mut remaining: BTreeMap<_, _> = ids
        .iter()
        .map(|(id, deletion, insertion)| {
            (
                id.as_str(),
                u8::from(*deletion) | (u8::from(*insertion) << 1),
            )
        })
        .collect();
    let parsed = markers(source);
    let mut tokens = parsed.iter().map(|(_, marker)| marker);
    let mut open = [0usize; 3];
    while let Some(marker) = tokens.next() {
        let (index, start) = match marker.kind {
            Kind::DeletionStart => (0, true),
            Kind::InsertionStart => (1, true),
            Kind::CommentStart => (2, true),
            Kind::DeletionEnd => (0, false),
            Kind::InsertionEnd => (1, false),
            Kind::CommentEnd => (2, false),
            _ => continue,
        };
        if start
            && let Some(sides) = marker
                .data
                .id
                .as_deref()
                .and_then(|id| remaining.get_mut(id))
        {
            let end = if index == 0 {
                Kind::DeletionEnd
            } else {
                Kind::InsertionEnd
            };
            let side = 1 << index;
            if open != [0; 3]
                || *sides & side == 0
                || tokens.next().is_none_or(|marker| marker.kind != end)
            {
                return false;
            }
            *sides &= !side;
        } else if start {
            open[index] += 1;
        } else {
            open[index] = open[index].saturating_sub(1);
        }
    }
    remaining.values().all(|sides| *sides == 0)
}

fn standalone(markdown: &str, range: Range<usize>) -> bool {
    let (before, after) = (&markdown[..range.start], &markdown[range.end..]);
    before
        .rsplit('\n')
        .next()
        .is_some_and(|line| line.trim().is_empty())
        && after
            .split('\n')
            .next()
            .is_some_and(|line| line.trim().is_empty())
}

pub(crate) fn without_markers(markdown: &str) -> Cow<'_, str> {
    let markers = markers(markdown);
    if markers.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let mut clean = String::new();
    let mut previous = 0;
    for (range, _) in markers {
        clean.push_str(&markdown[previous..range.start]);
        previous = range.end;
    }
    clean.push_str(&markdown[previous..]);
    Cow::Owned(clean)
}

#[derive(Serialize)]
pub(super) struct Review {
    prefix: String,
    markers: Vec<Marker>,
    #[serde(skip)]
    pub toc: bool,
    #[serde(skip)]
    pub comments: bool,
    #[serde(skip)]
    pub revisions: bool,
    #[serde(skip)]
    pub unmatched: bool,
}

pub(super) fn stage(markdown: &str) -> (String, Review) {
    let parsed = markers(markdown);
    let mut prefix = if parsed.is_empty() {
        "ZXOFFISHEMPTYMARK".to_owned()
    } else {
        format!(
            "ZXOFFISH{}MARK",
            crate::converter::sha256(markdown.as_bytes())
        )
    };
    while markdown.contains(&prefix) {
        prefix.push('X');
    }
    let mut review = Review {
        prefix,
        markers: Vec::new(),
        toc: false,
        comments: false,
        revisions: false,
        unmatched: false,
    };
    let metadata: BTreeMap<_, _> = parsed
        .iter()
        .filter(|(_, marker)| marker.kind == Kind::ReviewMeta)
        .filter_map(|(_, marker)| {
            Some((
                marker.data.id.clone()?,
                (marker.data.author.clone(), marker.data.date.clone()),
            ))
        })
        .collect();
    let mut cooked = String::new();
    let mut previous = 0;
    let mut comments = BTreeMap::<String, (Vec<usize>, Vec<usize>)>::new();
    let mut revisions: Vec<usize> = Vec::new();
    let mut paired_revisions = Vec::<(usize, usize)>::new();
    for (range, mut marker) in parsed {
        cooked.push_str(&markdown[previous..range.start]);
        previous = range.end;
        if marker.kind == Kind::ReviewMeta {
            continue;
        }
        if let Some((author, date)) = marker.data.id.as_ref().and_then(|id| metadata.get(id)) {
            if matches!(
                marker.kind,
                Kind::CommentStart | Kind::InsertionStart | Kind::DeletionStart
            ) {
                marker.data.author = marker.data.author.or_else(|| author.clone());
                marker.data.date = marker.data.date.or_else(|| date.clone());
            }
        }
        let index = review.markers.len();
        if marker.kind == Kind::Toc {
            cooked.push_str("\n\n");
        }
        cooked.push_str(&format!("{}{index}Z", review.prefix));
        if marker.kind == Kind::Toc {
            cooked.push_str("\n\n");
        }
        match marker.kind {
            Kind::ReviewMeta => unreachable!("metadata has no export placeholder"),
            Kind::Toc => review.toc = true,
            Kind::CommentStart | Kind::CommentEnd => {
                let pair = comments.entry(marker.data.id.clone().unwrap()).or_default();
                if marker.kind == Kind::CommentStart {
                    pair.0.push(index);
                } else {
                    pair.1.push(index);
                }
            }
            Kind::InsertionStart | Kind::DeletionStart => revisions.push(index),
            Kind::InsertionEnd | Kind::DeletionEnd => {
                if let Some(start) = revisions.pop() {
                    let matches = matches!(
                        (review.markers[start].kind, marker.kind),
                        (Kind::InsertionStart, Kind::InsertionEnd)
                            | (Kind::DeletionStart, Kind::DeletionEnd)
                    );
                    if matches {
                        paired_revisions.push((start, index));
                    }
                }
            }
        }
        review.markers.push(marker);
    }
    cooked.push_str(&markdown[previous..]);
    paired_revisions.sort_unstable();
    let mut previous_end = None;
    for (position, &(start, end)) in paired_revisions.iter().enumerate() {
        let overlaps_previous = previous_end.is_some_and(|previous| start < previous);
        let overlaps_next = paired_revisions
            .get(position + 1)
            .is_some_and(|next| next.0 < end);
        if !overlaps_previous && !overlaps_next {
            review.markers[start].active = true;
            review.markers[end].active = true;
        }
        previous_end = Some(previous_end.map_or(end, |previous: usize| previous.max(end)));
    }
    for (number, (_, (starts, ends))) in comments.into_iter().enumerate() {
        if let ([start], [end]) = (starts.as_slice(), ends.as_slice()) {
            if start < end {
                for index in [*start, *end] {
                    review.markers[index].active = true;
                    review.markers[index].data.id = Some(number.to_string());
                }
                review.comments = true;
            }
        }
    }
    review.revisions = review.markers.iter().any(|marker| {
        marker.active && matches!(marker.kind, Kind::InsertionStart | Kind::DeletionStart)
    });
    review.unmatched = review.markers.iter().any(|marker| !marker.active);
    (cooked, review)
}

pub(crate) fn import_comments(markdown: &str) -> (bool, bool) {
    let (_, review) = stage(markdown);
    (
        review.comments,
        review.markers.iter().any(|marker| {
            !marker.active && matches!(marker.kind, Kind::CommentStart | Kind::CommentEnd)
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_only_review_comments_outside_code_and_pairs_across_paragraphs() {
        let markdown = "`<!-- offish:toc -->`\n\n<!-- offish:toc -->\n\n<!-- offish:comment-start {\"id\":\"A\",\"text\":\"a\\u007cb\"} -->First\n\nLast<!-- offish:comment-end {\"id\":\"A\"} --> paragraph.\n";
        let (staged, review) = stage(markdown);
        assert!(review.toc && review.comments && !review.revisions && !review.unmatched);
        assert_eq!(review.markers.len(), 3);
        assert!(staged.contains("`<!-- offish:toc -->`"));
        assert_eq!(
            without_markers(markdown),
            "`<!-- offish:toc -->`\n\n\n\nFirst\n\nLast paragraph.\n"
        );
    }

    #[test]
    fn resolves_footer_metadata_without_exporting_it_as_document_text() {
        let markdown = concat!(
            "Use <!-- offish:insertion-start {\"id\":\"i\"} -->new<!-- offish:insertion-end --> ",
            "<!-- offish:comment-start {\"id\":\"c\",\"text\":\"Check this\"} -->word",
            "<!-- offish:comment-end {\"id\":\"c\"} -->.",
            "\r\n\r\n<!-- offish:review-meta {\"id\":\"i\",\"author\":\"Editor\"} -->",
            "\r\n\r\n<!-- offish:review-meta {\"id\":\"c\",\"date\":\"2026-12-28T15:00:00Z\"} -->",
        );
        let (staged, review) = stage(markdown);
        assert!(review.comments && review.revisions && !review.unmatched);
        assert_eq!(review.markers.len(), 4);
        assert_eq!(review.markers[0].data.author.as_deref(), Some("Editor"));
        assert_eq!(
            review.markers[2].data.date.as_deref(),
            Some("2026-12-28T15:00:00Z")
        );
        assert!(!staged.contains("review-meta"));
        assert_eq!(without_markers(markdown), "Use new word.");
    }

    #[test]
    fn unmatched_opening_does_not_invalidate_a_later_revision_pair() {
        let markdown = "Text <!-- offish:deletion-start {} --> one <!-- offish:insertion-start {} --> two <!-- offish:insertion-end -->";
        let (_, review) = stage(markdown);
        assert!(review.revisions && review.unmatched);
        assert!(!review.markers[0].active);
        assert!(review.markers[1].active && review.markers[2].active);
    }
}
