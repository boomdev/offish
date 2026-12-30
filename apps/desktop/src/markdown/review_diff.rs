use super::{SourceEdit, bom_length, front_matter_range, trim_edit};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

const MAX_COMPARISONS: usize = 1_000_000;
// The review history records at most 32 hunk IDs per decision.
const MAX_PARTS: usize = 32;

struct Block<'a> {
    span: Range<usize>,
    heading: Option<Heading<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Heading<'a> {
    level: HeadingLevel,
    source: &'a str,
}

type IndexedHeading<'a> = (usize, Heading<'a>);

fn blocks(source: &str, window: Range<usize>) -> Vec<Block<'_>> {
    let base = front_matter_range(source).map_or(bom_length(source), |range| range.end);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut result = Vec::new();
    let mut depth = 0;
    for (event, span) in Parser::new_ext(&source[base..], options).into_offset_iter() {
        let level = match event {
            Event::Start(Tag::Heading { level, .. }) => Some(level),
            _ => None,
        };
        let top_level = match event {
            Event::Start(_) => {
                depth += 1;
                depth == 1
            }
            Event::End(_) => {
                depth -= 1;
                false
            }
            Event::Rule => depth == 0,
            _ => false,
        };
        if !top_level {
            continue;
        }
        let span = base + span.start..base + span.end;
        let clipped = span.start.max(window.start)..span.end.min(window.end);
        if clipped.start < clipped.end && (level.is_some() || clipped == span) {
            result.push(Block {
                span: clipped,
                heading: level.map(|level| Heading {
                    level,
                    source: &source[span],
                }),
            });
        }
    }
    result
}

/// Match exact blocks in order. Prefer unchanged headings over any number of
/// unchanged non-heading blocks so that repeated prose cannot pull a section boundary across a heading.
fn anchors<'a>(
    before: &'a str,
    after: &'a str,
    old: &[Block<'_>],
    new: &[Block<'_>],
) -> Vec<(usize, usize)> {
    let width = new.len() + 1;
    let cells = (old.len() + 1).saturating_mul(width);
    if cells > MAX_COMPARISONS {
        return Vec::new();
    }
    let mut ids = HashMap::new();
    let mut intern = |source: &'a str, blocks: &[Block<'_>]| {
        blocks
            .iter()
            .map(|block| {
                let count = ids.len();
                *ids.entry((
                    block.heading.map(|heading| heading.level),
                    &source[block.span.clone()],
                ))
                .or_insert(count)
            })
            .collect::<Vec<_>>()
    };
    let old_ids = intern(before, old);
    let new_ids = intern(after, new);
    let weight = |i: usize| {
        if old[i].heading.is_some() {
            new.len() as u32 + 1
        } else {
            1
        }
    };
    let mut scores = vec![0; cells];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            let index = i * width + j;
            let skip = scores[index + width].max(scores[index + 1]);
            let matched = if old_ids[i] == new_ids[j] {
                scores[index + width + 1] + weight(i)
            } else {
                0
            };
            scores[index] = skip.max(matched);
        }
    }
    let mut result = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        let index = i * width + j;
        if old_ids[i] == new_ids[j] && scores[index] == scores[index + width + 1] + weight(i) {
            result.push((i, j));
            i += 1;
            j += 1;
        } else if scores[index + width] >= scores[index + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    result
}

fn unique_title_words(headings: &[IndexedHeading<'_>]) -> HashMap<String, Option<usize>> {
    let mut words = HashMap::new();
    for (index, (_, heading)) in headings.iter().enumerate() {
        for word in heading
            .source
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
        {
            words
                .entry(word.to_lowercase())
                .and_modify(|owner| {
                    if *owner != Some(index) {
                        *owner = None;
                    }
                })
                .or_insert(Some(index));
        }
    }
    words
}

fn review_boundaries(
    old: &[Block<'_>],
    new: &[Block<'_>],
    exact: Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let old_titles: HashSet<_> = old.iter().filter_map(|block| block.heading).collect();
    let new_titles: HashSet<_> = new.iter().filter_map(|block| block.heading).collect();
    let mut result = Vec::new();
    let (mut left, mut right) = (0, 0);
    for (i, j) in exact.into_iter().chain([(old.len(), new.len())]) {
        let old_gap: Vec<_> = (left..i)
            .filter_map(|index| old[index].heading.map(|heading| (index, heading)))
            .collect();
        let new_gap: Vec<_> = (right..j)
            .filter_map(|index| new[index].heading.map(|heading| (index, heading)))
            .collect();
        let same_structure = old_gap.len() == new_gap.len()
            && old_gap
                .iter()
                .zip(&new_gap)
                .all(|((_, old), (_, new))| old.level == new.level);
        // An exact title elsewhere is evidence of a move, rather than a rename in place.
        let moved = old_gap
            .iter()
            .any(|(_, heading)| new_titles.contains(heading))
            || new_gap
                .iter()
                .any(|(_, heading)| old_titles.contains(heading));
        if same_structure && !moved && unambiguous(&old_gap, &new_gap) {
            result.extend(
                old_gap
                    .iter()
                    .zip(&new_gap)
                    .map(|((i, _), (j, _))| (*i, *j)),
            );
        }
        if i < old.len() {
            result.push((i, j));
        }
        (left, right) = (i + 1, j + 1);
    }
    result
}

fn unambiguous(old: &[IndexedHeading<'_>], new: &[IndexedHeading<'_>]) -> bool {
    if old.len() <= 1 {
        return true;
    }
    // For several renames in the same gap, require identifying words for the
    // ordered pairs, allowing one remaining pair to be inferred by elimination.
    let new_words = unique_title_words(new);
    let mut supported = HashSet::new();
    for (word, index) in unique_title_words(old) {
        if let (Some(i), Some(Some(j))) = (index, new_words.get(&word)) {
            if i != *j {
                return false;
            }
            supported.insert(i);
        }
    }
    supported.len() + 1 >= old.len()
}

/// Produce independently selectable splices inside an already validated edit.
pub(crate) fn split(before: &str, after: &str, edit: &SourceEdit) -> Vec<SourceEdit> {
    if !edit.expected.contains('\n') || !edit.replacement.contains('\n') {
        return Vec::new();
    }
    let after_end = edit.from + edit.replacement.len();
    let mut old = blocks(before, edit.from..edit.to);
    let mut new = blocks(after, edit.from..after_end);
    if (old.len() + 1).saturating_mul(new.len() + 1) > MAX_COMPARISONS {
        // Keep section boundaries even when the full block comparison is too large.
        old.retain(|block| block.heading.is_some());
        new.retain(|block| block.heading.is_some());
    }
    let mut edits = Vec::new();
    let (mut from, mut replacement_from) = (edit.from, edit.from);
    let add_gap = |from, to, replacement_from, replacement_to| {
        let expected = &before[from..to];
        let replacement = &after[replacement_from..replacement_to];
        (expected != replacement).then(|| {
            trim_edit(SourceEdit {
                from,
                to,
                expected: expected.into(),
                replacement: replacement.into(),
            })
        })
    };
    let exact = anchors(before, after, &old, &new);
    'pairs: for (i, j) in review_boundaries(&old, &new, exact) {
        let (left, right) = (&old[i].span, &new[j].span);
        for (to, replacement_to) in [(left.start, right.start), (left.end, right.end)] {
            edits.extend(add_gap(from, to, replacement_from, replacement_to));
            from = to;
            replacement_from = replacement_to;
            if edits.len() == MAX_PARTS - 1 {
                break 'pairs;
            }
        }
    }
    edits.extend(add_gap(from, edit.to, replacement_from, after_end));
    edits
}

#[test]
fn ambiguous_or_reordered_heading_renames_do_not_split_the_rewrite() {
    let before =
        "## File Formats\n\nOriginal first section.\n\n## Ask Mode\n\nOriginal second section.\n";
    for after in [
        "## Ask without editing\n\nDifferent second section.\n\n## Text file formats\n\nDifferent first section.\n",
        "## Orchard\n\nNew trees.\n\n## Kitchen\n\nNew recipes.\n",
    ] {
        let edit = trim_edit(SourceEdit {
            from: 0,
            to: before.len(),
            expected: before.into(),
            replacement: after.into(),
        });
        assert_eq!(split(before, after, &edit), vec![edit]);
    }
}
