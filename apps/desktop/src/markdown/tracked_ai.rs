use super::{SourceEdit, bom_length, front_matter_range, trim_edit};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Paragraph,
    Heading(HeadingLevel),
}

fn prose_blocks(source: &str) -> Vec<(Range<usize>, Block)> {
    let base = front_matter_range(source).map_or(bom_length(source), |range| range.end);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut depth = 0;
    let mut blocks = Vec::new();
    for (event, span) in Parser::new_ext(&source[base..], options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    let block = match tag {
                        Tag::Paragraph => Some(Block::Paragraph),
                        Tag::Heading { level, .. } => Some(Block::Heading(level)),
                        _ => None,
                    };
                    if let Some(block) = block {
                        blocks.push((base + span.start..base + span.end, block));
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    blocks
}

fn block_at(
    source: &str,
    from: usize,
    text: &str,
    blocks: &[(Range<usize>, Block)],
) -> Option<Block> {
    let start = from + (text.len() - text.trim_start().len());
    let end = from + text.trim_end().len();
    if start >= end {
        let span = blocks
            .iter()
            .find(|(span, _)| span.start <= from && from < span.end);
        return span.map(|(_, kind)| *kind);
    }
    let (_, block) = blocks
        .iter()
        .find(|(span, _)| span.start <= start && end <= span.end)?;
    // Prefix markers and section delimiters must remain outside an inline revision.
    if matches!(block, Block::Heading(_)) && source[start..end].starts_with('#') {
        return None;
    }
    Some(*block)
}

/// Publish the accepted and proposed wording using the same paired source markers
/// as Markdown Track Changes. Structural proposals use the existing review format.
pub(crate) fn stage(
    before: &str,
    after: &str,
    edits: impl Iterator<Item = SourceEdit>,
    group: &str,
    date: &str,
) -> Option<String> {
    let old_blocks = prose_blocks(before);
    let new_blocks = prose_blocks(after);
    let mut tagged = String::new();
    let mut ids = Vec::new();
    let mut old_cursor = 0;
    let mut new_cursor = 0;
    for (index, edit) in edits.map(trim_edit).enumerate() {
        let after_from = new_cursor + (edit.from - old_cursor);
        let old_kind = block_at(before, edit.from, &edit.expected, &old_blocks);
        let new_kind = block_at(after, after_from, &edit.replacement, &new_blocks);
        let supported = match (edit.expected.is_empty(), edit.replacement.is_empty()) {
            (false, false) => old_kind.is_some() && old_kind == new_kind,
            (true, false) => {
                new_kind == Some(Block::Paragraph) || old_kind.is_some() && old_kind == new_kind
            }
            (false, true) => {
                old_kind == Some(Block::Paragraph) || new_kind.is_some() && old_kind == new_kind
            }
            (true, true) => false,
        };
        if !supported
            || edit.expected.contains("<!-- offish:")
            || edit.replacement.contains("<!-- offish:")
        {
            return None;
        }
        let id = format!("ai-{group}-{index}");
        let data = serde_json::json!({"author": "AI", "date": date, "id": id})
            .to_string()
            .replace("--", "\\u002d\\u002d")
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('|', "\\u007c");
        tagged.push_str(&before[old_cursor..edit.from]);
        if !edit.expected.is_empty() {
            tagged.push_str(&format!(
                "<!-- offish:deletion-start {data} -->{}<!-- offish:deletion-end -->",
                edit.expected
            ));
        }
        // A deletion needs a writable replacement too. This lets users retain
        // part of the original without accepting or rejecting first.
        tagged.push_str(&format!(
            "<!-- offish:insertion-start {data} -->{}<!-- offish:insertion-end -->",
            edit.replacement
        ));
        ids.push((id, !edit.expected.is_empty(), true));
        old_cursor = edit.to;
        new_cursor = after_from + edit.replacement.len();
    }
    tagged.push_str(&before[old_cursor..]);
    crate::export::review::valid_tracked_ai(&tagged, &ids).then_some(tagged)
}
