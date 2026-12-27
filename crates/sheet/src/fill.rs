use crate::address::Address;
use crate::error::{Error, Result};
use crate::formula::translate_formula;
use crate::layout::iso_to_serial;
use crate::parse::{CellKind, DataValue};
use crate::{CellEdit, Draft, grid_input};
use std::collections::BTreeMap;

impl Draft {
    pub fn filled(&self, origin: &str, target: &str) -> Result<Self> {
        let from = parse_rect(origin)?;
        let to = parse_rect(target)?;
        if to.start.column < from.start.column
            || to.start.row < from.start.row
            || to.end.column > crate::address::MAX_COLUMN
            || to.end.row > crate::address::MAX_ROW
        {
            return Err(Error::new(target, "fill is outside the worksheet"));
        }
        if from.start.column < to.start.column
            || from.end.column > to.end.column
            || from.start.row < to.start.row
            || from.end.row > to.end.row
        {
            return Err(Error::new(target, "fill must extend the current selection"));
        }
        let vertical = to.end.row > from.end.row
            && to.start.column == from.start.column
            && to.end.column == from.end.column;
        let horizontal = to.end.column > from.end.column
            && to.start.row == from.start.row
            && to.end.row == from.end.row;
        if !vertical && !horizontal && to != from {
            return Err(Error::new(target, "fill follows one axis"));
        }
        let mut edits = BTreeMap::new();
        if vertical {
            for column in from.start.column..=from.end.column {
                fill_axis(
                    self,
                    &mut edits,
                    true,
                    column,
                    from.start.row,
                    from.end.row,
                    to.end.row,
                )?;
            }
        } else if horizontal {
            for row in from.start.row..=from.end.row {
                fill_axis(
                    self,
                    &mut edits,
                    false,
                    row,
                    from.start.column,
                    from.end.column,
                    to.end.column,
                )?;
            }
        }
        if edits.is_empty() {
            return Ok(self.clone());
        }
        self.edited_batch(&edits)
    }
}

fn parse_rect(text: &str) -> Result<crate::address::MergeRange> {
    if text.contains(':') {
        crate::address::MergeRange::parse(text)
    } else {
        let address = Address::parse(text)?;
        Ok(crate::address::MergeRange {
            start: address,
            end: address,
        })
    }
}

fn fill_axis(
    draft: &Draft,
    edits: &mut BTreeMap<Address, Option<CellEdit>>,
    vertical: bool,
    fixed: u32,
    seed_start: u32,
    seed_end: u32,
    dest_end: u32,
) -> Result<()> {
    let seeds: Vec<u32> = (seed_start..=seed_end).collect();
    let series = series_for(draft, vertical, fixed, &seeds);
    for dest in (seed_end + 1)..=dest_end {
        let offset = dest - seed_start;
        let seed_index = ((offset as usize) % seeds.len()) as u32;
        let seed_pos = seeds[seed_index as usize];
        let seed_addr = address(vertical, fixed, seed_pos);
        let dest_addr = address(vertical, fixed, dest);
        if let Some(range) = draft
            .sheet()
            .merges
            .iter()
            .find(|range| range.contains(dest_addr) && range.start != dest_addr)
        {
            return Err(Error::address(
                dest_addr.to_a1(),
                format!("Edit {} or remove the merge first", range.start),
            ));
        }
        let edit = match &series {
            Series::Number { start, step } => {
                let n = start + step * f64::from(dest - seed_start);
                Some(CellEdit::Data(DataValue::Number(n)))
            }
            Series::Date { start, step, iso } => {
                let serial = start + step * f64::from(dest - seed_start);
                if *iso {
                    let text = crate::layout::serial_to_iso(serial)
                        .ok_or_else(|| Error::new(dest_addr.to_a1(), "date fill overflow"))?;
                    Some(CellEdit::Data(DataValue::Text(text)))
                } else {
                    Some(CellEdit::Data(DataValue::Number(serial)))
                }
            }
            Series::Repeat => copy_seed(draft, seed_addr, vertical, dest as i32 - seed_pos as i32)?,
        };
        edits.insert(dest_addr, edit);
    }
    Ok(())
}

fn address(vertical: bool, fixed: u32, moving: u32) -> Address {
    if vertical {
        Address {
            column: fixed,
            row: moving,
        }
    } else {
        Address {
            column: moving,
            row: fixed,
        }
    }
}

enum Series {
    Number { start: f64, step: f64 },
    Date { start: f64, step: f64, iso: bool },
    Repeat,
}

fn series_for(draft: &Draft, vertical: bool, fixed: u32, seeds: &[u32]) -> Series {
    if seeds.len() < 2 {
        return Series::Repeat;
    }
    let first = cell_number_or_date(draft, address(vertical, fixed, seeds[0]));
    let second = cell_number_or_date(draft, address(vertical, fixed, seeds[1]));
    match (first, second) {
        (Some(Seed::Number(a)), Some(Seed::Number(b)))
            if seeds.len() == 2 || consistent_numbers(draft, vertical, fixed, seeds) =>
        {
            Series::Number {
                start: a,
                step: b - a,
            }
        }
        (
            Some(Seed::Date {
                serial: a,
                iso: iso_a,
            }),
            Some(Seed::Date {
                serial: b,
                iso: iso_b,
            }),
        ) if iso_a == iso_b => Series::Date {
            start: a,
            step: b - a,
            iso: iso_a,
        },
        _ => Series::Repeat,
    }
}

fn consistent_numbers(draft: &Draft, vertical: bool, fixed: u32, seeds: &[u32]) -> bool {
    let Some(Seed::Number(first)) = cell_number_or_date(draft, address(vertical, fixed, seeds[0]))
    else {
        return false;
    };
    let Some(Seed::Number(second)) = cell_number_or_date(draft, address(vertical, fixed, seeds[1]))
    else {
        return false;
    };
    let step = second - first;
    seeds.windows(2).all(|pair| {
        matches!(
            (
                cell_number_or_date(draft, address(vertical, fixed, pair[0])),
                cell_number_or_date(draft, address(vertical, fixed, pair[1]))
            ),
            (Some(Seed::Number(a)), Some(Seed::Number(b))) if (b - a - step).abs() < 1e-9
        )
    })
}

enum Seed {
    Number(f64),
    Date { serial: f64, iso: bool },
}

fn cell_number_or_date(draft: &Draft, address: Address) -> Option<Seed> {
    let cell = draft.sheet().cells.get(&address)?;
    match &cell.kind {
        CellKind::Data(DataValue::Number(n)) => {
            if date_formatted(draft, address) {
                Some(Seed::Date {
                    serial: *n,
                    iso: false,
                })
            } else {
                Some(Seed::Number(*n))
            }
        }
        CellKind::Data(DataValue::Text(text)) => {
            iso_to_serial(text).map(|serial| Seed::Date { serial, iso: true })
        }
        CellKind::Formula(_) => match draft.calculated().values.get(&address) {
            Some(crate::Computed::Number(n)) => Some(Seed::Number(*n)),
            _ => None,
        },
    }
}

fn date_formatted(draft: &Draft, address: Address) -> bool {
    draft
        .sheet()
        .styles
        .get(address.to_a1())
        .and_then(|style| style.get("numberFormat"))
        .and_then(|value| value.as_str())
        .is_some_and(|format| matches!(format, "yyyy-mm-dd" | "YYYY-MM-DD"))
}

fn copy_seed(draft: &Draft, seed: Address, vertical: bool, delta: i32) -> Result<Option<CellEdit>> {
    let Some(cell) = draft.sheet().cells.get(&seed) else {
        return Ok(None);
    };
    match &cell.kind {
        CellKind::Formula(formula) => {
            let (d_col, d_row) = if vertical { (0, delta) } else { (delta, 0) };
            Ok(Some(CellEdit::Formula(translate_formula(
                formula, d_col, d_row,
            )?)))
        }
        CellKind::Data(DataValue::Text(text)) => {
            Ok(Some(CellEdit::Data(DataValue::Text(text.clone()))))
        }
        CellKind::Data(DataValue::Number(n)) => Ok(Some(CellEdit::Data(DataValue::Number(*n)))),
    }
}

#[allow(dead_code)]
fn as_input(edit: &Option<CellEdit>) -> String {
    match edit {
        None => String::new(),
        Some(CellEdit::Formula(formula)) => formula.clone(),
        Some(CellEdit::Data(DataValue::Text(text))) => format!("'{text}"),
        Some(CellEdit::Data(DataValue::Number(n))) => n.to_string(),
    }
}

#[allow(dead_code)]
fn grid(value: &str) -> Option<CellEdit> {
    grid_input(value)
}
