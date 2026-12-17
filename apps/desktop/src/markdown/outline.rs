//! Read-only structure for one saved Markdown revision. All ranges are
//! half-open UTF-8 byte offsets in the original file, including any BOM.

use super::{SourceMap, front_matter_range, invalid};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{io, ops::Range};

#[derive(Debug, PartialEq, Eq)]
pub struct Outline<'a> {
    revision: &'a str,
    sections: Vec<Section>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    /// Absent for an introduction or a document without headings.
    pub heading: Option<Heading>,
    /// From this section to the next heading at any level. These disjoint
    /// spans cover the entire body, excluding the BOM and front matter.
    pub span: Range<usize>,
    /// Start of the nearest enclosing section, even across skipped levels.
    pub parent_start: Option<usize>,
    /// Top-level pipe tables in this section's own span.
    pub tables: Vec<Range<usize>>,
    subtree_end: usize,
}

impl Section {
    /// Include subordinate sections up to the next peer or ancestor.
    pub fn subtree(&self) -> Range<usize> {
        self.span.start..self.subtree_end
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    /// Plain label for navigation. Duplicate and empty labels are valid.
    pub title: String,
    /// Original heading markup, including a Setext underline when present.
    pub span: Range<usize>,
}

impl<'a> Outline<'a> {
    pub fn parse(source: &str, revision: &'a str) -> io::Result<Self> {
        let map = SourceMap::new(source)?;
        let base = front_matter_range(source).map_or(map.bom, |range| range.end);
        let body = &source[base..];
        let mut sections = Vec::new();
        if !body.is_empty() {
            sections.push(Section {
                heading: None,
                span: base..source.len(),
                parent_start: None,
                tables: Vec::new(),
                subtree_end: source.len(),
            });
        }
        let options =
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let mut ancestors: Vec<(u8, usize)> = Vec::new();
        let mut depth = 0;
        let mut events = Parser::new_ext(body, options).into_offset_iter();
        while let Some((event, range)) = events.next() {
            match event {
                // A section boundary must be a document-level block. Quoted
                // headings and list items remain part of the surrounding text.
                Event::Start(Tag::Heading { level, .. }) if depth == 0 => {
                    let heading = Heading {
                        level: level as u8,
                        title: heading_title(&mut events),
                        span: block_span(body, base, range),
                    };
                    let start = heading.span.start;
                    let previous = sections.last_mut().expect("nonempty body");
                    previous.span.end = start;
                    if previous.heading.is_none() {
                        previous.subtree_end = start;
                        if source[base..start].trim().is_empty() {
                            sections.pop();
                        }
                    }
                    // Close peers and their descendants. At most six headings
                    // can be open regardless of the number of sections.
                    while let Some(&(level, index)) = ancestors.last() {
                        if level < heading.level {
                            break;
                        }
                        sections[index].subtree_end = start;
                        ancestors.pop();
                    }
                    let parent_start = ancestors
                        .last()
                        .map(|&(_, index)| sections[index].span.start);
                    ancestors.push((heading.level, sections.len()));
                    let section_start = if sections.is_empty() { base } else { start };
                    sections.push(Section {
                        heading: Some(heading),
                        span: section_start..source.len(),
                        parent_start,
                        tables: Vec::new(),
                        subtree_end: source.len(),
                    });
                }
                Event::Start(tag) => {
                    if depth == 0 && matches!(tag, Tag::Table(_)) {
                        sections
                            .last_mut()
                            .expect("nonempty body")
                            .tables
                            .push(block_span(body, base, range));
                    }
                    depth += 1;
                }
                Event::End(_) => depth -= 1,
                _ => {}
            }
        }
        Ok(Self { revision, sections })
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The caller checks workspace access and supplies the current saved
    /// revision. A section position alone never identifies a later revision.
    pub fn section(&self, revision: &str, start: usize) -> io::Result<&Section> {
        if self.revision != revision {
            return Err(invalid("The document changed. Rebuild its outline."));
        }
        self.sections
            .binary_search_by_key(&start, |section| section.span.start)
            .map(|index| &self.sections[index])
            .map_err(|_| invalid("Unknown section in this outline."))
    }
}

// Use inline text and code, omitting formatting, link targets and HTML tags.
fn heading_title<'a>(events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>) -> String {
    let mut title = String::new();
    for (event, _) in events {
        match event {
            Event::End(TagEnd::Heading(_)) => break,
            Event::Text(text) | Event::Code(text) => title.push_str(&text),
            Event::SoftBreak | Event::HardBreak => title.push(' '),
            _ => {}
        }
    }
    title
}

// Include up to three spaces of Markdown indentation and omit the terminal
// newline. Leave all internal line endings and markup exactly as saved.
fn block_span(body: &str, base: usize, range: Range<usize>) -> Range<usize> {
    let line = body[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let block = body[line..range.end].trim_end_matches(['\r', '\n']);
    base + line..base + line + block.len()
}
