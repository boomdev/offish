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
        Kind::InsertionStart | Kind::DeletionStart => data.id.is_none() && data.text.is_none(),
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
                if marker.kind != Kind::Toc || standalone(markdown, start..end) {
                    markers.push((start..end, marker));
                }
            }
            start = end;
        }
    }
    markers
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
    let mut cooked = String::new();
    let mut previous = 0;
    let mut comments = BTreeMap::<String, (Vec<usize>, Vec<usize>)>::new();
    let mut revisions: Vec<usize> = Vec::new();
    let mut paired_revisions = Vec::<(usize, usize)>::new();
    for (range, marker) in parsed {
        let index = review.markers.len();
        cooked.push_str(&markdown[previous..range.start]);
        if marker.kind == Kind::Toc {
            cooked.push_str("\n\n");
        }
        cooked.push_str(&format!("{}{index}Z", review.prefix));
        if marker.kind == Kind::Toc {
            cooked.push_str("\n\n");
        }
        previous = range.end;
        match marker.kind {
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
    fn unmatched_opening_does_not_invalidate_a_later_revision_pair() {
        let markdown = "Text <!-- offish:deletion-start {} --> one <!-- offish:insertion-start {} --> two <!-- offish:insertion-end -->";
        let (_, review) = stage(markdown);
        assert!(review.revisions && review.unmatched);
        assert!(!review.markers[0].active);
        assert!(review.markers[1].active && review.markers[2].active);
    }
}
