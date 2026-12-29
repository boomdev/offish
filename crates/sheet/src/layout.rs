use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

use crate::Draft;
use crate::address::{Address, MergeRange, column_name};
use crate::error::{Error, Result};
use crate::source::{ensure_v2, fields, insert, newline, section};
use crate::token::{Primitive, parse_key, parse_value};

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

/// Project only style properties that the desktop can safely render.
pub fn style_properties(value: &Value) -> Map<String, Value> {
    let style = supported_style(value);
    [
        ("background", style.background.map(Value::from)),
        ("color", style.color.map(Value::from)),
        ("bold", style.bold.map(Value::from)),
        ("fontSize", style.font_size.map(Value::from)),
        ("align", style.align.map(Value::from)),
        ("numberFormat", style.number_format.map(Value::from)),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value)))
    .collect()
}

pub fn valid_hex(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

pub fn safe_number_format(format: &str) -> bool {
    decimal_format(format).is_some() || matches!(format, "yyyy-mm-dd" | "YYYY-MM-DD")
}

fn decimal_format(format: &str) -> Option<(bool, usize)> {
    let (whole, fraction) = match format.split_once('.') {
        Some((whole, fraction))
            if (1..=12).contains(&fraction.len()) && fraction.bytes().all(|byte| byte == b'0') =>
        {
            (whole, fraction.len())
        }
        Some(_) => return None,
        None => (format, 0),
    };
    match whole {
        "0" => Some((false, fraction)),
        "#,##0" => Some((true, fraction)),
        _ => None,
    }
}

pub fn format_display(value: &str, number: Option<f64>, format: Option<&str>) -> String {
    let Some(format) = format else {
        return value.to_string();
    };
    let Some(number) = number.filter(|number| number.is_finite()) else {
        return value.to_string();
    };
    match decimal_format(format) {
        Some((true, decimals)) => format_grouped(number, decimals),
        Some((false, decimals)) => format!("{number:.decimals$}"),
        None if matches!(format, "yyyy-mm-dd" | "YYYY-MM-DD") => {
            serial_to_iso(number).unwrap_or_else(|| value.to_string())
        }
        None => value.to_string(),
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
    /// Apply allowlisted display properties while retaining any unrelated source and styles.
    pub fn styled_source(&self, patches: &BTreeMap<Address, Map<String, Value>>) -> Result<String> {
        self.patch_styles(patches, false)
    }

    pub(crate) fn style_range(
        &self,
        range: MergeRange,
        style: &Map<String, Value>,
    ) -> Result<Self> {
        let width = range.end.column - range.start.column + 1;
        let height = range.end.row - range.start.row + 1;
        if u64::from(width) * u64::from(height) > 4096 {
            return Err(Error::new("style", "select no more than 4096 cells"));
        }
        let mut patches = BTreeMap::new();
        for row in range.start.row..=range.end.row {
            for column in range.start.column..=range.end.column {
                let address = Address { row, column };
                let anchor = self
                    .sheet()
                    .merges
                    .iter()
                    .find(|merge| merge.contains(address))
                    .map_or(address, |merge| merge.start);
                patches.entry(anchor).or_insert_with(|| style.clone());
            }
        }
        self.reopen(self.patch_styles(&patches, true)?)
    }

    fn patch_styles(
        &self,
        patches: &BTreeMap<Address, Map<String, Value>>,
        resets: bool,
    ) -> Result<String> {
        if patches.is_empty() {
            return Ok(self.source().to_owned());
        }
        let mut styles = match &self.sheet().styles {
            Value::Object(styles) => styles.clone(),
            Value::String(empty) if empty.is_empty() => Map::new(),
            _ => return Err(Error::new("layout.styles", "expected a styles object")),
        };
        let mut changed = BTreeSet::new();
        for (address, patch) in patches {
            Address::new(address.column, address.row)?;
            let address = address.to_a1();
            let supported = style_properties(&Value::Object(patch.clone()));
            if patch.is_empty()
                || patch.iter().any(|(key, value)| {
                    !supported.contains_key(key)
                        && !(resets
                            && value.is_null()
                            && matches!(
                                key.as_str(),
                                "background"
                                    | "color"
                                    | "bold"
                                    | "fontSize"
                                    | "align"
                                    | "numberFormat"
                            ))
                })
            {
                return Err(Error::address(
                    address,
                    "invalid or unsupported display style",
                ));
            }
            let Some(current) = styles
                .entry(address.clone())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
            else {
                return Err(Error::address(
                    address,
                    "existing cell style must be an object",
                ));
            };
            for (key, value) in patch {
                if value.is_null() {
                    if current.remove(key).is_some() {
                        changed.insert(address.clone());
                    }
                } else if current.get(key) != Some(value) {
                    current.insert(key.clone(), value.clone());
                    changed.insert(address.clone());
                }
            }
            if current.is_empty() && changed.contains(&address) {
                styles.remove(&address);
            }
        }
        if changed.is_empty() {
            return Ok(self.source().to_owned());
        }
        write_style_source(self, styles, &changed)
    }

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
        let (field, key, saved, default) = match axis {
            "row" => {
                Address::new(1, index)?;
                (
                    "rowHeights",
                    index.to_string(),
                    clamp_row_height(size)?,
                    DEFAULT_ROW_HEIGHT,
                )
            }
            "column" => {
                Address::new(index, 1)?;
                (
                    "columnWidths",
                    column_name(index),
                    clamp_column_width(size)?,
                    DEFAULT_COLUMN_WIDTH,
                )
            }
            _ => return Err(Error::new(axis, "axis must be row or column")),
        };
        let source = ensure_v2(self.source())?;
        let size = ((saved - default).abs() >= 0.5).then_some(saved);
        let candidate = write_axis_size(source, field, &key, size)?;
        if candidate == self.source() {
            Ok(self.clone())
        } else {
            self.reopen(candidate)
        }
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

fn write_axis_size(mut source: String, axis: &str, key: &str, size: Option<f64>) -> Result<String> {
    let nl = newline(&source);
    let had_final_newline = source.ends_with('\n');
    if let Some((header, body, end)) = section(&source, "layout") {
        let layout = fields(&source, body..end, 2);
        if let Some(axis_field) = layout.iter().find(|field| field.key == axis) {
            let entries = fields(&source, axis_field.body(), 4);
            match (entries.iter().find(|entry| entry.key == key), size) {
                (Some(entry), Some(size)) => {
                    let start = entry.value_start;
                    let raw = source[start..entry.header_end].trim_end_matches(['\r', '\n']);
                    let (old, token, _) = parse_value(raw, start, 1)?;
                    if old != Primitive::Number(size) {
                        source.replace_range(token.start..token.end, &size.to_string());
                    }
                }
                (Some(entry), None) => {
                    source.replace_range(entry.start..entry.end, "");
                    if entries.len() == 1 {
                        source.replace_range(axis_field.start..axis_field.header_end, "");
                        if layout.len() == 1 {
                            source.replace_range(header..body, "");
                        }
                    }
                }
                (None, Some(size)) => {
                    insert(
                        &mut source,
                        axis_field.header_end,
                        &format!("    {key}: {size}"),
                        nl,
                    );
                }
                (None, None) => {}
            }
        } else if let Some(size) = size {
            insert(
                &mut source,
                body,
                &format!("  {axis}:{nl}    {key}: {size}"),
                nl,
            );
        }
    } else if let Some(size) = size {
        let offset = source.len();
        insert(
            &mut source,
            offset,
            &format!("layout:{nl}  {axis}:{nl}    {key}: {size}"),
            nl,
        );
    }
    if !had_final_newline && source.ends_with(nl) {
        source.truncate(source.len() - nl.len());
    }
    Ok(source)
}

pub(crate) fn write_styles(
    draft: &Draft,
    styles: Map<String, Value>,
    changed: &BTreeSet<String>,
) -> Result<Draft> {
    draft.reopen(write_style_source(draft, styles, changed)?)
}

fn write_style_source(
    draft: &Draft,
    styles: Map<String, Value>,
    changed: &BTreeSet<String>,
) -> Result<String> {
    let source = draft.source();
    let nl = newline(source);
    let mut patches = Vec::new();
    let layout = section(source, "layout");
    let styles_field = layout.and_then(|(_, body, end)| {
        fields(source, body..end, 2)
            .into_iter()
            .find(|field| field.key == "styles")
    });
    let existing = styles_field
        .as_ref()
        .map(|field| {
            fields(source, field.body(), 4)
                .into_iter()
                .map(|field| (field.key.clone(), field))
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    let original = draft.sheet().styles.as_object();
    let mut additions = String::new();
    for address in changed {
        let desired = styles.get(address).and_then(Value::as_object);
        let Some(field) = existing.get(address) else {
            if let Some(desired) = desired {
                additions.push_str(&format!("    {address}:{nl}"));
                for (key, value) in desired {
                    additions.push_str(&format!("      {key}: {}{nl}", encode_style_value(value)));
                }
            }
            continue;
        };
        let Some(desired) = desired else {
            patches.push((field.start..field.end, String::new()));
            continue;
        };
        let old = original
            .and_then(|styles| styles.get(address))
            .and_then(Value::as_object);
        let mut new_properties = String::new();
        let properties = fields(source, field.body(), 6);
        for property in &properties {
            let previous = old.and_then(|object| object.get(&property.key));
            let next = desired.get(&property.key);
            if previous == next {
                continue;
            }
            if let Some(value) = next {
                let raw = source[property.value_start..property.header_end]
                    .trim_end_matches(['\r', '\n']);
                if let Ok((_, token, _)) = crate::token::parse_value(raw, property.value_start, 1) {
                    patches.push((token.start..token.end, encode_style_value(value)));
                } else {
                    // A supported property can replace a previously inert nested value.
                    patches.push((
                        property.value_start..property.end,
                        format!(" {}{nl}", encode_style_value(value)),
                    ));
                }
            } else {
                patches.push((property.start..property.end, String::new()));
            }
        }
        for (key, value) in desired {
            if !properties.iter().any(|property| property.key == *key) {
                new_properties.push_str(&format!("      {key}: {}{nl}", encode_style_value(value)));
            }
        }
        if !new_properties.is_empty() {
            patches.push((field.end..field.end, new_properties));
        }
    }
    if !additions.is_empty() {
        let offset = if let Some(field) = &styles_field {
            field.end
        } else {
            additions.insert_str(0, &format!("  styles:{nl}"));
            if let Some((_, _, end)) = layout {
                end
            } else {
                additions.insert_str(0, &format!("layout:{nl}"));
                source.len()
            }
        };
        patches.push((offset..offset, additions));
    }
    // Stable ordering puts new properties before new address blocks at the same offset.
    let mut next = String::with_capacity(source.len());
    let mut offset = 0;
    patches.sort_by_key(|(span, _)| (span.start, span.end));
    for (span, replacement) in patches {
        next.push_str(&source[offset..span.start]);
        if span.is_empty() && span.start == source.len() && !next.ends_with('\n') {
            next.push_str(nl);
        }
        next.push_str(&replacement);
        offset = span.end;
    }
    next.push_str(&source[offset..]);
    if !source.ends_with('\n') {
        next.truncate(next.trim_end_matches(['\r', '\n']).len());
    }
    Ok(next)
}

fn encode_style_value(value: &Value) -> String {
    // All incoming display properties are validated primitives. JSON strings share the TOON
    // escapes used by those properties (hex colors, alignment and number format patterns).
    value.to_string()
}
