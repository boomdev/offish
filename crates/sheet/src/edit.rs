use crate::draft::{edit_matches, encode_edit};
use crate::error::{Error, Result};
use crate::token::{is_json_number, parse_key};
use crate::{Address, CellEdit, CellKind, DataValue, Draft};

pub fn is_future_version(source: &str) -> bool {
    source.lines().any(|line| {
        let Ok((key, end)) = parse_key(line, 1) else {
            return false;
        };
        key == "version"
            && line[end..]
                .trim_start()
                .strip_prefix(':')
                .is_some_and(|s| s.trim().parse::<f64>().is_ok_and(|v| v != 1.0))
    })
}

/// The formula bar uses an apostrophe to disambiguate text from typed input.
pub fn grid_input(value: &str) -> Option<CellEdit> {
    if value.is_empty() {
        return None;
    }
    if let Some(text) = value.strip_prefix('\'') {
        return Some(CellEdit::Data(DataValue::Text(text.into())));
    }
    if value.starts_with('=') {
        return Some(CellEdit::Formula(value.into()));
    }
    if is_json_number(value)
        && let Ok(n) = value.parse()
    {
        return Some(CellEdit::Data(DataValue::Number(n)));
    }
    Some(CellEdit::Data(DataValue::Text(value.into())))
}

impl CellKind {
    pub fn input(&self) -> String {
        match self {
            Self::Data(DataValue::Text(s))
                if s.is_empty() || s.starts_with(['=', '\'']) || is_json_number(s) =>
            {
                format!("'{s}")
            }
            Self::Data(DataValue::Text(s)) | Self::Formula(s) => s.clone(),
            Self::Data(DataValue::Number(n)) => n.to_string(),
        }
    }
}

// Read top-level headers from already validated source. Keep byte positions
// rather than splitting on commas or re-encoding a document.
fn section(source: &str, key: &str) -> Option<(usize, usize, usize)> {
    let mut offset = 0;
    let mut header = None;
    for line in source.split_inclusive('\n') {
        if !line.starts_with([' ', '#']) && !line.trim().is_empty() {
            if let Some((start, body)) = header {
                return Some((start, body, offset));
            }
            if parse_key(line, 1).is_ok_and(|(k, _)| k == key) {
                header = Some((offset, offset + line.len()));
            }
        }
        offset += line.len();
    }
    header.map(|(start, body)| (start, body, source.len()))
}

fn insert(source: &mut String, offset: usize, lines: &str, nl: &str) {
    if offset == source.len() && !source.ends_with('\n') {
        source.push_str(nl);
        source.push_str(lines);
    } else {
        source.insert_str(offset, &format!("{lines}{nl}"));
    }
}

impl Draft {
    /// Build and verify a single immutable candidate. No disk or draft writes.
    pub fn edited(&self, address: &str, edit: Option<CellEdit>) -> Result<Self> {
        let addr = Address::parse(address)?;
        let before = self.sheet();
        if let Some(range) = before
            .merges
            .iter()
            .find(|r| r.contains(addr) && r.start != addr)
        {
            return Err(Error::address(
                address,
                format!("Edit {} or remove the merge first", range.start),
            ));
        }
        let old = before.cells.get(&addr);
        if old.is_none() && edit.is_none()
            || old
                .zip(edit.as_ref())
                .is_some_and(|(c, e)| edit_matches(&c.kind, e))
        {
            return Ok(self.clone());
        }
        let mut candidate = self.source().to_owned();
        let nl = if candidate.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let final_newline = candidate.ends_with('\n');
        let mut token = edit.as_ref().map(encode_edit).transpose()?;
        let formula = matches!(edit, Some(CellEdit::Formula(_)));
        if let Some(cell) = old {
            let span = cell.span;
            let was_formula = matches!(cell.kind, CellKind::Formula(_));
            let start = candidate[..span.start].rfind('\n').map_or(0, |i| i + 1);
            if edit.is_some() && formula == was_formula {
                candidate.replace_range(span.start..span.end, &token.take().unwrap());
            } else if candidate[start..].starts_with("    ") {
                candidate.replace_range(span.start..span.end, "null");
            } else {
                let end = candidate[span.end..]
                    .find('\n')
                    .map_or(candidate.len(), |i| span.end + i + 1);
                candidate.replace_range(start..end, "");
                let key = if was_formula { "formulas" } else { "data" };
                if let Some((start, body, end)) = section(&candidate, key)
                    && candidate[body..end]
                        .lines()
                        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
                {
                    candidate.replace_range(start..body, "");
                }
            }
        }
        // Removing a formula may have shifted a table. Resolve its hole
        // against the new bytes rather than reusing a stale span.
        if !formula && token.is_some() && before.holes.contains_key(&addr) {
            let current = crate::parse_document(&candidate)?;
            if let Some(Some(span)) = current.holes.get(&addr) {
                candidate.replace_range(span.start..span.end, &token.take().unwrap());
            }
        }
        if !final_newline && candidate.ends_with(nl) {
            candidate.truncate(candidate.len() - nl.len())
        }
        if let Some(value) = token {
            let key = if formula { "formulas" } else { "data" };
            let field = format!("  {address}: {value}");
            if let Some((_, body, _)) = section(&candidate, key) {
                insert(&mut candidate, body, &field, nl);
            } else {
                let offset = ["formulas", "layout"]
                    .iter()
                    .filter_map(|k| section(&candidate, k).map(|s| s.0))
                    .min()
                    .unwrap_or(candidate.len());
                insert(&mut candidate, offset, &format!("{key}:{nl}{field}"), nl);
            }
        }
        let next = Self::desktop(candidate)?;
        let after = next.sheet();
        let correct = match (after.cells.get(&addr), edit.as_ref()) {
            (Some(c), Some(e)) => edit_matches(&c.kind, e),
            (None, None) => true,
            _ => false,
        };
        if !correct
            || before.merges != after.merges
            || before.styles != after.styles
            || before.cells.len() + usize::from(edit.is_some())
                != after.cells.len() + usize::from(old.is_some())
            || before
                .cells
                .iter()
                .any(|(a, c)| *a != addr && after.cells.get(a).is_none_or(|n| n.kind != c.kind))
        {
            return Err(Error::address(
                address,
                "The edit did not round-trip. No changes were made.",
            ));
        }
        Ok(next)
    }
}
