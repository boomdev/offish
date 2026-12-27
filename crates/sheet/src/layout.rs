use serde_json::Value;

use crate::Draft;
use crate::address::{Address, MergeRange, column_name};
use crate::error::{Error, Result};
use crate::parse::Sheet;
use crate::source::{ensure_v2, newline, section, upsert_block};
use crate::token::parse_key;

pub const DEFAULT_ROW_HEIGHT: f64 = 28.0;
pub const DEFAULT_COLUMN_WIDTH: f64 = 114.0;
pub const MIN_ROW_HEIGHT: f64 = 16.0;
pub const MAX_ROW_HEIGHT: f64 = 240.0;
pub const MIN_COLUMN_WIDTH: f64 = 32.0;
pub const MAX_COLUMN_WIDTH: f64 = 480.0;

#[derive(Debug, Clone, PartialEq)]
pub struct CellStyle {
    pub background: Option<String>,
    pub color: Option<String>,
    pub bold: Option<bool>,
    pub font_size: Option<f64>,
    pub align: Option<String>,
    pub number_format: Option<String>,
}

pub fn supported_style(value: &Value) -> CellStyle {
    let object = value.as_object();
    CellStyle {
        background: object
            .and_then(|item| item.get("background"))
            .and_then(Value::as_str)
            .filter(|color| valid_hex(color))
            .map(str::to_string),
        color: object
            .and_then(|item| item.get("color"))
            .and_then(Value::as_str)
            .filter(|color| valid_hex(color))
            .map(str::to_string),
        bold: object
            .and_then(|item| item.get("bold"))
            .and_then(Value::as_bool),
        font_size: object
            .and_then(|item| item.get("fontSize"))
            .and_then(Value::as_f64)
            .filter(|size| size.is_finite() && *size > 0.0 && *size <= 72.0),
        align: object
            .and_then(|item| item.get("align"))
            .and_then(Value::as_str)
            .filter(|align| matches!(*align, "left" | "center" | "right"))
            .map(str::to_string),
        number_format: object
            .and_then(|item| item.get("numberFormat"))
            .and_then(Value::as_str)
            .filter(|format| safe_number_format(format))
            .map(str::to_string),
    }
}

pub fn valid_hex(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

pub fn safe_number_format(format: &str) -> bool {
    matches!(
        format,
        "0" | "0.00" | "0.0" | "#,##0" | "#,##0.00" | "yyyy-mm-dd" | "YYYY-MM-DD"
    )
}

pub fn format_display(value: &str, number: Option<f64>, format: Option<&str>) -> String {
    let Some(format) = format else {
        return value.to_string();
    };
    let Some(number) = number else {
        return value.to_string();
    };
    match format {
        "0" => format!("{:.0}", number),
        "0.0" => format!("{:.1}", number),
        "0.00" => format!("{:.2}", number),
        "#,##0" => format_grouped(number, 0),
        "#,##0.00" => format_grouped(number, 2),
        "yyyy-mm-dd" | "YYYY-MM-DD" => serial_to_iso(number).unwrap_or_else(|| value.to_string()),
        _ => value.to_string(),
    }
}

fn format_grouped(number: f64, decimals: usize) -> String {
    let formatted = format!("{number:.decimals$}");
    let (sign, rest) = formatted
        .strip_prefix('-')
        .map(|value| ("-", value))
        .unwrap_or(("", formatted.as_str()));
    let (whole, frac) = rest.split_once('.').unwrap_or((rest, ""));
    let mut grouped = String::new();
    for (i, ch) in whole.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let whole: String = grouped.chars().rev().collect();
    if decimals == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{frac}")
    }
}

/// Excel serial dates use 1899-12-30 as day 0 in the 1900 system, matching IronCalc.
pub fn serial_to_iso(serial: f64) -> Option<String> {
    if !serial.is_finite() {
        return None;
    }
    if serial < 1.0 || serial > 2_958_465.0 {
        return None;
    }
    let days = serial.trunc() as i64;
    chrono_like(days)
}

fn chrono_like(serial: i64) -> Option<String> {
    // Excel serial 25569 represents 1970-01-01.
    civil_from_unix(serial - 25569)
}

fn civil_from_unix(unix_days: i64) -> Option<String> {
    // Algorithm from Howard Hinnant.
    let z = unix_days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    if !(1..=9999).contains(&y) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

pub fn iso_to_serial(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = text[0..4].parse().ok()?;
    let month: u32 = text[5..7].parse().ok()?;
    let day: u32 = text[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let unix = unix_from_civil(year, month, day)?;
    Some((unix + 25569) as f64)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

fn unix_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp as u64 + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe as i64 - 719468)
}

pub fn clamp_row_height(size: f64) -> Result<f64> {
    if !size.is_finite() {
        return Err(Error::new("layout.rowHeights", "row height must be finite"));
    }
    Ok(size.clamp(MIN_ROW_HEIGHT, MAX_ROW_HEIGHT))
}

pub fn clamp_column_width(size: f64) -> Result<f64> {
    if !size.is_finite() {
        return Err(Error::new(
            "layout.columnWidths",
            "column width must be finite",
        ));
    }
    Ok(size.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH))
}

impl Draft {
    pub(crate) fn merge_cells(&self, range: MergeRange) -> Result<Self> {
        if range.start == range.end {
            return Err(Error::new("merge", "select more than one cell to merge"));
        }
        let mut merges = self.sheet().merges.clone();
        if merges.iter().any(|existing| existing.overlaps(range)) {
            return Err(Error::new("merge", "unmerge the existing cells first"));
        }
        if let Some(address) = self
            .sheet()
            .cells
            .keys()
            .find(|&&address| range.contains(address) && address != range.start)
        {
            return Err(Error::address(
                address.to_a1(),
                "clear this cell before merging",
            ));
        }
        merges.push(range);
        self.reopen(write_merges(self.source(), &merges))
    }

    pub(crate) fn unmerge_cells(&self, range: MergeRange) -> Result<Self> {
        let mut merges = self.sheet().merges.clone();
        merges.retain(|merge| !merge.overlaps(range));
        if merges.len() == self.sheet().merges.len() {
            return Ok(self.clone());
        }
        self.reopen(write_merges(self.source(), &merges))
    }

    pub fn resized(&self, axis: &str, index: u32, size: f64) -> Result<Self> {
        let source = ensure_v2(self.source())?;
        let draft = if source == self.source() {
            self.clone()
        } else {
            self.reopen(source)?
        };
        let mut rows = draft.sheet().row_heights.clone();
        let mut columns = draft.sheet().column_widths.clone();
        match axis {
            "row" => {
                Address::new(1, index)?;
                let size = clamp_row_height(size)?;
                if (size - DEFAULT_ROW_HEIGHT).abs() < 0.5 {
                    rows.remove(&index);
                } else {
                    rows.insert(index, size);
                }
            }
            "column" => {
                Address::new(index, 1)?;
                let size = clamp_column_width(size)?;
                if (size - DEFAULT_COLUMN_WIDTH).abs() < 0.5 {
                    columns.remove(&index);
                } else {
                    columns.insert(index, size);
                }
            }
            _ => return Err(Error::new(axis, "axis must be row or column")),
        }
        let next = write_layout(draft.source(), draft.sheet(), &rows, &columns)?;
        draft.reopen(next)
    }
}

pub(crate) fn write_merges(source: &str, merges: &[MergeRange]) -> String {
    let nl = newline(source);
    let values = merges
        .iter()
        .map(|range| format!("\"{}:{}\"", range.start.to_a1(), range.end.to_a1()))
        .collect::<Vec<_>>()
        .join(",");
    let mut next = source.to_string();
    if let Some((_, body, end)) = section(source, "layout") {
        let mut offset = body;
        let mut found = false;
        for line in source[body..end].split_inclusive('\n') {
            let content = line.trim_end_matches(['\r', '\n']);
            if let Some(field) = content.strip_prefix("  ")
                && !field.starts_with(' ')
                && let Ok((key, key_end)) = parse_key(field, 1)
                && key == "merges"
            {
                if merges.is_empty() {
                    next.replace_range(offset..offset + line.len(), "");
                } else {
                    next.replace_range(
                        offset + 2 + key_end..offset + content.trim_end_matches(' ').len(),
                        &format!("[{}]: {values}", merges.len()),
                    );
                }
                found = true;
                break;
            }
            offset += line.len();
        }
        if !found && !merges.is_empty() {
            crate::source::insert(
                &mut next,
                body,
                &format!("  merges[{}]: {values}", merges.len()),
                nl,
            );
        }
    } else if !merges.is_empty() {
        let offset = source.len();
        crate::source::insert(
            &mut next,
            offset,
            &format!("layout:{nl}  merges[{}]: {values}", merges.len()),
            nl,
        );
    }
    if !source.ends_with('\n') && next.ends_with(nl) {
        next.truncate(next.len() - nl.len());
    }
    next
}

fn write_layout(
    source: &str,
    sheet: &Sheet,
    rows: &std::collections::BTreeMap<u32, f64>,
    columns: &std::collections::BTreeMap<u32, f64>,
) -> Result<String> {
    let nl = newline(source);
    let mut lines = Vec::new();
    if !sheet.merges.is_empty() {
        let merges = sheet
            .merges
            .iter()
            .map(|range| format!("\"{}:{}\"", range.start.to_a1(), range.end.to_a1()))
            .collect::<Vec<_>>()
            .join(",");
        lines.push(format!("  merges[{}]: {merges}", sheet.merges.len()));
    }
    if !rows.is_empty() {
        lines.push("  rowHeights:".into());
        for (row, size) in rows {
            lines.push(format!("    {row}: {size}"));
        }
    }
    if !columns.is_empty() {
        lines.push("  columnWidths:".into());
        for (column, size) in columns {
            lines.push(format!("    {}: {size}", column_name(*column)));
        }
    }
    if sheet
        .styles
        .as_object()
        .is_some_and(|object| !object.is_empty())
    {
        lines.push("  styles:".into());
        if let Some((_, body, end)) = section(source, "layout") {
            let layout = &source[body..end];
            if let Some(styles_at) = layout.find("\n  styles:") {
                let styles = layout[styles_at + 1..].trim_end_matches(['\r', '\n']);
                for line in styles.lines().skip(1) {
                    lines.push(line.trim_end_matches('\r').to_string());
                }
            }
        }
    }
    let mut next = upsert_block(source, "layout", &lines, &[])?;
    if !source.ends_with('\n') {
        next = next.trim_end_matches(['\r', '\n']).to_string();
        if source.contains("\r\n") {
            // keep original ending policy of edited_batch
        }
        let _ = nl;
    }
    Ok(next)
}
