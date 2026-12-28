use crate::address::{Address, MAX_COLUMN, MAX_ROW, MergeRange, column_name};
use crate::draft::encode_edit;
use crate::error::{Error, Result};
use crate::formula::{CellRef, RefTarget, rewrite_formula_structural, scan_formula};
use crate::names::canonical_name;
use crate::parse::{CellKind, Sheet};
use crate::token::{Primitive, encode_primitive, parse_key};
use crate::{CellEdit, Draft};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
enum Axis {
    Row,
    Column,
}

impl Draft {
    pub fn insert_axis(&self, axis: &str, index: u32, count: u32) -> Result<Self> {
        shift(self, parse_axis(axis)?, index, count, true)
    }

    pub fn delete_axis(&self, axis: &str, index: u32, count: u32) -> Result<Self> {
        shift(self, parse_axis(axis)?, index, count, false)
    }
}

fn parse_axis(axis: &str) -> Result<Axis> {
    match axis {
        "row" => Ok(Axis::Row),
        "column" => Ok(Axis::Column),
        _ => Err(Error::new(axis, "axis must be row or column")),
    }
}

fn shift(draft: &Draft, axis: Axis, index: u32, count: u32, insert: bool) -> Result<Draft> {
    if count == 0 {
        return Ok(draft.clone());
    }
    let (label, max) = match axis {
        Axis::Row => ("row", MAX_ROW),
        Axis::Column => ("column", MAX_COLUMN),
    };
    if index == 0 || index > max || count > max - index + 1 {
        return Err(Error::new(
            label,
            "operation extends past the worksheet boundary",
        ));
    }
    if insert {
        for cell in draft.sheet().cells.keys() {
            let value = match axis {
                Axis::Row => cell.row,
                Axis::Column => cell.column,
            };
            if value >= index && value > max - count {
                return Err(Error::new(
                    "sheet",
                    "insert would move cells past the worksheet boundary",
                ));
            }
        }
    }
    check_merges(draft.sheet(), axis, index, count, insert)?;
    check_unsupported(draft.sheet(), axis, index, count, insert)?;
    check_layout_bounds(draft.sheet(), axis, index, count, insert)?;
    let deleted_names = draft
        .sheet()
        .named_ranges
        .iter()
        .filter(|named| map_target(&named.target(), axis, index, count, insert).is_none())
        .map(|named| canonical_name(&named.name))
        .collect::<BTreeSet<_>>();
    let formulas = shifted_formulas(draft.sheet(), axis, index, count, insert, &deleted_names)?;
    let mut source = rewrite_source(draft.source(), axis, index, count, insert, &formulas)?;
    if !draft.sheet().merges.is_empty() {
        let merges = draft
            .sheet()
            .merges
            .iter()
            .filter_map(|&range| map_range(range, axis, index, count, insert))
            .filter(|range| range.start != range.end)
            .collect::<Vec<_>>();
        source = crate::layout::write_merges(&source, &merges);
    }
    let next = draft.reopen(source)?;
    if next.sheet().cells.len()
        != draft
            .sheet()
            .cells
            .keys()
            .filter(|address| map_address(axis, index, count, insert, **address).is_some())
            .count()
    {
        return Err(Error::new(
            "sheet",
            "structural edit did not preserve the intended cells",
        ));
    }
    Ok(next)
}

fn shifted_formulas(
    sheet: &Sheet,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
    deleted_names: &BTreeSet<String>,
) -> Result<BTreeMap<Address, String>> {
    let mut formulas = BTreeMap::new();
    for cell in sheet.cells.values() {
        let CellKind::Formula(formula) = &cell.kind else {
            continue;
        };
        if map_address(axis, index, count, insert, cell.address).is_none() {
            continue;
        }
        let Ok(scan) = scan_formula(formula, sheet.features()) else {
            // The structural preflight checked that no unsupported reference needs rewriting.
            continue;
        };
        let mut adjusted = formula.clone();
        if matches!(axis, Axis::Column) {
            let mut columns = scan.lookup_columns;
            columns.sort_unstable_by_key(|column| column.argument.start);
            for column in columns.into_iter().rev() {
                let (left, right) = match &scan.refs[column.table_ref] {
                    RefTarget::Range { start, end, .. } if start.file.is_none() => {
                        (start.column.min(end.column), start.column.max(end.column))
                    }
                    RefTarget::Name { name, .. } => {
                        let Some(named) = sheet.named_range(name) else {
                            continue;
                        };
                        (named.range.start.column, named.range.end.column)
                    }
                    _ => continue,
                };
                let deletion_end = index + count;
                let changes_table = if insert {
                    left < index && index <= right
                } else {
                    index <= right
                        && deletion_end > left
                        && !(index <= left && deletion_end > right)
                };
                if !changes_table {
                    continue;
                }
                let argument = &formula[column.argument.clone()];
                if argument == "#REF!" {
                    continue;
                }
                let Some(value) = argument
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite() && value.fract() == 0.0 && *value >= 1.0)
                else {
                    return Err(Error::address(
                        cell.address.to_a1(),
                        "editing columns inside a VLOOKUP table requires a constant return-column number",
                    ));
                };
                if insert {
                    if value > f64::from(index - left) {
                        adjusted.replace_range(
                            column.argument,
                            &(value + f64::from(count)).to_string(),
                        );
                    }
                } else if value <= f64::from(right - left + 1) {
                    let returned = left + value as u32 - 1;
                    if (index..deletion_end).contains(&returned) {
                        adjusted.replace_range(column.argument, "#REF!");
                    } else {
                        let removed_before =
                            deletion_end.min(returned).saturating_sub(index.max(left));
                        if removed_before > 0 {
                            adjusted.replace_range(
                                column.argument,
                                &(value - f64::from(removed_before)).to_string(),
                            );
                        }
                    }
                }
            }
        }
        let rewritten = rewrite_formula_structural(
            &adjusted,
            matches!(axis, Axis::Row),
            index,
            count,
            insert,
            |name| {
                deleted_names
                    .contains(&canonical_name(name))
                    .then(|| "#REF!".into())
            },
        )
        .map_err(|error| Error::address(cell.address.to_a1(), error.reason))?;
        if rewritten != *formula {
            if insert && scan_formula(&rewritten, sheet.features()).is_err() {
                return Err(Error::address(
                    cell.address.to_a1(),
                    "insert would put a formula reference outside supported bounds",
                ));
            }
            formulas.insert(cell.address, rewritten);
        }
    }
    Ok(formulas)
}

fn check_merges(sheet: &Sheet, axis: Axis, index: u32, count: u32, insert: bool) -> Result<()> {
    if insert {
        return Ok(());
    }
    for merge in &sheet.merges {
        let (anchor, last) = match axis {
            Axis::Row => (merge.start.row, merge.end.row),
            Axis::Column => (merge.start.column, merge.end.column),
        };
        let deleted_anchor = anchor >= index && anchor < index + count;
        let survives = last >= index + count || anchor < index;
        if deleted_anchor && survives && sheet.cells.contains_key(&merge.start) {
            return Err(Error::new(
                format!("{}:{}", merge.start.to_a1(), merge.end.to_a1()),
                "delete would discard a surviving merge anchor",
            ));
        }
    }
    Ok(())
}

fn check_layout_bounds(
    sheet: &Sheet,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
) -> Result<()> {
    if !insert {
        return Ok(());
    }
    let max = match axis {
        Axis::Row => MAX_ROW,
        Axis::Column => MAX_COLUMN,
    };
    let overflow = |value: u32| value >= index && value > max - count;
    for merge in &sheet.merges {
        let start = match axis {
            Axis::Row => merge.start.row,
            Axis::Column => merge.start.column,
        };
        let end = match axis {
            Axis::Row => merge.end.row,
            Axis::Column => merge.end.column,
        };
        if overflow(start) || overflow(end) {
            return Err(Error::new(
                format!("{}:{}", merge.start.to_a1(), merge.end.to_a1()),
                "insert would move a merge past the worksheet boundary",
            ));
        }
    }
    for named in &sheet.named_ranges {
        let start = match axis {
            Axis::Row => named.range.start.row,
            Axis::Column => named.range.start.column,
        };
        let end = match axis {
            Axis::Row => named.range.end.row,
            Axis::Column => named.range.end.column,
        };
        if overflow(start) || overflow(end) {
            return Err(Error::new(
                &named.name,
                "insert would move a named range past the worksheet boundary",
            ));
        }
    }
    match axis {
        Axis::Row => {
            for row in sheet.row_heights.keys() {
                if overflow(*row) {
                    return Err(Error::new(
                        "layout.rowHeights",
                        "insert would move a row size past the worksheet boundary",
                    ));
                }
            }
        }
        Axis::Column => {
            for column in sheet.column_widths.keys() {
                if overflow(*column) {
                    return Err(Error::new(
                        "layout.columnWidths",
                        "insert would move a column size past the worksheet boundary",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_unsupported(
    sheet: &Sheet,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
) -> Result<()> {
    for cell in sheet.cells.values() {
        let CellKind::Formula(formula) = &cell.kind else {
            continue;
        };
        if crate::formula::validate_formula_with(&cell.address.to_a1(), formula, sheet.features())
            .is_ok()
        {
            continue;
        }
        let scan = crate::formula::scan_formula_tolerant(formula);
        let affected = scan.refs.iter().any(|item| match item {
            RefTarget::Cell(cell) if cell.file.is_none() => {
                ref_moves(axis, index, count, insert, cell)
            }
            RefTarget::Range { start, end, .. } if start.file.is_none() => {
                ref_moves(axis, index, count, insert, start)
                    || ref_moves(axis, index, count, insert, end)
            }
            _ => false,
        });
        if affected {
            return Err(Error::address(
                cell.address.to_a1(),
                "cannot safely rewrite an unsupported formula",
            ));
        }
    }
    Ok(())
}

fn ref_moves(axis: Axis, index: u32, _count: u32, insert: bool, cell: &CellRef) -> bool {
    let value = match axis {
        Axis::Row => cell.row,
        Axis::Column => cell.column,
    };
    if insert {
        value >= index
    } else {
        value >= index
    }
}

fn map_coord(index: u32, count: u32, insert: bool, value: u32) -> Option<u32> {
    if insert {
        if value >= index {
            value.checked_add(count)
        } else {
            Some(value)
        }
    } else if value >= index && value < index + count {
        None
    } else if value >= index + count {
        Some(value - count)
    } else {
        Some(value)
    }
}

fn map_address(
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
    address: Address,
) -> Option<Address> {
    let column = if matches!(axis, Axis::Column) {
        map_coord(index, count, insert, address.column)?
    } else {
        address.column
    };
    let row = if matches!(axis, Axis::Row) {
        map_coord(index, count, insert, address.row)?
    } else {
        address.row
    };
    Address::new(column, row).ok()
}

fn rewrite_source(
    source: &str,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
    formulas: &BTreeMap<Address, String>,
) -> Result<String> {
    let mut section = "";
    let mut table_columns: Vec<String> = Vec::new();
    let mut lines = Vec::new();
    for line in source.split_inclusive('\n') {
        let raw = line.trim_end_matches(['\r', '\n']);
        let ending = &line[raw.len()..];
        if !raw.starts_with([' ', '#']) && !raw.trim().is_empty() {
            if let Ok((key, _)) = parse_key(raw, 1) {
                section = match key.as_str() {
                    "data" => "data",
                    "formulas" => "formulas",
                    "layout" => "layout",
                    "namedRanges" => "namedRanges",
                    _ => "",
                };
            }
            lines.push(line.to_string());
            continue;
        }
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            lines.push(line.to_string());
            continue;
        }
        let depth = raw.chars().take_while(|ch| *ch == ' ').count() / 2;
        if section == "data" && depth == 1 && is_table_header(raw) {
            if matches!(axis, Axis::Column) {
                table_columns = table_header_columns(raw);
                let rewritten = rewrite_table_header(raw, index, count, insert)?;
                if rewritten.is_none() {
                    // Drop the table header; following records are skipped below.
                    table_columns.clear();
                    continue;
                }
                lines.push(format!("{}{ending}", rewritten.unwrap()));
                continue;
            }
        }
        if section == "data" && depth == 2 {
            if table_columns.is_empty() && matches!(axis, Axis::Column) {
                continue;
            }
            if let Some(rewritten) =
                rewrite_table_record(raw, &table_columns, axis, index, count, insert)?
            {
                lines.push(format!("{rewritten}{ending}"));
            }
            continue;
        }
        if depth == 1 {
            if let Some(rewritten) =
                rewrite_entry(raw, section, axis, index, count, insert, formulas)?
            {
                lines.push(format!("{rewritten}{ending}"));
            }
            continue;
        }
        if depth >= 2 {
            if let Some(rewritten) = rewrite_nested(raw, axis, index, count, insert)? {
                lines.push(format!("{rewritten}{ending}"));
            }
            continue;
        }
        lines.push(line.to_string());
    }
    let mut next = lines.concat();
    if matches!(axis, Axis::Row) && !insert {
        next = rewrite_table_counts(&next);
    }
    if !source.ends_with('\n') {
        next = next.trim_end_matches(['\r', '\n']).to_string();
        if source.ends_with('\n') {
            next.push('\n');
        }
    }
    Ok(next)
}

fn is_table_header(raw: &str) -> bool {
    let body = raw.trim_start();
    let Ok((key, key_end)) = parse_key(body, 1) else {
        return false;
    };
    if Address::parse(&key).is_ok() {
        return false;
    }
    let rest = body[key_end..].trim_start();
    rest.starts_with('[') && rest.contains("{row,")
}

fn table_header_columns(raw: &str) -> Vec<String> {
    let Some(start) = raw.find("{row,") else {
        return Vec::new();
    };
    let Some(end) = raw[start..].find('}') else {
        return Vec::new();
    };
    raw[start + 5..start + end]
        .split(',')
        .map(|part| part.trim().to_string())
        .collect()
}

fn rewrite_table_header(raw: &str, index: u32, count: u32, insert: bool) -> Result<Option<String>> {
    let Some(start) = raw.find("{row,") else {
        return Ok(Some(raw.to_string()));
    };
    let Some(end) = raw[start..].find('}') else {
        return Ok(Some(raw.to_string()));
    };
    let mut cols = vec!["row".to_string()];
    for part in raw[start + 5..start + end].split(',') {
        let column =
            crate::address::column_index(part.trim()).map_err(|reason| Error::new(part, reason))?;
        if let Some(next) = map_coord(index, count, insert, column) {
            cols.push(column_name(next));
        }
    }
    if cols.len() <= 1 {
        return Ok(None);
    }
    Ok(Some(format!(
        "{}{{{}}}{}",
        &raw[..start],
        cols.join(","),
        &raw[start + end + 1..]
    )))
}

fn rewrite_table_record(
    raw: &str,
    columns: &[String],
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
) -> Result<Option<String>> {
    let indent_len = raw.len() - raw.trim_start().len();
    if matches!(axis, Axis::Row) {
        let (row_field, _) = raw[indent_len..]
            .split_once(',')
            .ok_or_else(|| Error::new("table", "missing table row field"))?;
        let (Primitive::Number(row), span, _) =
            crate::token::parse_value(row_field, indent_len, 1)?
        else {
            return Err(Error::new("table", "invalid table row field"));
        };
        let Some(mapped) = map_coord(index, count, insert, row as u32) else {
            return Ok(None);
        };
        return Ok(Some(if mapped == row as u32 {
            raw.to_string()
        } else {
            format!("{}{mapped}{}", &raw[..span.start], &raw[span.end..])
        }));
    }
    let indent = &raw[..indent_len];
    let fields = split_record(raw.trim_start());
    if fields.is_empty() {
        return Ok(Some(raw.to_string()));
    }
    let next = if !columns.is_empty() {
        let mut kept = vec![fields[0].clone()];
        for (i, column_name) in columns.iter().enumerate() {
            let column = crate::address::column_index(column_name).unwrap_or(0);
            if map_coord(index, count, insert, column).is_some() {
                kept.push(fields.get(i + 1).cloned().unwrap_or_else(|| "null".into()));
            }
        }
        if kept.len() <= 1 {
            return Ok(None);
        }
        kept
    } else {
        fields
    };
    Ok(Some(format!("{indent}{}", next.join(","))))
}

fn split_record(body: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            '\\' if quoted => {
                current.push(ch);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            ',' if !quoted => {
                fields.push(current);
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    fields.push(current);
    fields
}

fn rewrite_entry(
    raw: &str,
    section: &str,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
    formulas: &BTreeMap<Address, String>,
) -> Result<Option<String>> {
    let indent_len = raw.len() - raw.trim_start().len();
    let indent = &raw[..indent_len];
    let body = raw.trim_start();
    let Ok((key, key_end)) = parse_key(body, 1) else {
        return Ok(Some(raw.to_string()));
    };
    let rest = &body[key_end..];
    if let Ok(address) = Address::parse(&key) {
        let Some(next) = map_address(axis, index, count, insert, address) else {
            return Ok(None);
        };
        let mut value = rest.to_string();
        if section == "formulas"
            && let Some(formula) = formulas.get(&address)
        {
            let start = rest
                .find(':')
                .ok_or_else(|| Error::address(key.clone(), "missing formula value"))?
                + 1;
            let (_, span, _) = crate::token::parse_value(&rest[start..], start, 1)?;
            value.replace_range(
                span.start..span.end,
                &encode_edit(&CellEdit::Formula(formula.clone()))?,
            );
        }
        let key = if next == address {
            &body[..key_end]
        } else {
            &next.to_a1()
        };
        return Ok(Some(format!("{indent}{key}{value}")));
    }
    if section == "namedRanges" {
        let target = rest
            .split_once(':')
            .map(|(_, value)| value.trim().trim_matches('"'))
            .unwrap_or("");
        let Some(mapped) = map_target(target, axis, index, count, insert) else {
            return Ok(None);
        };
        return Ok(Some(format!("{indent}{key}: \"{mapped}\"")));
    }
    Ok(Some(raw.to_string()))
}

fn map_target(target: &str, axis: Axis, index: u32, count: u32, insert: bool) -> Option<String> {
    if target.contains(':') {
        let mapped = map_range(MergeRange::parse(target).ok()?, axis, index, count, insert)?;
        if mapped.start == mapped.end {
            return Some(mapped.start.to_a1());
        }
        return Some(format!("{}:{}", mapped.start, mapped.end));
    }
    map_address(axis, index, count, insert, Address::parse(target).ok()?).map(Address::to_a1)
}

fn map_range(
    range: MergeRange,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
) -> Option<MergeRange> {
    let start = map_range_edge(range, axis, index, count, insert, true)?;
    let end = map_range_edge(range, axis, index, count, insert, false)?;
    (start.column <= end.column && start.row <= end.row).then_some(MergeRange { start, end })
}

fn map_range_edge(
    range: MergeRange,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
    take_start: bool,
) -> Option<Address> {
    let fully_deleted = match axis {
        Axis::Column => range.start.column >= index && range.end.column < index + count,
        Axis::Row => range.start.row >= index && range.end.row < index + count,
    };
    if !insert && fully_deleted {
        return None;
    }
    let mut column = if take_start {
        range.start.column
    } else {
        range.end.column
    };
    let mut row = if take_start {
        range.start.row
    } else {
        range.end.row
    };
    if insert {
        match axis {
            Axis::Column if (take_start && column >= index) || (!take_start && column >= index) => {
                column = column.checked_add(count)?;
            }
            Axis::Row if row >= index => row = row.checked_add(count)?,
            _ => {}
        }
    } else {
        match axis {
            Axis::Column => {
                if column >= index && column < index + count {
                    column = if take_start {
                        index
                    } else {
                        index.saturating_sub(1)
                    };
                    if !take_start && index == 1 && range.start.column >= index {
                        column = index;
                    }
                } else if column >= index + count {
                    column -= count;
                }
            }
            Axis::Row => {
                if row >= index && row < index + count {
                    row = if take_start {
                        index
                    } else {
                        index.saturating_sub(1)
                    };
                    if !take_start && index == 1 {
                        row = index;
                    }
                } else if row >= index + count {
                    row -= count;
                }
            }
        }
    }
    Address::new(column, row).ok()
}

fn rewrite_nested(
    raw: &str,
    axis: Axis,
    index: u32,
    count: u32,
    insert: bool,
) -> Result<Option<String>> {
    let indent_len = raw.len() - raw.trim_start().len();
    let indent = &raw[..indent_len];
    let body = raw.trim_start();
    let Ok((key, key_end)) = parse_key(body, 1) else {
        return Ok(Some(raw.to_string()));
    };
    let rest = &body[key_end..];
    if let Ok(address) = Address::parse(&key) {
        return Ok(map_address(axis, index, count, insert, address)
            .map(|next| format!("{indent}{next}{rest}")));
    }
    if matches!(axis, Axis::Row)
        && key.bytes().all(|b| b.is_ascii_digit())
        && let Ok(row) = key.parse::<u32>()
    {
        return Ok(map_coord(index, count, insert, row).map(|next| format!("{indent}{next}{rest}")));
    }
    if matches!(axis, Axis::Column)
        && crate::address::column_index(&key).is_ok()
        && key.bytes().all(|b| b.is_ascii_uppercase())
    {
        let column = crate::address::column_index(&key).unwrap();
        return Ok(map_coord(index, count, insert, column)
            .map(|next| format!("{indent}{}{rest}", column_name(next))));
    }
    Ok(Some(raw.to_string()))
}

fn rewrite_table_counts(source: &str) -> String {
    let mut lines: Vec<String> = source.split_inclusive('\n').map(str::to_string).collect();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i].trim_end_matches(['\r', '\n']).to_string();
        if raw.starts_with("  ") && raw.contains("{row,") {
            let mut count = 0;
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j].trim_end_matches(['\r', '\n']);
                if next.starts_with("    ") {
                    if !next.trim_start().starts_with('#') && !next.trim().is_empty() {
                        count += 1;
                    }
                    j += 1;
                    continue;
                }
                if next.trim().is_empty() || next.trim_start().starts_with('#') {
                    j += 1;
                    continue;
                }
                break;
            }
            if let Some(bracket) = raw.find('[')
                && let Some(close) = raw[bracket..].find(']')
            {
                let ending = if lines[i].ends_with("\r\n") {
                    "\r\n"
                } else if lines[i].ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                let mut header = format!("{}[{count}{}", &raw[..bracket], &raw[bracket + close..]);
                if let Some(brace) = header.find('{') {
                    // keep
                    let _ = brace;
                }
                header.push_str(ending);
                lines[i] = header;
            }
        }
        i += 1;
    }
    lines.concat()
}

#[allow(dead_code)]
fn encode_text(value: &str) -> Result<String> {
    encode_primitive(&Primitive::String(value.into()))
}
