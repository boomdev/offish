use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::formula::{RefTarget, scan_formula, scan_formula_tolerant};
use crate::source::{fields, newline, section};
use crate::token::{parse_key, parse_value};
use crate::{Address, CellEdit, CellKind, Draft, MergeRange};

impl Draft {
    /// Move one inclusive rectangle in a single draft update.
    pub fn move_range(&self, source: MergeRange, destination: Address) -> Result<Self> {
        Address::new(source.start.column, source.start.row)?;
        Address::new(source.end.column, source.end.row)?;
        Address::new(destination.column, destination.row)?;
        if source.start.column > source.end.column || source.start.row > source.end.row {
            return Err(Error::new("move", "range start must be the top-left cell"));
        }
        if destination == source.start {
            return Ok(self.clone());
        }
        let moved_to = |address: Address| {
            Address::new(
                destination.column + (address.column - source.start.column),
                destination.row + (address.row - source.start.row),
            )
        };
        let target = MergeRange {
            start: destination,
            end: moved_to(source.end)?,
        };
        let relocate = |range: MergeRange| -> Result<MergeRange> {
            Ok(MergeRange {
                start: moved_to(range.start)?,
                end: moved_to(range.end)?,
            })
        };
        let sheet = self.sheet();
        let mut merges = Vec::with_capacity(sheet.merges.len());
        for &merge in &sheet.merges {
            if encloses(source, merge) {
                merges.push(relocate(merge)?);
            } else if source.overlaps(merge) || target.overlaps(merge) {
                return Err(Error::address(
                    merge.start.to_a1(),
                    "unmerge the affected cells before moving this selection",
                ));
            } else {
                merges.push(merge);
            }
        }

        let mut edits = BTreeMap::new();
        for cell in sheet.cells.values() {
            if source.contains(cell.address) || target.contains(cell.address) {
                edits.insert(cell.address, None);
            }
        }
        for cell in sheet.cells.values() {
            let at = if source.contains(cell.address) {
                moved_to(cell.address)?
            } else if target.contains(cell.address) {
                continue;
            } else {
                cell.address
            };
            let edit = match &cell.kind {
                CellKind::Data(value) if at != cell.address => CellEdit::Data(value.clone()),
                CellKind::Data(_) => continue,
                CellKind::Formula(formula) => {
                    let rewritten = move_references(self, formula, source, &moved_to)?;
                    if at == cell.address && rewritten == *formula {
                        continue;
                    }
                    CellEdit::Formula(rewritten)
                }
            };
            edits.insert(at, Some(edit));
        }

        let (mut candidate, count) = self.write_cell_edits(&edits, true)?;
        if merges != sheet.merges {
            candidate = crate::layout::write_merges(&candidate, &merges);
        }
        candidate = move_styles(candidate, source, target, &moved_to)?;
        if let Some((_, body, end)) = section(&candidate, "namedRanges") {
            for field in fields(&candidate, body..end, 2).into_iter().rev() {
                let Some(name) = sheet.named_range(&field.key) else {
                    continue;
                };
                if encloses(source, name.range) {
                    let next = crate::NamedRange {
                        name: name.name.clone(),
                        range: relocate(name.range)?,
                    };
                    let start = field.value_start;
                    let (_, token, _) = parse_value(
                        candidate[start..field.header_end].trim_end_matches(['\r', '\n']),
                        start,
                        1,
                    )?;
                    candidate
                        .replace_range(token.start..token.end, &format!("\"{}\"", next.target()));
                }
            }
        }
        if !self.source().ends_with('\n') && candidate.ends_with('\n') {
            candidate.truncate(candidate.len() - newline(self.source()).len());
        }
        if candidate == self.source() {
            return Ok(self.clone());
        }
        let next = self.reopen(candidate)?;
        self.verify_cell_edits(&next, &edits, count)?;
        Ok(next)
    }
}

fn encloses(outer: MergeRange, inner: MergeRange) -> bool {
    outer.contains(inner.start) && outer.contains(inner.end)
}

fn move_references(
    draft: &Draft,
    formula: &str,
    source: MergeRange,
    moved_to: &impl Fn(Address) -> Result<Address>,
) -> Result<String> {
    let strict = scan_formula(formula, draft.sheet().features());
    let supported = strict.is_ok();
    let scan = strict.unwrap_or_else(|_| scan_formula_tolerant(formula));
    let mut patches = Vec::new();
    for reference in scan.refs {
        let cells = match &reference {
            RefTarget::Cell(cell) if cell.file.is_none() && source.contains(cell.address()) => {
                vec![cell]
            }
            RefTarget::Range { start, end, .. }
                if start.file.is_none()
                    && source.contains(start.address())
                    && source.contains(end.address()) =>
            {
                vec![start, end]
            }
            _ => continue,
        };
        if !supported {
            return Err(Error::new(
                "move",
                "cannot safely update a reference in an unsupported formula",
            ));
        }
        for cell in cells {
            let address = moved_to(cell.address())?;
            let mut next = cell.clone();
            next.column = address.column;
            next.row = address.row;
            patches.push((cell.start, cell.end, next.a1()));
        }
    }
    if patches.is_empty() {
        return Ok(formula.to_string());
    }
    let mut next = formula.to_string();
    patches.sort_unstable_by_key(|patch| patch.0);
    for (start, end, replacement) in patches.into_iter().rev() {
        next.replace_range(start..end, &replacement);
    }
    Ok(next)
}

fn move_styles(
    mut candidate: String,
    source: MergeRange,
    target: MergeRange,
    moved_to: &impl Fn(Address) -> Result<Address>,
) -> Result<String> {
    let Some((layout_start, body, end)) = section(&candidate, "layout") else {
        return Ok(candidate);
    };
    let layout = fields(&candidate, body..end, 2);
    let Some(styles) = layout.iter().find(|field| field.key == "styles") else {
        return Ok(candidate);
    };
    let entries = fields(&candidate, styles.body(), 4);
    if entries.is_empty() {
        return Ok(candidate);
    }
    let mut remaining = entries.len();
    for entry in entries.into_iter().rev() {
        let Ok(address) = Address::parse(&entry.key) else {
            continue;
        };
        if source.contains(address) {
            let start = entry.start + 4;
            let (_, key_len) = parse_key(&candidate[start..entry.header_end], 1)?;
            candidate.replace_range(start..start + key_len, &moved_to(address)?.to_a1());
        } else if target.contains(address) {
            candidate.replace_range(entry.start..entry.end, "");
            remaining -= 1;
        }
    }
    if remaining == 0 {
        candidate.replace_range(styles.start..styles.header_end, "");
        if layout.len() == 1 {
            candidate.replace_range(layout_start..body, "");
        }
    }
    Ok(candidate)
}
