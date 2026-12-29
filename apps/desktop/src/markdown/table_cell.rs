//! Authoritative spans for editing GFM table cells in Markdown Preview.

use super::{
    PROFILE_VERSION, SourceEdit, SourceEdits, SourceMap, bom_length, front_matter_range, invalid,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use std::{io, ops::Range};

const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
const CELL_BREAK: &str = "<br>";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableCellAddress {
    pub table_from: usize,
    pub table_to: usize,
    pub row: usize,
    pub column: usize,
}

#[derive(Serialize)]
pub struct TableCell {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

struct Cell {
    span: Range<usize>,
    breaks: Vec<Range<usize>>,
    missing: Option<MissingCell>,
}

struct MissingCell {
    preceding: usize,
    needs_separator: bool,
}

/// Return the cell's Markdown, with actual break tags decoded to line feeds.
pub fn inspect(source: &str, address: &TableCellAddress) -> io::Result<TableCell> {
    let (map, _, cell) = locate(source, address)?;
    let editor = map.editor_range(cell.span.clone())?;
    let mut text = String::new();
    let mut from = cell.span.start;
    for line_break in cell.breaks {
        text.push_str(&source[from..line_break.start]);
        text.push('\n');
        from = line_break.end;
    }
    text.push_str(&source[from..cell.span.end]);
    Ok(TableCell {
        from: editor.start,
        to: editor.end,
        text,
    })
}

/// Return a validated source splice, encoding textarea line breaks within the row.
pub fn edit(source: &str, address: &TableCellAddress, replacement: &str) -> io::Result<TableCell> {
    if replacement
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(invalid("Use Shift+Enter for line breaks inside a cell."));
    }
    let replacement = replacement.replace('\n', CELL_BREAK);
    if replacement.trim_matches([' ', '\t']) != replacement {
        return Err(invalid("Remove whitespace at the edges of the cell."));
    }
    let (map, table, cell) = locate(source, address)?;
    let offset = map.editor_range(cell.span.clone())?;
    let text = match cell.missing {
        Some(missing) if !replacement.is_empty() => {
            let separator = if missing.needs_separator { " |" } else { "" };
            format!(
                "{separator}{} {replacement} |",
                "  |".repeat(missing.preceding)
            )
        }
        _ => replacement.clone(),
    };
    let updated = SourceEdits {
        profile: PROFILE_VERSION,
        edits: vec![SourceEdit {
            from: cell.span.start,
            to: cell.span.end,
            expected: source[cell.span.clone()].into(),
            replacement: text.clone(),
        }],
    }
    .apply(source, MAX_SOURCE_BYTES)?;
    let updated_table = table.start..table.end - cell.span.len() + text.len();
    let updated_cell = parsed_cell(&updated, updated_table, address.row, address.column)
        .ok_or_else(|| invalid("The replacement changes the table structure."))?;
    if updated[updated_cell.span] != replacement {
        return Err(invalid(
            "The replacement changes the table structure. Escape a literal pipe with a backslash.",
        ));
    }
    Ok(TableCell {
        from: offset.start,
        to: offset.end,
        text,
    })
}

fn locate<'a>(
    source: &'a str,
    address: &TableCellAddress,
) -> io::Result<(SourceMap<'a>, Range<usize>, Cell)> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(invalid("Markdown exceeds the size limit."));
    }
    let map = SourceMap::new(source)?;
    let table = map.byte_range(address.table_from..address.table_to)?;
    let cell = parsed_cell(source, table.clone(), address.row, address.column)
        .ok_or_else(|| invalid("The Markdown table cell could not be located."))?;
    Ok((map, table, cell))
}

fn parsed_cell(source: &str, table: Range<usize>, row: usize, column: usize) -> Option<Cell> {
    let base = front_matter_range(source).map_or_else(|| bom_length(source), |range| range.end);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut events = Parser::new_ext(&source[base..], options)
        .into_offset_iter()
        .map(|(event, range)| (event, base + range.start..base + range.end));
    let (Event::Start(Tag::Table(alignments)), bounds) = events.find(|(event, range)| {
        range.start == table.start && matches!(event, Event::Start(Tag::Table(_)))
    })?
    else {
        return None;
    };
    if column >= alignments.len()
        || bounds.start + source[bounds].trim_end_matches(['\r', '\n']).len() != table.end
    {
        return None;
    }
    let (_, row_span) = events
        .by_ref()
        .take_while(|(event, _)| !matches!(event, Event::End(TagEnd::Table)))
        .filter(|(event, _)| matches!(event, Event::Start(Tag::TableHead | Tag::TableRow)))
        .nth(row)?;
    let end = row_span.start
        + source[row_span.clone()]
            .trim_end_matches(['\r', '\n', ' ', '\t'])
            .len();
    let mut physical = 0;
    let mut previous_end = row_span.start;
    for (event, span) in events.by_ref() {
        match event {
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => return None,
            // Pulldown places implicit trailing cells after the row's newline.
            Event::Start(Tag::TableCell) if span.start == row_span.end && span.is_empty() => {
                return Some(Cell {
                    span: end..end,
                    breaks: Vec::new(),
                    missing: Some(MissingCell {
                        preceding: column.checked_sub(physical)?,
                        needs_separator: previous_end >= end,
                    }),
                });
            }
            Event::Start(Tag::TableCell) if physical == column => {
                let contents = &source[span.clone()];
                let start = span.end - contents.trim_start_matches([' ', '\t']).len();
                let end = start + source[start..span.end].trim_end_matches([' ', '\t']).len();
                let breaks = events
                    .take_while(|(event, _)| !matches!(event, Event::End(TagEnd::TableCell)))
                    .filter_map(|(event, range)| {
                        (matches!(event, Event::InlineHtml(_))
                            && source[range.clone()] == *CELL_BREAK)
                            .then_some(range)
                    })
                    .collect();
                return Some(Cell {
                    span: start..end,
                    breaks,
                    missing: None,
                });
            }
            Event::Start(Tag::TableCell) => {
                physical += 1;
                previous_end = span.end;
            }
            _ => {}
        }
    }
    None
}
