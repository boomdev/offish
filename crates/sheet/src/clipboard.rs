use serde_json::{Value, json};

use crate::address::{Address, MergeRange};
use crate::error::{Error, Result};
use crate::formula::translate_formula;
use crate::layout::supported_style;
use crate::parse::{CellKind, DataValue};
use crate::{CellEdit, Draft, grid_input};
use std::collections::BTreeMap;

pub const CLIPBOARD_LIMIT: usize = 8 * 1024 * 1024;
pub const CLIPBOARD_VERSION: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct ClipboardPayload {
    pub text: String,
    pub html: Option<String>,
    pub offish: Option<String>,
}

impl ClipboardPayload {
    pub fn from_value(value: &Value) -> Self {
        Self {
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            html: value
                .get("html")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string),
            offish: value.get("offish").and_then(|item| {
                if item.is_null() {
                    None
                } else if item.is_string() {
                    item.as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_string)
                } else {
                    Some(item.to_string())
                }
            }),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "text": self.text,
            "html": self.html,
            "offish": self.offish,
        })
    }
}

#[derive(Debug, Clone)]
struct OffishClip {
    version: u32,
    origin: Origin,
    rows: Vec<Vec<ClipCell>>,
}

#[derive(Debug, Clone)]
struct Origin {
    row: u32,
    column: u32,
}

#[derive(Debug, Clone, Default)]
struct ClipCell {
    kind: String,
    input: String,
    value: String,
    formula: Option<String>,
    style: Option<Value>,
    reset_style: bool,
    empty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteMode {
    All,
    Values,
    Formulas,
    Format,
}

impl PasteMode {
    pub fn parse(mode: &str) -> Result<Self> {
        match mode {
            "all" => Ok(Self::All),
            "values" => Ok(Self::Values),
            "formulas" => Ok(Self::Formulas),
            "format" => Ok(Self::Format),
            _ => Err(Error::new(mode, "unknown paste mode")),
        }
    }
}

pub const MAX_COPY_CELLS: u64 = 100_000;

pub fn copy_range(draft: &Draft, range: &str) -> Result<ClipboardPayload> {
    let area = parse_rect(range)?;
    let width = u64::from(area.end.column - area.start.column + 1);
    let height = u64::from(area.end.row - area.start.row + 1);
    if width.saturating_mul(height) > MAX_COPY_CELLS {
        return Err(Error::new(range, "copy range is too large"));
    }
    let mut estimated = 0usize;
    for row in area.start.row..=area.end.row {
        for column in area.start.column..=area.end.column {
            let address = Address { column, row };
            estimated = estimated.saturating_add(
                draft
                    .calculated()
                    .display(&address.to_a1())
                    .unwrap_or_default()
                    .len()
                    + 8,
            );
            if estimated > CLIPBOARD_LIMIT {
                return Err(Error::new(range, "copy payload is too large"));
            }
        }
    }
    let mut rows = Vec::new();
    let mut tsv = Vec::new();
    let mut html_rows = Vec::new();
    for row in area.start.row..=area.end.row {
        let mut clip_row = Vec::new();
        let mut tsv_row = Vec::new();
        let mut html_cells = Vec::new();
        for column in area.start.column..=area.end.column {
            let address = Address { column, row };
            let cell = draft.sheet().cells.get(&address);
            let display = draft
                .calculated()
                .display(&address.to_a1())
                .unwrap_or_default();
            tsv_row.push(quote_tsv(&display));
            html_cells.push(format!("<td>{}</td>", escape_html(&display)));
            clip_row.push(match cell {
                Some(cell) => ClipCell {
                    kind: match cell.kind {
                        CellKind::Formula(_) => "formula".into(),
                        CellKind::Data(DataValue::Number(_)) => "number".into(),
                        CellKind::Data(DataValue::Text(_)) => "text".into(),
                    },
                    input: cell.kind.input(),
                    value: display,
                    formula: match &cell.kind {
                        CellKind::Formula(formula) => Some(formula.clone()),
                        _ => None,
                    },
                    style: draft.sheet().styles.get(address.to_a1()).cloned(),
                    reset_style: draft.sheet().styles.get(address.to_a1()).is_none(),
                    empty: false,
                },
                None => ClipCell {
                    kind: "blank".into(),
                    empty: true,
                    style: draft.sheet().styles.get(address.to_a1()).cloned(),
                    reset_style: draft.sheet().styles.get(address.to_a1()).is_none(),
                    ..ClipCell::default()
                },
            });
        }
        tsv.push(tsv_row.join("\t"));
        html_rows.push(format!("<tr>{}</tr>", html_cells.join("")));
        rows.push(clip_row);
    }
    let offish = json!({
        "offishSheetClipboard": CLIPBOARD_VERSION,
        "origin": {"row": area.start.row, "column": area.start.column},
        "rows": rows.iter().map(|row| {
            row.iter().map(|cell| json!({
                "kind": cell.kind,
                "input": cell.input,
                "value": cell.value,
                "formula": cell.formula,
                "style": cell.style,
                "resetStyle": cell.reset_style,
                "empty": cell.empty,
            })).collect::<Vec<_>>()
        }).collect::<Vec<_>>(),
    });
    let payload = ClipboardPayload {
        text: tsv.join("\n"),
        html: Some(format!("<table>{}</table>", html_rows.join(""))),
        offish: Some(offish.to_string()),
    };
    let size = payload.text.len()
        + payload.html.as_ref().map(String::len).unwrap_or(0)
        + payload.offish.as_ref().map(String::len).unwrap_or(0);
    if size > CLIPBOARD_LIMIT {
        return Err(Error::new(range, "copy payload is too large"));
    }
    Ok(payload)
}

pub fn paste_writes_file_links(mode: PasteMode, payload: &ClipboardPayload) -> Result<bool> {
    if matches!(mode, PasteMode::Values | PasteMode::Format) {
        return Ok(false);
    }
    let grid = decode_payload(payload)?;
    for row in &grid.rows {
        for cell in row {
            if let Some(formula) = cell
                .formula
                .as_deref()
                .filter(|formula| formula.starts_with('='))
                && !crate::formula::file_links(formula).is_empty()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn quote_tsv(value: &str) -> String {
    if value.contains(['\t', '\n', '\r', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn paste_range(
    draft: &Draft,
    origin: &str,
    mode: PasteMode,
    payload: &ClipboardPayload,
) -> Result<Draft> {
    if payload.text.len()
        + payload.html.as_ref().map(String::len).unwrap_or(0)
        + payload.offish.as_ref().map(String::len).unwrap_or(0)
        > CLIPBOARD_LIMIT
    {
        return Err(Error::new("clipboard", "clipboard payload is too large"));
    }
    let start = Address::parse(origin)?;
    let grid = decode_payload(payload)?;
    if grid.rows.is_empty() || grid.rows.iter().any(Vec::is_empty) {
        return Err(Error::new("clipboard", "clipboard has no cells"));
    }
    let height = grid.rows.len() as u32;
    let width = grid.rows[0].len() as u32;
    if grid.rows.iter().any(|row| row.len() as u32 != width) {
        return Err(Error::new(
            "clipboard",
            "clipboard rows have different widths",
        ));
    }
    let end = Address::new(start.column + width - 1, start.row + height - 1)
        .map_err(|_| Error::new(origin, "paste would overflow the worksheet"))?;
    reject_merges(draft, start, end)?;
    match mode {
        PasteMode::Format => paste_format(draft, start, &grid),
        PasteMode::Formulas => paste_formulas(draft, start, &grid),
        PasteMode::Values => paste_values(draft, start, &grid, false),
        PasteMode::All => paste_values(draft, start, &grid, true),
    }
}

struct Grid {
    origin: Option<Origin>,
    rows: Vec<Vec<ClipCell>>,
    rich: bool,
}

fn decode_payload(payload: &ClipboardPayload) -> Result<Grid> {
    if let Some(raw) = payload.offish.as_deref().filter(|text| !text.is_empty()) {
        let clip = parse_offish(raw)?;
        if clip.version != CLIPBOARD_VERSION {
            return Err(Error::new(
                "clipboard",
                "unsupported Offish clipboard version",
            ));
        }
        return Ok(Grid {
            origin: Some(clip.origin),
            rows: clip.rows,
            rich: true,
        });
    }
    if let Some(html) = payload
        .html
        .as_deref()
        .filter(|text| looks_like_table(text))
    {
        return parse_html_table(html);
    }
    parse_tsv(&payload.text)
}

fn parse_offish(raw: &str) -> Result<OffishClip> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|_| Error::new("clipboard", "Offish clipboard data is invalid"))?;
    let version = value
        .get("offishSheetClipboard")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let origin = Origin {
        row: value
            .pointer("/origin/row")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
        column: value
            .pointer("/origin/column")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
    };
    let mut rows = Vec::new();
    for row in value
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::new("clipboard", "Offish clipboard data is invalid"))?
    {
        let mut cells = Vec::new();
        for cell in row
            .as_array()
            .ok_or_else(|| Error::new("clipboard", "Offish clipboard data is invalid"))?
        {
            cells.push(ClipCell {
                kind: cell
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("text")
                    .to_string(),
                input: cell
                    .get("input")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                value: cell
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                formula: cell
                    .get("formula")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                style: cell.get("style").cloned().filter(|item| !item.is_null()),
                reset_style: cell
                    .get("resetStyle")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| cell.get("style").is_some_and(Value::is_null)),
                empty: cell.get("empty").and_then(Value::as_bool).unwrap_or(false),
            });
        }
        rows.push(cells);
    }
    Ok(OffishClip {
        version,
        origin,
        rows,
    })
}

fn parse_html_style(css: &str) -> Option<Value> {
    let mut style = serde_json::Map::new();
    for part in css.split(';') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "font-weight" if value.eq_ignore_ascii_case("bold") || value == "700" => {
                style.insert("bold".into(), Value::Bool(true));
            }
            "font-weight" if value.eq_ignore_ascii_case("normal") || value == "400" => {
                style.insert("bold".into(), Value::Bool(false));
            }
            "color" if crate::layout::valid_hex(value) => {
                style.insert("color".into(), Value::String(value.to_ascii_uppercase()));
            }
            "background" | "background-color" if crate::layout::valid_hex(value) => {
                style.insert(
                    "background".into(),
                    Value::String(value.to_ascii_uppercase()),
                );
            }
            "text-align" if matches!(value, "left" | "center" | "right") => {
                style.insert("align".into(), Value::String(value.into()));
            }
            _ => {}
        }
    }
    if style.is_empty() {
        None
    } else {
        Some(Value::Object(style))
    }
}

fn html_attr<'a>(mut attributes: &'a str, name: &str) -> Option<&'a str> {
    loop {
        attributes = attributes.trim_start();
        let end = attributes
            .find(|ch: char| ch.is_ascii_whitespace() || ch == '=')
            .unwrap_or(attributes.len());
        if end == 0 {
            return None;
        }
        let key = &attributes[..end];
        attributes = attributes[end..].trim_start();
        let mut value = "";
        if let Some(after_equals) = attributes.strip_prefix('=') {
            let rest = after_equals.trim_start();
            if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
                let rest = &rest[1..];
                let end = rest.find(quote)?;
                value = &rest[..end];
                attributes = &rest[end + 1..];
            } else {
                let end = rest
                    .find(|ch: char| ch.is_ascii_whitespace())
                    .unwrap_or(rest.len());
                value = &rest[..end];
                attributes = &rest[end..];
            }
        }
        if key.eq_ignore_ascii_case(name) {
            return Some(value);
        }
    }
}

fn looks_like_table(html: &str) -> bool {
    html.to_ascii_lowercase().contains("<table")
}

fn parse_tsv(text: &str) -> Result<Grid> {
    if text.is_empty() {
        return Err(Error::new("clipboard", "clipboard is empty"));
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            '\t' if !quoted => {
                row.push(plain_cell(&field));
                field.clear();
            }
            '\n' if !quoted => {
                row.push(plain_cell(&field));
                field.clear();
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            _ => field.push(ch),
        }
    }
    if quoted {
        return Err(Error::new(
            "clipboard",
            "unterminated quoted clipboard field",
        ));
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(plain_cell(&field));
        rows.push(row);
    }
    Ok(Grid {
        origin: None,
        rows,
        rich: false,
    })
}

fn plain_cell(text: &str) -> ClipCell {
    ClipCell {
        kind: "text".into(),
        input: text.to_string(),
        value: text.to_string(),
        empty: false,
        ..ClipCell::default()
    }
}

fn parse_html_table(html: &str) -> Result<Grid> {
    let lower = html.to_ascii_lowercase();
    if lower.contains("<script") || lower.contains("javascript:") || lower.contains("<iframe") {
        return Err(Error::new(
            "clipboard",
            "clipboard HTML contains active content",
        ));
    }
    let mut tags = html_tags(html);
    if !tags.any(|tag| tag.name.eq_ignore_ascii_case("table") && !tag.closing) {
        return Err(Error::new("clipboard", "clipboard HTML has no table"));
    }
    let mut rows = Vec::new();
    let mut row = None::<Vec<ClipCell>>;
    let mut cell = None::<HtmlTag<'_>>;
    for tag in tags {
        if tag.name.eq_ignore_ascii_case("table") && !tag.closing {
            return Err(Error::new(
                "clipboard",
                "nested clipboard tables are unsupported",
            ));
        }
        let is_cell = tag.name.eq_ignore_ascii_case("td") || tag.name.eq_ignore_ascii_case("th");
        let ends_row =
            tag.name.eq_ignore_ascii_case("tr") || tag.name.eq_ignore_ascii_case("table");
        if let Some(open) = cell
            && ((is_cell && (!tag.closing || tag.name.eq_ignore_ascii_case(open.name))) || ends_row)
        {
            row.get_or_insert_with(Vec::new)
                .push(html_cell(open.attributes, &html[open.end..tag.start]));
            cell = None;
        }
        if ends_row {
            if let Some(cells) = row.take().filter(|cells| !cells.is_empty()) {
                rows.push(cells);
            }
            if tag.name.eq_ignore_ascii_case("table") {
                break;
            }
            if !tag.closing {
                row = Some(Vec::new());
            }
        } else if is_cell && !tag.closing && row.is_some() {
            cell = Some(tag);
        }
    }
    if rows.is_empty() {
        return Err(Error::new("clipboard", "clipboard HTML has no table cells"));
    }
    let rich = rows.iter().flatten().any(|cell| {
        cell.formula.is_some() || cell.style.is_some() || cell.reset_style || cell.kind != "auto"
    });
    Ok(Grid {
        origin: None,
        rows,
        rich,
    })
}

fn html_cell(attributes: &str, body: &str) -> ClipCell {
    let text = decode_html_text(body);
    let excel_number =
        html_attr(attributes, "x:num").filter(|s| s.parse::<f64>().is_ok_and(f64::is_finite));
    let kind = html_attr(attributes, "data-kind").unwrap_or_else(|| {
        if html_attr(attributes, "x:str").is_some() {
            "text"
        } else if excel_number.is_some() {
            "number"
        } else {
            "auto"
        }
    });
    let formula = html_attr(attributes, "x:fmla")
        .or_else(|| html_attr(attributes, "data-formula"))
        .map(|formula| {
            let formula = html_unescape(formula);
            if formula.starts_with('=') {
                formula
            } else {
                format!("={formula}")
            }
        });
    let empty = html_attr(attributes, "data-empty") == Some("true")
        || (text.is_empty() && kind != "text" && formula.is_none());
    ClipCell {
        input: formula.clone().unwrap_or_else(|| text.clone()),
        value: if kind == "number" {
            excel_number.map(str::to_string).unwrap_or(text)
        } else {
            text
        },
        kind: kind.into(),
        formula,
        style: html_attr(attributes, "style").and_then(parse_html_style),
        reset_style: html_attr(attributes, "data-reset-style") == Some("true"),
        empty,
    }
}

#[derive(Clone, Copy)]
struct HtmlTag<'a> {
    name: &'a str,
    attributes: &'a str,
    closing: bool,
    start: usize,
    end: usize,
}

/// Read tags from the inert clipboard fragment, keeping quoted attribute contents together.
fn html_tags(html: &str) -> impl Iterator<Item = HtmlTag<'_>> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        loop {
            let start = cursor + html[cursor..].find('<')?;
            let rest = &html[start + 1..];
            if let Some(comment) = rest.strip_prefix("!--") {
                cursor = start + 4 + comment.find("-->")? + 3;
                return Some(HtmlTag {
                    name: "",
                    attributes: "",
                    closing: false,
                    start,
                    end: cursor,
                });
            }
            let closing = rest.starts_with('/');
            let tag = rest.strip_prefix('/').unwrap_or(rest);
            let name_len = tag
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b':'))
                .count();
            if name_len == 0 || !tag.as_bytes()[0].is_ascii_alphabetic() {
                cursor = start + 1;
                continue;
            }
            let attributes = &tag[name_len..];
            let mut quote = None;
            let end = attributes.bytes().position(|byte| {
                if let Some(open) = quote {
                    if byte == open {
                        quote = None;
                    }
                } else if matches!(byte, b'"' | b'\'') {
                    quote = Some(byte);
                } else if byte == b'>' {
                    return true;
                }
                false
            })?;
            cursor = start + 1 + usize::from(closing) + name_len + end + 1;
            return Some(HtmlTag {
                name: &tag[..name_len],
                attributes: &attributes[..end],
                closing,
                start,
                end: cursor,
            });
        }
    })
}

fn decode_html_text(html: &str) -> String {
    let mut text = String::new();
    let mut offset = 0;
    for tag in html_tags(html) {
        text.push_str(&html[offset..tag.start]);
        if !tag.closing && tag.name.eq_ignore_ascii_case("br") {
            text.push('\n');
        }
        offset = tag.end;
    }
    text.push_str(&html[offset..]);
    html_unescape(&text)
}

fn html_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn parse_rect(text: &str) -> Result<MergeRange> {
    if text.contains(':') {
        MergeRange::parse(text)
    } else {
        let address = Address::parse(text)?;
        Ok(MergeRange {
            start: address,
            end: address,
        })
    }
}

fn reject_merges(draft: &Draft, start: Address, end: Address) -> Result<()> {
    let area = MergeRange { start, end };
    for merge in &draft.sheet().merges {
        if merge.overlaps(area) && (merge.start != start || merge.end != end) {
            return Err(Error::new(
                format!("{}:{}", merge.start.to_a1(), merge.end.to_a1()),
                "paste cannot split or cover a merge",
            ));
        }
    }
    Ok(())
}

fn paste_values(draft: &Draft, start: Address, grid: &Grid, all: bool) -> Result<Draft> {
    let mut edits = BTreeMap::new();
    for (y, row) in grid.rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            let address = Address {
                column: start.column + x as u32,
                row: start.row + y as u32,
            };
            let edit = if cell.empty {
                None
            } else if all {
                if let Some(formula) = cell
                    .formula
                    .as_deref()
                    .filter(|formula| formula.starts_with('='))
                {
                    Some(CellEdit::Formula(translate_known(
                        formula, grid, start, x, y,
                    )?))
                } else {
                    typed_value(cell, grid.rich)
                }
            } else {
                typed_value(cell, grid.rich)
            };
            edits.insert(address, edit);
        }
    }
    let next = draft.edited_batch(&edits)?;
    if all {
        apply_styles(&next, start, grid)
    } else {
        Ok(next)
    }
}

fn typed_value(cell: &ClipCell, rich: bool) -> Option<CellEdit> {
    if cell.empty {
        return None;
    }
    if rich {
        if cell.kind == "number" {
            return cell
                .value
                .parse()
                .ok()
                .map(|n| CellEdit::Data(DataValue::Number(n)))
                .or_else(|| grid_input(&cell.input));
        }
        if cell.kind == "text" {
            return Some(CellEdit::Data(DataValue::Text(cell.value.clone())));
        }
        if cell.kind == "blank" {
            return None;
        }
    }
    // Plain text: keep formula-like strings as text when ambiguous.
    if cell.value.starts_with('=') {
        return Some(CellEdit::Data(DataValue::Text(cell.value.clone())));
    }
    grid_input(&cell.value)
}

fn translate_known(
    formula: &str,
    grid: &Grid,
    start: Address,
    x: usize,
    y: usize,
) -> Result<String> {
    let Some(origin) = &grid.origin else {
        return Ok(formula.to_string());
    };
    let d_col = start.column as i32 - origin.column as i32;
    let d_row = start.row as i32 - origin.row as i32;
    let _ = (x, y);
    translate_formula(formula, d_col, d_row)
}

fn paste_formulas(draft: &Draft, start: Address, grid: &Grid) -> Result<Draft> {
    if !grid.rich {
        return Err(Error::new(
            "clipboard",
            "Formulas Only needs Offish clipboard data with verified formulas",
        ));
    }
    let mut edits = BTreeMap::new();
    let mut any = false;
    for (y, row) in grid.rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            let Some(formula) = cell
                .formula
                .as_deref()
                .filter(|formula| formula.starts_with('='))
            else {
                continue;
            };
            any = true;
            let address = Address {
                column: start.column + x as u32,
                row: start.row + y as u32,
            };
            edits.insert(
                address,
                Some(CellEdit::Formula(translate_known(
                    formula, grid, start, x, y,
                )?)),
            );
        }
    }
    if !any {
        return Err(Error::new(
            "clipboard",
            "Formulas Only found no verified formulas",
        ));
    }
    draft.edited_batch(&edits)
}

fn paste_format(draft: &Draft, start: Address, grid: &Grid) -> Result<Draft> {
    if grid
        .rows
        .iter()
        .flatten()
        .all(|cell| cell.style.is_none() && !cell.reset_style)
    {
        return Err(Error::new(
            "clipboard",
            "Format Only needs supported style information",
        ));
    }
    apply_styles(draft, start, grid)
}

fn apply_styles(draft: &Draft, start: Address, grid: &Grid) -> Result<Draft> {
    let mut styles = draft
        .sheet()
        .styles
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut changed = std::collections::BTreeSet::new();
    for (y, row) in grid.rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            let address = Address {
                column: start.column + x as u32,
                row: start.row + y as u32,
            }
            .to_a1();
            let existing = styles.get(&address);
            let updated = if cell.reset_style {
                existing.and_then(reset_supported_style)
            } else if let Some(style) = &cell.style {
                merge_supported_style(existing, style)
            } else {
                continue;
            };
            if updated.as_ref() == existing {
                continue;
            }
            match updated {
                Some(next) => {
                    styles.insert(address.clone(), next);
                }
                None => {
                    styles.remove(&address);
                }
            }
            changed.insert(address);
        }
    }
    if changed.is_empty() {
        return Ok(draft.clone());
    }
    write_styles(draft, styles, &changed)
}

fn reset_supported_style(style: &Value) -> Option<Value> {
    let Some(properties) = style.as_object() else {
        return Some(style.clone());
    };
    let mut remaining = properties.clone();
    let supported = supported_style(style);
    for (key, active) in [
        ("background", supported.background.is_some()),
        ("color", supported.color.is_some()),
        ("bold", supported.bold.is_some()),
        ("fontSize", supported.font_size.is_some()),
        ("align", supported.align.is_some()),
        ("numberFormat", supported.number_format.is_some()),
    ] {
        if active {
            remaining.remove(key);
        }
    }
    (!remaining.is_empty()).then_some(Value::Object(remaining))
}

fn merge_supported_style(existing: Option<&Value>, incoming: &Value) -> Option<Value> {
    let mut object = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let supported = supported_style(incoming);
    let incoming_object = incoming.as_object();
    if incoming_object.is_some_and(|item| item.contains_key("bold")) {
        match supported.bold {
            Some(true) => {
                object.insert("bold".into(), Value::Bool(true));
            }
            _ => {
                object.remove("bold");
            }
        }
    }
    if incoming_object.is_some_and(|item| item.contains_key("color")) {
        if let Some(color) = supported.color {
            object.insert("color".into(), Value::String(color));
        }
    }
    if incoming_object.is_some_and(|item| {
        item.contains_key("background") || item.contains_key("background-color")
    }) {
        if let Some(color) = supported.background {
            object.insert("background".into(), Value::String(color));
        }
    }
    if incoming_object.is_some_and(|item| item.contains_key("align")) {
        if let Some(align) = supported.align {
            object.insert("align".into(), Value::String(align));
        }
    }
    if incoming_object.is_some_and(|item| item.contains_key("fontSize")) {
        if let Some(size) = supported.font_size {
            object.insert("fontSize".into(), serde_json::json!(size));
        }
    }
    if incoming_object.is_some_and(|item| item.contains_key("numberFormat")) {
        if let Some(format) = supported.number_format {
            object.insert("numberFormat".into(), Value::String(format));
        }
    }
    if object.is_empty() {
        None
    } else {
        Some(Value::Object(object))
    }
}

fn write_styles(
    draft: &Draft,
    styles: serde_json::Map<String, Value>,
    changed: &std::collections::BTreeSet<String>,
) -> Result<Draft> {
    use crate::source::{newline, section};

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
        .map(|field| fields(source, field.body(), 4))
        .unwrap_or_default();
    let original = draft.sheet().styles.as_object();
    let mut additions = String::new();
    for address in changed {
        let desired = styles.get(address).and_then(Value::as_object);
        let Some(field) = existing.iter().find(|field| field.key == *address) else {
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
    draft.reopen(next)
}

struct Field {
    key: String,
    start: usize,
    header_end: usize,
    value_start: usize,
    end: usize,
}

impl Field {
    fn body(&self) -> std::ops::Range<usize> {
        self.header_end..self.end
    }
}

/// Find direct keys in an already validated TOON object. Trailing trivia belongs to the enclosing
/// object, so replacing or deleting a field does not consume subsequent comments or blank lines.
fn fields(source: &str, body: std::ops::Range<usize>, indent: usize) -> Vec<Field> {
    let mut fields = Vec::<Field>::new();
    let mut offset = body.start;
    for line in source[body].split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let content = line.trim_start_matches(' ');
        if content.trim().is_empty() || content.starts_with('#') {
            continue;
        }
        let depth = line.len() - content.len();
        if depth == indent
            && let Ok((key, key_end)) = crate::token::parse_key(content, 1)
            && let Some(colon) = content[key_end..].find(':')
        {
            fields.push(Field {
                key,
                start,
                header_end: offset,
                value_start: start + indent + key_end + colon + 1,
                end: offset,
            });
        } else if depth > indent
            && let Some(field) = fields.last_mut()
        {
            field.end = offset;
        }
    }
    fields
}

fn encode_style_value(value: &Value) -> String {
    // All incoming display properties are validated primitives. JSON strings share the TOON
    // escapes used by those properties (hex colors, alignment and number format patterns).
    value.to_string()
}
