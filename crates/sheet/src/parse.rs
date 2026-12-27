use std::collections::{BTreeMap, HashSet};

use serde_json::Value;
use toon_format::{DecodeOptions, ToonError, decode};

use crate::address::{Address, MergeRange};
use crate::error::{Error, Result};
use crate::formula::{Features, validate_formula_with};
use crate::names::{NamedRange, canonical_name, valid_range_name};
use crate::token::{Primitive, Span, parse_key, parse_row_cells, parse_value};

const INDENT: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum DataValue {
    Text(String),
    Number(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellKind {
    Data(DataValue),
    Formula(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub address: Address,
    pub kind: CellKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Sheet {
    pub source_len: usize,
    pub version: u32,
    pub cells: BTreeMap<Address, Cell>,
    // Only a unique table hole can safely be reused when inserting a value.
    pub(crate) holes: BTreeMap<Address, Option<Span>>,
    pub merges: Vec<MergeRange>,
    pub styles: Value,
    pub named_ranges: Vec<NamedRange>,
    pub row_heights: BTreeMap<u32, f64>,
    pub column_widths: BTreeMap<u32, f64>,
}

impl Sheet {
    pub fn features(&self) -> Features {
        Features::for_version(self.version)
    }

    pub fn named_range(&self, name: &str) -> Option<&NamedRange> {
        let key = canonical_name(name);
        self.named_ranges
            .iter()
            .find(|item| canonical_name(&item.name) == key)
    }
}

impl Sheet {
    pub fn cell(&self, address: &str) -> Result<&Cell> {
        let address = Address::parse(address)?;
        self.cells.get(&address).ok_or_else(|| {
            Error::address(address.to_a1(), "no populated source entry at this address")
        })
    }
}

pub fn parse_sheet(source: &str) -> Result<Sheet> {
    let sheet = parse_document(source)?;
    for cell in sheet.cells.values() {
        if let CellKind::Formula(formula) = &cell.kind {
            validate_formula_with(&cell.address.to_a1(), formula, sheet.features())?;
        }
    }
    Ok(sheet)
}

// Desktop documents may contain expressions outside the evaluator subset.
// Preserve them verbatim, but never pass them to IronCalc.
pub fn parse_document(source: &str) -> Result<Sheet> {
    let decoded = decode_strict(source)?;
    let scanned = scan_source(source)?;
    validate_schema(&decoded, &scanned, source.len())
}

fn decode_strict(source: &str) -> Result<Value> {
    decode::<Value>(source, &DecodeOptions::default()).map_err(toon_error)
}

fn toon_error(error: ToonError) -> Error {
    match error {
        ToonError::ParseError {
            line,
            column,
            message,
            ..
        } => Error::new(format!("line {line}, column {column}"), message),
        other => Error::new("toon", other.to_string()),
    }
}

#[derive(Debug)]
struct Scan {
    version: Option<(Primitive, usize)>,
    cells: Vec<ScannedCell>,
    holes: BTreeMap<Address, Option<Span>>,
    merges: Vec<MergeRange>,
    named_ranges: Vec<NamedRange>,
    row_heights: BTreeMap<u32, f64>,
    column_widths: BTreeMap<u32, f64>,
    seen_data: bool,
    seen_formulas: bool,
    seen_layout: bool,
    seen_names: bool,
}

#[derive(Debug)]
struct ScannedCell {
    address: Address,
    kind: CellKind,
    span: Span,
    line: usize,
}

struct Line<'a> {
    number: usize,
    start: usize,
    raw: &'a str,
}

fn scan_source(source: &str) -> Result<Scan> {
    let lines = split_lines(source)?;
    let mut scan = Scan {
        version: None,
        cells: Vec::new(),
        merges: Vec::new(),
        holes: BTreeMap::new(),
        named_ranges: Vec::new(),
        row_heights: BTreeMap::new(),
        column_widths: BTreeMap::new(),
        seen_data: false,
        seen_formulas: false,
        seen_layout: false,
        seen_names: false,
    };
    let mut i = 0;
    let mut seen_keys = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth != 0 {
            return Err(Error::line(
                line.number,
                "root fields must start at depth 0",
            ));
        }
        let content = strip_indent(line.raw, 0)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !seen_keys.insert(key.clone()) {
            return Err(Error::line(line.number, format!("duplicate key {key}")));
        }
        let after_key = content[key_end..].trim_start_matches(' ');
        if let Some(rest) = after_key.strip_prefix('[') {
            return Err(Error::line(
                line.number,
                format!("unsupported root header for key {key}: [{rest}"),
            ));
        }
        let Some(rest) = after_key.strip_prefix(':') else {
            return Err(Error::line(line.number, "expected ':' after key"));
        };
        match key.as_str() {
            "version" => {
                if !rest.trim().is_empty() {
                    let (value, _, _) = parse_value(rest, slice_offset(line, rest)?, line.number)?;
                    scan.version = Some((value, line.number));
                    i += 1;
                } else {
                    return Err(Error::line(line.number, "version must be the number 1"));
                }
            }
            "data" => {
                if scan.seen_data {
                    return Err(Error::line(line.number, "duplicate key data"));
                }
                scan.seen_data = true;
                if !rest.trim().is_empty() {
                    return Err(Error::line(line.number, "data must be a nested object"));
                }
                i = scan_data(&lines, i + 1, &mut scan)?;
            }
            "formulas" => {
                if scan.seen_formulas {
                    return Err(Error::line(line.number, "duplicate key formulas"));
                }
                scan.seen_formulas = true;
                if !rest.trim().is_empty() {
                    return Err(Error::line(line.number, "formulas must be a nested object"));
                }
                i = scan_formulas(&lines, i + 1, &mut scan)?;
            }
            "layout" => {
                if scan.seen_layout {
                    return Err(Error::line(line.number, "duplicate key layout"));
                }
                scan.seen_layout = true;
                if !rest.trim().is_empty() {
                    return Err(Error::line(line.number, "layout must be a nested object"));
                }
                i = scan_layout(&lines, i + 1, &mut scan)?;
            }
            "namedRanges" => {
                if scan.seen_names {
                    return Err(Error::line(line.number, "duplicate key namedRanges"));
                }
                scan.seen_names = true;
                if !rest.trim().is_empty() {
                    return Err(Error::line(
                        line.number,
                        "namedRanges must be a nested object",
                    ));
                }
                i = scan_named_ranges(&lines, i + 1, &mut scan)?;
            }
            other => {
                return Err(Error::line(
                    line.number,
                    format!("unknown top-level field {other}"),
                ));
            }
        }
    }
    Ok(scan)
}

fn scan_data(lines: &[Line<'_>], mut i: usize, scan: &mut Scan) -> Result<usize> {
    let mut seen = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth < 1 {
            break;
        }
        if depth != 1 {
            return Err(Error::line(line.number, "data entries must be at depth 1"));
        }
        let content = strip_indent(line.raw, 1)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !seen.insert(key.clone()) {
            return Err(Error::line(line.number, format!("duplicate key {key}")));
        }
        let after_key = &content[key_end..];
        if after_key.trim_start_matches(' ').starts_with('[') {
            i = scan_table(lines, i, &key, scan)?;
            continue;
        }
        let Some(rest) = after_key.trim_start_matches(' ').strip_prefix(':') else {
            return Err(Error::line(line.number, "expected ':' after data key"));
        };
        let address = Address::parse(&key).map_err(|_| {
            Error::line(
                line.number,
                format!("data key {key} is neither an upper-case A1 address nor a table header"),
            )
        })?;
        if rest.trim().is_empty() {
            return Err(Error::address(
                address.to_a1(),
                "standalone cells must be primitive values",
            ));
        }
        let (value, span, _) = parse_value(rest, slice_offset(line, rest)?, line.number)?;
        let kind = data_kind(address, value)?;
        scan.cells.push(ScannedCell {
            address,
            kind,
            span,
            line: line.number,
        });
        i += 1;
    }
    Ok(i)
}

fn scan_table(
    lines: &[Line<'_>],
    header_index: usize,
    name: &str,
    scan: &mut Scan,
) -> Result<usize> {
    let line = &lines[header_index];
    let content = strip_indent(line.raw, 1)?;
    let header = parse_table_header(content, line.number)?;
    if header.name != name {
        return Err(Error::line(line.number, "table header name mismatch"));
    }
    if header.columns.first().map(String::as_str) != Some("row") {
        return Err(Error::line(
            line.number,
            format!("table {name} must start with a row field"),
        ));
    }
    if header.columns.len() < 2 {
        return Err(Error::line(
            line.number,
            format!("table {name} must declare at least one spreadsheet column"),
        ));
    }
    let mut columns = Vec::new();
    let mut seen_columns = HashSet::new();
    for column_name in header.columns.iter().skip(1) {
        if !seen_columns.insert(column_name.clone()) {
            return Err(Error::line(
                line.number,
                format!("duplicate column {column_name} in table {name}"),
            ));
        }
        let column = crate::address::column_index(column_name).map_err(|reason| {
            Error::line(
                line.number,
                format!("invalid table column {column_name}: {reason}"),
            )
        })?;
        columns.push(column);
    }

    let mut i = header_index + 1;
    let mut rows = 0usize;
    let mut seen_rows = HashSet::new();
    while i < lines.len() {
        if rows == header.count {
            break;
        }
        let row_line = &lines[i];
        if is_comment(row_line.raw) {
            i += 1;
            continue;
        }
        if is_blank(row_line.raw) {
            return Err(Error::line(
                row_line.number,
                format!("blank line inside table {name}"),
            ));
        }
        let depth = indent_depth(row_line)?;
        if depth < 2 {
            break;
        }
        if depth != 2 {
            return Err(Error::line(
                row_line.number,
                format!("table {name} rows must be at depth 2"),
            ));
        }
        let content = strip_indent(row_line.raw, 2)?;
        let cells = parse_row_cells(content, slice_offset(row_line, content)?, row_line.number)?;
        if cells.len() != header.columns.len() {
            return Err(Error::line(
                row_line.number,
                format!(
                    "table {name} row width {} does not match {} columns",
                    cells.len(),
                    header.columns.len()
                ),
            ));
        }
        let row_number = match &cells[0].0 {
            Primitive::Number(n)
                if n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(crate::address::MAX_ROW) =>
            {
                *n as u32
            }
            _ => {
                return Err(Error::line(
                    row_line.number,
                    format!("table {name} row field must be a positive integer"),
                ));
            }
        };
        if !seen_rows.insert(row_number) {
            return Err(Error::line(
                row_line.number,
                format!("duplicate row {row_number} in table {name}"),
            ));
        }
        for (offset, column) in columns.iter().enumerate() {
            let (value, span) = &cells[offset + 1];
            let address = Address::new(*column, row_number)?;
            if matches!(value, Primitive::Null) {
                scan.holes
                    .entry(address)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(*span));
                continue;
            }
            let kind = data_kind(address, value.clone())?;
            scan.cells.push(ScannedCell {
                address,
                kind,
                span: *span,
                line: row_line.number,
            });
        }
        rows += 1;
        i += 1;
    }
    if rows != header.count {
        return Err(Error::line(
            line.number,
            format!(
                "table {name} declared {} rows but found {rows}",
                header.count
            ),
        ));
    }
    Ok(i)
}

struct TableHeader {
    name: String,
    count: usize,
    columns: Vec<String>,
}

fn parse_table_header(content: &str, line: usize) -> Result<TableHeader> {
    let (name, key_end) = parse_key(content, line)?;
    let rest = content[key_end..].trim_start_matches(' ');
    let Some(after_bracket) = rest.strip_prefix('[') else {
        return Err(Error::line(line, "expected table header"));
    };
    let Some(close) = after_bracket.find(']') else {
        return Err(Error::line(line, "unclosed table length"));
    };
    let count_text = &after_bracket[..close];
    if count_text.contains('\t') || count_text.contains('|') {
        return Err(Error::line(
            line,
            "this experiment supports the default comma delimiter only",
        ));
    }
    if count_text.is_empty() || (count_text.starts_with('0') && count_text != "0") {
        return Err(Error::line(line, "invalid table length"));
    }
    let count: usize = count_text
        .parse()
        .map_err(|_| Error::line(line, "invalid table length"))?;
    let after_len = &after_bracket[close + 1..];
    let Some(fields) = after_len.strip_prefix('{') else {
        return Err(Error::line(line, "named tables must declare a field list"));
    };
    let Some(end_fields) = fields.find('}') else {
        return Err(Error::line(line, "unclosed table field list"));
    };
    let field_text = &fields[..end_fields];
    if field_text.contains('{') {
        return Err(Error::line(
            line,
            "nested table field groups are outside the supported subset",
        ));
    }
    let columns = split_fields(field_text, line)?;
    let after = fields[end_fields + 1..].trim_start_matches(' ');
    if after != ":" {
        if after.starts_with(':') && !after[1..].trim().is_empty() {
            return Err(Error::line(
                line,
                "table header must not carry inline values",
            ));
        }
        return Err(Error::line(line, "table header must end with ':'"));
    }
    Ok(TableHeader {
        name,
        count,
        columns,
    })
}

fn split_fields(field_text: &str, line: usize) -> Result<Vec<String>> {
    if field_text.is_empty() {
        return Err(Error::line(line, "table field list must not be empty"));
    }
    let mut fields = Vec::new();
    for part in field_text.split(',') {
        let name = part.trim_matches(' ');
        if name.is_empty() {
            return Err(Error::line(line, "empty table field name"));
        }
        if name.starts_with('"') {
            let (decoded, end) = parse_key(name, line)?;
            if end != name.len() {
                return Err(Error::line(line, "invalid quoted table field"));
            }
            fields.push(decoded);
        } else {
            fields.push(name.to_string());
        }
    }
    Ok(fields)
}

fn scan_formulas(lines: &[Line<'_>], mut i: usize, scan: &mut Scan) -> Result<usize> {
    let mut seen = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth < 1 {
            break;
        }
        if depth != 1 {
            return Err(Error::line(
                line.number,
                "formula entries must be at depth 1",
            ));
        }
        let content = strip_indent(line.raw, 1)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !seen.insert(key.clone()) {
            return Err(Error::line(line.number, format!("duplicate key {key}")));
        }
        let address = Address::parse(&key)?;
        let rest = content[key_end..].trim_start_matches(' ');
        let Some(value_text) = rest.strip_prefix(':') else {
            return Err(Error::line(
                line.number,
                "expected ':' after formula address",
            ));
        };
        let (value, span, _) =
            parse_value(value_text, slice_offset(line, value_text)?, line.number)?;
        let Primitive::String(formula) = value else {
            return Err(Error::address(
                address.to_a1(),
                "formula values must be strings",
            ));
        };
        if !formula.starts_with('=') {
            return Err(Error::address(
                address.to_a1(),
                "formula must start with '='",
            ));
        }
        scan.cells.push(ScannedCell {
            address,
            kind: CellKind::Formula(formula),
            span,
            line: line.number,
        });
        i += 1;
    }
    Ok(i)
}

fn scan_layout(lines: &[Line<'_>], mut i: usize, scan: &mut Scan) -> Result<usize> {
    let mut seen = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth < 1 {
            break;
        }
        if depth != 1 {
            return Err(Error::line(
                line.number,
                "layout entries must be at depth 1",
            ));
        }
        let content = strip_indent(line.raw, 1)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !seen.insert(key.clone()) {
            return Err(Error::line(line.number, format!("duplicate key {key}")));
        }
        match key.as_str() {
            "merges" => {
                i = scan_merges(lines, i, scan)?;
            }
            "styles" => {
                let rest = content[key_end..].trim_start_matches(' ');
                if rest != ":" {
                    return Err(Error::line(line.number, "styles must be a nested object"));
                }
                i = skip_subtree(lines, i + 1, 1)?;
            }
            "rowHeights" => {
                let rest = content[key_end..].trim_start_matches(' ');
                if rest != ":" {
                    return Err(Error::line(
                        line.number,
                        "rowHeights must be a nested object",
                    ));
                }
                i = scan_sizes(lines, i + 1, true, scan)?;
            }
            "columnWidths" => {
                let rest = content[key_end..].trim_start_matches(' ');
                if rest != ":" {
                    return Err(Error::line(
                        line.number,
                        "columnWidths must be a nested object",
                    ));
                }
                i = scan_sizes(lines, i + 1, false, scan)?;
            }
            other => {
                return Err(Error::line(
                    line.number,
                    format!("unknown layout field {other}"),
                ));
            }
        }
    }
    Ok(i)
}

fn scan_merges(lines: &[Line<'_>], header_index: usize, scan: &mut Scan) -> Result<usize> {
    let line = &lines[header_index];
    let content = strip_indent(line.raw, 1)?;
    let (_key, key_end) = parse_key(content, line.number)?;
    let rest = content[key_end..].trim_start_matches(' ');
    if rest == ":" || rest.starts_with(": ") && rest[1..].trim() == "[]" {
        return Ok(header_index + 1);
    }
    let Some(after_bracket) = rest.strip_prefix('[') else {
        return Err(Error::line(
            line.number,
            "merges must be an inline primitive array",
        ));
    };
    let Some(close) = after_bracket.find(']') else {
        return Err(Error::line(line.number, "unclosed merges length"));
    };
    let count: usize = after_bracket[..close]
        .parse()
        .map_err(|_| Error::line(line.number, "invalid merges length"))?;
    let after = after_bracket[close + 1..].trim_start_matches(' ');
    let Some(values) = after.strip_prefix(':') else {
        return Err(Error::line(line.number, "merges header must end with ':'"));
    };
    if values.trim().is_empty() {
        return Err(Error::line(
            line.number,
            "this experiment supports inline merge arrays only",
        ));
    }
    let values = values.trim_start_matches(' ');
    let cells = parse_row_cells(values, slice_offset(line, values)?, line.number)?;
    if cells.len() != count {
        return Err(Error::line(
            line.number,
            format!("merges declared {count} entries but found {}", cells.len()),
        ));
    }
    for (value, _) in cells {
        let Primitive::String(range) = value else {
            return Err(Error::line(line.number, "merge ranges must be strings"));
        };
        scan.merges.push(MergeRange::parse(&range)?);
    }
    Ok(header_index + 1)
}

fn scan_named_ranges(lines: &[Line<'_>], mut i: usize, scan: &mut Scan) -> Result<usize> {
    let mut seen = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth < 1 {
            break;
        }
        if depth != 1 {
            return Err(Error::line(
                line.number,
                "namedRanges entries must be at depth 1",
            ));
        }
        let content = strip_indent(line.raw, 1)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !valid_range_name(&key) {
            return Err(Error::line(
                line.number,
                format!("invalid named range {key}"),
            ));
        }
        if !seen.insert(canonical_name(&key)) {
            return Err(Error::line(
                line.number,
                format!("duplicate named range {key}"),
            ));
        }
        let rest = content[key_end..].trim_start_matches(' ');
        let Some(value_text) = rest.strip_prefix(':') else {
            return Err(Error::line(line.number, "expected ':' after named range"));
        };
        let (value, _, _) = parse_value(value_text, slice_offset(line, value_text)?, line.number)?;
        let Primitive::String(target) = value else {
            return Err(Error::line(
                line.number,
                "named range targets must be quoted A1 addresses or rectangles",
            ));
        };
        scan.named_ranges.push(NamedRange::parse(&key, &target)?);
        i += 1;
    }
    Ok(i)
}

fn scan_sizes(lines: &[Line<'_>], mut i: usize, rows: bool, scan: &mut Scan) -> Result<usize> {
    let mut seen = HashSet::new();
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth < 2 {
            break;
        }
        if depth != 2 {
            return Err(Error::line(line.number, "size entries must be at depth 2"));
        }
        let content = strip_indent(line.raw, 2)?;
        let (key, key_end) = parse_key(content, line.number)?;
        if !seen.insert(key.clone()) {
            return Err(Error::line(line.number, format!("duplicate key {key}")));
        }
        let rest = content[key_end..].trim_start_matches(' ');
        let Some(value_text) = rest.strip_prefix(':') else {
            return Err(Error::line(line.number, "expected ':' after size key"));
        };
        let (value, _, _) = parse_value(value_text, slice_offset(line, value_text)?, line.number)?;
        let Primitive::Number(size) = value else {
            return Err(Error::line(line.number, "sizes must be positive numbers"));
        };
        if rows {
            let row = parse_row_key(&key).map_err(|reason| Error::line(line.number, reason))?;
            scan.row_heights.insert(row, size);
        } else {
            let column = crate::address::column_index(&key)
                .map_err(|reason| Error::line(line.number, reason))?;
            scan.column_widths.insert(column, size);
        }
        i += 1;
    }
    Ok(i)
}

fn parse_row_key(key: &str) -> std::result::Result<u32, String> {
    if key.is_empty() || key.starts_with('0') || !key.bytes().all(|b| b.is_ascii_digit()) {
        return Err("row keys must be positive integers without leading zeroes".into());
    }
    let row: u32 = key
        .parse()
        .map_err(|_| "row number is too large".to_string())?;
    if !(1..=crate::address::MAX_ROW).contains(&row) {
        return Err(format!(
            "row must be between 1 and {}",
            crate::address::MAX_ROW
        ));
    }
    Ok(row)
}

fn skip_subtree(lines: &[Line<'_>], mut i: usize, parent_depth: usize) -> Result<usize> {
    while i < lines.len() {
        let line = &lines[i];
        if is_ignorable(line.raw) {
            i += 1;
            continue;
        }
        let depth = indent_depth(line)?;
        if depth <= parent_depth {
            break;
        }
        i += 1;
    }
    Ok(i)
}

fn validate_schema(decoded: &Value, scanned: &Scan, source_len: usize) -> Result<Sheet> {
    let object = decoded
        .as_object()
        .ok_or_else(|| Error::new("document", "sheet must be a TOON object"))?;
    let version_number = match object.get("version") {
        Some(Value::Number(n)) if n.as_u64() == Some(1) || n.as_f64() == Some(1.0) => 1,
        Some(Value::Number(n)) if n.as_u64() == Some(2) || n.as_f64() == Some(2.0) => 2,
        Some(Value::Number(n)) => {
            return Err(Error::new(
                "version",
                format!("unsupported version {n}; refusing to rewrite"),
            ));
        }
        Some(other) => {
            return Err(Error::new(
                "version",
                format!("version must be the number 1 or 2, found {other}"),
            ));
        }
        None => return Err(Error::new("version", "missing version")),
    };
    for key in object.keys() {
        let allowed = matches!(key.as_str(), "version" | "data" | "formulas" | "layout")
            || (version_number == 2 && key == "namedRanges");
        if !allowed {
            return Err(Error::new(key, format!("unknown top-level field {key}")));
        }
    }
    if let Some((Primitive::Number(n), line)) = &scanned.version {
        if *n != f64::from(version_number) {
            return Err(Error::line(
                *line,
                format!("unsupported version {n}; refusing to rewrite"),
            ));
        }
    } else {
        return Err(Error::new("version", "missing version"));
    }
    if version_number == 1 && (scanned.seen_names || object.contains_key("namedRanges")) {
        return Err(Error::new(
            "namedRanges",
            "named ranges require Offish Sheet v2",
        ));
    }

    let mut occupied: BTreeMap<Address, ScannedCell> = BTreeMap::new();
    for cell in &scanned.cells {
        if occupied.contains_key(&cell.address) {
            return Err(Error::address(
                cell.address.to_a1(),
                format!(
                    "address is defined more than once, including line {}",
                    cell.line
                ),
            ));
        }
        occupied.insert(
            cell.address,
            ScannedCell {
                address: cell.address,
                kind: cell.kind.clone(),
                span: cell.span,
                line: cell.line,
            },
        );
    }

    cross_check_decoded(decoded, &occupied)?;

    let merges = decoded_merges(decoded)?;
    if merges != scanned.merges {
        // Compare as parsed ranges; decoder order should match source order.
        if merges.len() != scanned.merges.len()
            || merges
                .iter()
                .zip(scanned.merges.iter())
                .any(|(a, b)| a != b)
        {
            return Err(Error::new(
                "layout.merges",
                "scanner and decoder disagree on merge ranges",
            ));
        }
    }
    for (i, merge) in merges.iter().enumerate() {
        for other in merges.iter().skip(i + 1) {
            if merge.overlaps(*other) {
                return Err(Error::new(
                    format!("{}:{}", merge.start.to_a1(), merge.end.to_a1()),
                    "overlapping merge ranges",
                ));
            }
        }
        for address in occupied.keys() {
            if merge.contains(*address) && *address != merge.start {
                return Err(Error::address(
                    address.to_a1(),
                    format!(
                        "merge {}:{} occupies a non-anchor cell",
                        merge.start.to_a1(),
                        merge.end.to_a1()
                    ),
                ));
            }
        }
    }

    if let Some(layout) = decoded.get("layout") {
        let Some(object) = layout.as_object() else {
            return Err(Error::new("layout", "layout must be an object"));
        };
        for key in object.keys() {
            let allowed = matches!(key.as_str(), "merges" | "styles")
                || (version_number == 2 && matches!(key.as_str(), "rowHeights" | "columnWidths"));
            if !allowed {
                return Err(Error::new(
                    format!("layout.{key}"),
                    format!("unknown layout field {key}"),
                ));
            }
        }
    }
    let (row_heights, column_widths) = decoded_sizes(decoded, version_number)?;
    if row_heights != scanned.row_heights || column_widths != scanned.column_widths {
        return Err(Error::new(
            "layout",
            "scanner and decoder disagree on axis sizes",
        ));
    }
    let named_ranges = decoded_named_ranges(decoded, version_number)?;
    if named_ranges.len() != scanned.named_ranges.len()
        || named_ranges
            .iter()
            .zip(scanned.named_ranges.iter())
            .any(|(a, b)| canonical_name(&a.name) != canonical_name(&b.name) || a.range != b.range)
    {
        return Err(Error::new(
            "namedRanges",
            "scanner and decoder disagree on named ranges",
        ));
    }

    let styles = decoded
        .get("layout")
        .and_then(|layout| layout.get("styles"))
        .cloned()
        .unwrap_or(Value::Object(Default::default()));

    let cells = occupied
        .into_iter()
        .map(|(address, cell)| {
            (
                address,
                Cell {
                    address,
                    kind: cell.kind,
                    span: cell.span,
                },
            )
        })
        .collect();

    Ok(Sheet {
        holes: scanned.holes.clone(),
        source_len,
        version: version_number,
        cells,
        merges,
        styles,
        named_ranges,
        row_heights,
        column_widths,
    })
}

fn decoded_named_ranges(decoded: &Value, version: u32) -> Result<Vec<NamedRange>> {
    let Some(names) = decoded.get("namedRanges") else {
        return Ok(Vec::new());
    };
    if version < 2 {
        return Err(Error::new(
            "namedRanges",
            "named ranges require Offish Sheet v2",
        ));
    }
    let Some(object) = names.as_object() else {
        return Err(Error::new("namedRanges", "namedRanges must be an object"));
    };
    let mut seen = HashSet::new();
    let mut ranges = Vec::new();
    for (name, value) in object {
        if !seen.insert(canonical_name(name)) {
            return Err(Error::new(name, "duplicate named range"));
        }
        let target = value
            .as_str()
            .ok_or_else(|| Error::new(name, "named range targets must be strings"))?;
        ranges.push(NamedRange::parse(name, target)?);
    }
    Ok(ranges)
}

fn decoded_sizes(
    decoded: &Value,
    version: u32,
) -> Result<(BTreeMap<u32, f64>, BTreeMap<u32, f64>)> {
    let mut rows = BTreeMap::new();
    let mut columns = BTreeMap::new();
    let Some(layout) = decoded.get("layout") else {
        return Ok((rows, columns));
    };
    if let Some(heights) = layout.get("rowHeights") {
        if version < 2 {
            return Err(Error::new(
                "layout.rowHeights",
                "axis sizes require Offish Sheet v2",
            ));
        }
        let object = heights
            .as_object()
            .ok_or_else(|| Error::new("layout.rowHeights", "rowHeights must be an object"))?;
        for (key, value) in object {
            let row = parse_row_key(key).map_err(|reason| Error::new(key, reason))?;
            let size = size_value(value, "layout.rowHeights")?;
            rows.insert(row, size);
        }
    }
    if let Some(widths) = layout.get("columnWidths") {
        if version < 2 {
            return Err(Error::new(
                "layout.columnWidths",
                "axis sizes require Offish Sheet v2",
            ));
        }
        let object = widths
            .as_object()
            .ok_or_else(|| Error::new("layout.columnWidths", "columnWidths must be an object"))?;
        for (key, value) in object {
            let column =
                crate::address::column_index(key).map_err(|reason| Error::new(key, reason))?;
            let size = size_value(value, "layout.columnWidths")?;
            columns.insert(column, size);
        }
    }
    Ok((rows, columns))
}

fn size_value(value: &Value, location: &str) -> Result<f64> {
    let size = value
        .as_f64()
        .ok_or_else(|| Error::new(location, "sizes must be positive numbers"))?;
    if !size.is_finite() || size <= 0.0 {
        return Err(Error::new(
            location,
            "sizes must be positive finite numbers",
        ));
    }
    Ok(size)
}

fn decoded_merges(decoded: &Value) -> Result<Vec<MergeRange>> {
    let Some(layout) = decoded.get("layout") else {
        return Ok(Vec::new());
    };
    let Some(merges) = layout.get("merges") else {
        return Ok(Vec::new());
    };
    let Some(items) = merges.as_array() else {
        return Err(Error::new("layout.merges", "merges must be an array"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or_else(|| Error::new("layout.merges", "merge ranges must be strings"))
                .and_then(MergeRange::parse)
        })
        .collect()
}

fn cross_check_decoded(decoded: &Value, occupied: &BTreeMap<Address, ScannedCell>) -> Result<()> {
    let mut expected: BTreeMap<Address, CellKind> = BTreeMap::new();
    if let Some(data) = decoded.get("data") {
        let object = data
            .as_object()
            .ok_or_else(|| Error::new("data", "data must be an object"))?;
        for (key, value) in object {
            if let Ok(address) = Address::parse(key) {
                if let Some(kind) = decoded_data_kind(address, value)? {
                    expected.insert(address, kind);
                }
                continue;
            }
            let rows = value
                .as_array()
                .ok_or_else(|| Error::new(key, "named data blocks must be tabular arrays"))?;
            for row in rows {
                let row_obj = row
                    .as_object()
                    .ok_or_else(|| Error::new(key, "table rows must be objects"))?;
                let row_number = row_obj
                    .get("row")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| Error::new(key, "table row field must be a positive integer"))?;
                for (column_name, cell) in row_obj {
                    if column_name == "row" {
                        continue;
                    }
                    if cell.is_null() {
                        continue;
                    }
                    let column = crate::address::column_index(column_name).map_err(|reason| {
                        Error::new(key, format!("invalid table column {column_name}: {reason}"))
                    })?;
                    let address = Address::new(column, row_number as u32)?;
                    let kind = decoded_data_kind(address, cell)?.ok_or_else(|| {
                        Error::address(address.to_a1(), "table cell could not be typed")
                    })?;
                    if expected.insert(address, kind).is_some() {
                        return Err(Error::address(
                            address.to_a1(),
                            "address is defined more than once",
                        ));
                    }
                }
            }
        }
    }
    if let Some(formulas) = decoded.get("formulas") {
        let object = formulas
            .as_object()
            .ok_or_else(|| Error::new("formulas", "formulas must be an object"))?;
        for (key, value) in object {
            let address = Address::parse(key)?;
            let formula = value
                .as_str()
                .ok_or_else(|| Error::address(address.to_a1(), "formula values must be strings"))?;

            if expected
                .insert(address, CellKind::Formula(formula.to_string()))
                .is_some()
            {
                return Err(Error::address(
                    address.to_a1(),
                    "address is defined more than once",
                ));
            }
        }
    }
    if expected.len() != occupied.len() {
        return Err(Error::new(
            "document",
            "scanner and decoder disagree on populated cells",
        ));
    }
    for (address, kind) in expected {
        let scanned = occupied
            .get(&address)
            .ok_or_else(|| Error::address(address.to_a1(), "scanner missed a decoded cell"))?;
        if !kinds_equal(&kind, &scanned.kind) {
            return Err(Error::address(
                address.to_a1(),
                "scanner and decoder disagree on cell value",
            ));
        }
    }
    Ok(())
}

fn decoded_data_kind(address: Address, value: &Value) -> Result<Option<CellKind>> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(CellKind::Data(DataValue::Text(s.clone())))),
        Value::Number(n) => {
            let number = n
                .as_f64()
                .ok_or_else(|| Error::address(address.to_a1(), "number is not finite"))?;
            if !number.is_finite() {
                return Err(Error::address(address.to_a1(), "numbers must be finite"));
            }
            Ok(Some(CellKind::Data(DataValue::Number(number))))
        }
        Value::Bool(_) => Err(Error::address(
            address.to_a1(),
            "boolean cell values are outside the supported subset",
        )),
        _ => Err(Error::address(
            address.to_a1(),
            "cell values must be strings, numbers or table nulls",
        )),
    }
}

fn data_kind(address: Address, value: Primitive) -> Result<CellKind> {
    match value {
        Primitive::String(s) => Ok(CellKind::Data(DataValue::Text(s))),
        Primitive::Number(n) => Ok(CellKind::Data(DataValue::Number(n))),
        Primitive::Null => Err(Error::address(
            address.to_a1(),
            "standalone null is not a populated cell; omit the address or use a table null",
        )),
        Primitive::Bool(_) => Err(Error::address(
            address.to_a1(),
            "boolean cell values are outside the supported subset",
        )),
    }
}

fn kinds_equal(left: &CellKind, right: &CellKind) -> bool {
    match (left, right) {
        (CellKind::Formula(a), CellKind::Formula(b)) => a == b,
        (CellKind::Data(DataValue::Text(a)), CellKind::Data(DataValue::Text(b))) => a == b,
        (CellKind::Data(DataValue::Number(a)), CellKind::Data(DataValue::Number(b))) => a == b,
        _ => false,
    }
}

fn split_lines(source: &str) -> Result<Vec<Line<'_>>> {
    let mut lines = Vec::new();
    let bytes = source.as_bytes();
    let mut start = 0;
    if source.starts_with('\u{feff}') {
        start = '\u{feff}'.len_utf8();
    }
    let mut number = 1;
    let mut i = start;
    while i <= bytes.len() {
        if i == bytes.len() {
            if start < bytes.len() || source.is_empty() || number == 1 {
                let raw = &source[start..];
                if !(raw.is_empty() && !lines.is_empty()) {
                    lines.push(Line { number, start, raw });
                }
            }
            break;
        }
        if bytes[i] == b'\n' {
            let mut end = i;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(Line {
                number,
                start,
                raw: &source[start..end],
            });
            number += 1;
            i += 1;
            start = i;
            continue;
        }
        i += 1;
    }
    Ok(lines)
}

fn indent_depth(line: &Line<'_>) -> Result<usize> {
    let mut spaces = 0;
    for b in line.raw.bytes() {
        match b {
            b' ' => spaces += 1,
            b'\t' => {
                return Err(Error::line(
                    line.number,
                    "tabs are not allowed in indentation",
                ));
            }
            _ => break,
        }
    }
    if spaces % INDENT != 0 {
        return Err(Error::line(
            line.number,
            "indentation must be a multiple of 2 spaces",
        ));
    }
    Ok(spaces / INDENT)
}

fn strip_indent(raw: &str, depth: usize) -> Result<&str> {
    let prefix = depth * INDENT;
    if raw.len() < prefix || !raw.as_bytes()[..prefix].iter().all(|b| *b == b' ') {
        return Err(Error::new("indent", "invalid indentation"));
    }
    Ok(raw[prefix..].trim_end_matches(' '))
}

fn slice_offset(line: &Line<'_>, slice: &str) -> Result<usize> {
    let raw_start = line.raw.as_ptr() as usize;
    let slice_start = slice.as_ptr() as usize;
    let raw_end = raw_start + line.raw.len();
    if slice_start < raw_start || slice_start + slice.len() > raw_end {
        return Err(Error::line(
            line.number,
            "source slice is not inside the original line",
        ));
    }
    Ok(line.start + (slice_start - raw_start))
}

fn is_blank(raw: &str) -> bool {
    raw.chars().all(|c| c == ' ')
}

fn is_comment(raw: &str) -> bool {
    raw.trim_start_matches(' ').starts_with('#') && !raw.starts_with('\t')
}

fn is_ignorable(raw: &str) -> bool {
    is_blank(raw) || is_comment(raw)
}
