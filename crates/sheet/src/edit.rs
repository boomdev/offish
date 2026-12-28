use crate::draft::{edit_matches, encode_edit};
use crate::error::{Error, Result};
use crate::token::{is_json_number, parse_key};
use crate::{Address, CellEdit, CellKind, DataValue, Draft};
use std::collections::BTreeMap;

pub fn is_future_version(source: &str) -> bool {
    source.lines().any(|line| {
        let Ok((key, end)) = parse_key(line, 1) else {
            return false;
        };
        key == "version"
            && line[end..]
                .trim_start()
                .strip_prefix(':')
                .is_some_and(|s| s.trim().parse::<f64>().is_ok_and(|v| v != 1.0 && v != 2.0))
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
        self.edited_batch(&BTreeMap::from([(Address::parse(address)?, edit)]))
    }

    /// Resolve every owner against the same snapshot. Assemble the changed
    /// spans in byte order so one large batch needs just one recalculation.
    pub fn edited_batch(&self, edits: &BTreeMap<Address, Option<CellEdit>>) -> Result<Self> {
        let (candidate, count) = self.write_cell_edits(edits, false)?;
        if candidate == self.source() {
            return Ok(self.clone());
        }
        let next = self.reopen(candidate)?;
        let before = self.sheet();
        let after = next.sheet();
        if before.merges != after.merges
            || before.styles != after.styles
            || before.named_ranges != after.named_ranges
            || before.row_heights != after.row_heights
            || before.column_widths != after.column_widths
            || before.version != after.version
        {
            return Err(Error::new("batch", "The edits changed unrelated layout."));
        }
        self.verify_cell_edits(&next, edits, count)?;
        Ok(next)
    }

    /// Build source patches before installing layout and recalculating. A move checks its
    /// translated merges separately and may carry formulas already inert in the original file.
    pub(crate) fn write_cell_edits(
        &self,
        edits: &BTreeMap<Address, Option<CellEdit>>,
        moving: bool,
    ) -> Result<(String, usize)> {
        let before = self.sheet();
        let source = self.source();
        let nl = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut patches = Vec::new();
        let mut fields = [Vec::new(), Vec::new()];
        let mut count = before.cells.len();
        for (&addr, edit) in edits {
            Address::new(addr.column, addr.row)?;
            if !moving
                && let Some(range) = before
                    .merges
                    .iter()
                    .find(|r| r.contains(addr) && r.start != addr)
            {
                return Err(Error::address(
                    addr.to_a1(),
                    format!("Edit {} or remove the merge first", range.start),
                ));
            }
            let old = before.cells.get(&addr);
            if old.is_none() && edit.is_none()
                || old
                    .zip(edit.as_ref())
                    .is_some_and(|(c, e)| edit_matches(&c.kind, e))
            {
                continue;
            }
            count = count + usize::from(edit.is_some()) - usize::from(old.is_some());
            if !moving && let Some(CellEdit::Formula(formula)) = edit {
                crate::formula::validate_formula_with(&addr.to_a1(), formula, before.features())?;
            }
            let token = edit.as_ref().map(encode_edit).transpose()?;
            let formula = matches!(edit, Some(CellEdit::Formula(_)));
            if let Some(cell) = old {
                let span = cell.span;
                if formula == matches!(cell.kind, CellKind::Formula(_))
                    && let Some(value) = token.as_ref()
                {
                    patches.push((span.start, span.end, value.clone()));
                    continue;
                }
                let start = source[..span.start].rfind('\n').map_or(0, |i| i + 1);
                if source[start..].starts_with("    ") {
                    patches.push((span.start, span.end, "null".into()));
                } else {
                    let end = source[span.end..]
                        .find('\n')
                        .map_or(source.len(), |i| span.end + i + 1);
                    patches.push((start, end, String::new()));
                }
            }
            if let Some(value) = token {
                if !formula && let Some(Some(span)) = before.holes.get(&addr) {
                    patches.push((span.start, span.end, value));
                } else {
                    fields[usize::from(formula)].push(format!("  {addr}: {value}"));
                }
            }
        }
        let mut candidate = String::with_capacity(source.len());
        let mut cursor = 0;
        patches.sort_unstable_by_key(|patch| patch.0);
        for (start, end, value) in patches {
            if start < cursor {
                return Err(Error::new("batch", "Overlapping source fields."));
            }
            candidate.push_str(&source[cursor..start]);
            candidate.push_str(&value);
            cursor = end;
        }
        candidate.push_str(&source[cursor..]);
        for (key, additions) in ["data", "formulas"].into_iter().zip(fields) {
            if let Some((start, body, end)) = section(&candidate, key) {
                if !additions.is_empty() {
                    insert(&mut candidate, body, &additions.join(nl), nl);
                } else if candidate[body..end]
                    .lines()
                    .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
                {
                    candidate.replace_range(start..body, "");
                }
            } else if !additions.is_empty() {
                let offset = ["formulas", "layout"]
                    .iter()
                    .filter_map(|k| section(&candidate, k).map(|s| s.0))
                    .min()
                    .unwrap_or(candidate.len());
                insert(
                    &mut candidate,
                    offset,
                    &format!("{key}:{nl}{}", additions.join(nl)),
                    nl,
                );
            }
        }
        if !source.ends_with('\n') && candidate.ends_with(nl) {
            candidate.truncate(candidate.len() - nl.len());
        }
        Ok((candidate, count))
    }

    pub(crate) fn verify_cell_edits(
        &self,
        next: &Self,
        edits: &BTreeMap<Address, Option<CellEdit>>,
        count: usize,
    ) -> Result<()> {
        let before = self.sheet();
        let after = next.sheet();
        let correct = edits
            .iter()
            .all(|(addr, edit)| match (after.cells.get(addr), edit) {
                (Some(c), Some(e)) => edit_matches(&c.kind, e),
                (None, None) => true,
                _ => false,
            });
        if !correct
            || after.cells.len() != count
            || before.cells.iter().any(|(a, c)| {
                !edits.contains_key(a) && after.cells.get(a).is_none_or(|n| n.kind != c.kind)
            })
        {
            return Err(Error::new(
                "batch",
                "The edits did not round-trip. No changes were made.",
            ));
        }
        Ok(())
    }
}
