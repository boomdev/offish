use crate::error::{Error, Result};

/// Byte span of a value token in the original UTF-8 source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}

/// Decode a TOON value token. `base` is the absolute offset of `input[0]`.
pub fn parse_value(input: &str, base: usize, line: usize) -> Result<(Primitive, Span, usize)> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() {
        return Err(Error::line(line, "missing value"));
    }
    if bytes[i] == b'"' {
        let (value, end) = parse_quoted(input, i, line)?;
        if end < input.len() && !input[end..].chars().all(|c| c == ' ') {
            return Err(Error::line(
                line,
                "unexpected characters after quoted value",
            ));
        }
        return Ok((
            Primitive::String(value),
            Span {
                start: base + i,
                end: base + end,
            },
            end,
        ));
    }
    let start = i;
    while i < bytes.len() && bytes[i] != b' ' {
        i += 1;
    }
    let token = &input[start..i];
    if i < bytes.len() && !input[i..].chars().all(|c| c == ' ') {
        // Unquoted values may contain internal spaces; consume the rest and trim.
        let trimmed = input[start..].trim_end_matches(' ');
        let value = decode_unquoted(trimmed, line)?;
        return Ok((
            value,
            Span {
                start: base + start,
                end: base + start + trimmed.len(),
            },
            start + trimmed.len(),
        ));
    }
    let value = decode_unquoted(token, line)?;
    Ok((
        value,
        Span {
            start: base + start,
            end: base + i,
        },
        i,
    ))
}

pub fn parse_row_cells(input: &str, base: usize, line: usize) -> Result<Vec<(Primitive, Span)>> {
    let mut cells = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    loop {
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        if i >= bytes.len() {
            if cells.is_empty() {
                return Err(Error::line(line, "tabular row is empty"));
            }
            cells.push((
                Primitive::String(String::new()),
                Span {
                    start: base + i,
                    end: base + i,
                },
            ));
            return Ok(cells);
        }
        let (value, span, next) = parse_cell_token(input, i, base, line)?;
        cells.push((value, span));
        i = next;
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        if i >= bytes.len() {
            return Ok(cells);
        }
        if bytes[i] != b',' {
            return Err(Error::line(
                line,
                "tabular cells must be separated by the active comma delimiter",
            ));
        }
        i += 1;
        if i >= bytes.len() {
            return Err(Error::line(line, "trailing delimiter in tabular row"));
        }
    }
}

fn parse_cell_token(
    input: &str,
    start: usize,
    base: usize,
    line: usize,
) -> Result<(Primitive, Span, usize)> {
    let bytes = input.as_bytes();
    if bytes[start] == b'"' {
        let (value, end) = parse_quoted(input, start, line)?;
        return Ok((
            Primitive::String(value),
            Span {
                start: base + start,
                end: base + end,
            },
            end,
        ));
    }
    let mut i = start;
    while i < bytes.len() && bytes[i] != b',' {
        i += 1;
    }
    let raw = input[start..i].trim_matches(' ');
    if raw.is_empty() {
        return Ok((
            Primitive::String(String::new()),
            Span {
                start: base + start,
                end: base + start,
            },
            i,
        ));
    }
    let leading = input[start..i].len() - input[start..i].trim_start_matches(' ').len();
    let token_start = start + leading;
    let value = decode_unquoted(raw, line)?;
    Ok((
        value,
        Span {
            start: base + token_start,
            end: base + token_start + raw.len(),
        },
        i,
    ))
}

pub fn parse_key(input: &str, line: usize) -> Result<(String, usize)> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err(Error::line(line, "missing key"));
    }
    if bytes[0] == b'"' {
        let (key, end) = parse_quoted(input, 0, line)?;
        return Ok((key, end));
    }
    let mut i = 0;
    while i < bytes.len() && bytes[i] != b':' && bytes[i] != b'[' {
        i += 1;
    }
    if i == 0 {
        return Err(Error::line(line, "missing key"));
    }
    let key = input[..i].trim_end_matches(' ');
    if key.is_empty() {
        return Err(Error::line(line, "missing key"));
    }
    Ok((key.to_string(), key.len()))
}

fn parse_quoted(input: &str, start: usize, line: usize) -> Result<(String, usize)> {
    let bytes = input.as_bytes();
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Ok((out, i + 1)),
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    return Err(Error::line(line, "unterminated escape in quoted string"));
                }
                match bytes[i] {
                    b'\\' => out.push('\\'),
                    b'"' => out.push('"'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if i + 4 >= bytes.len() {
                            return Err(Error::line(line, "truncated \\u escape"));
                        }
                        let hex = &input[i + 1..i + 5];
                        let code = u32::from_str_radix(hex, 16).map_err(|_| {
                            Error::line(line, "invalid \\u escape in quoted string")
                        })?;
                        if (0xD800..=0xDFFF).contains(&code) {
                            return Err(Error::line(line, "surrogate \\u escape is not allowed"));
                        }
                        let ch = char::from_u32(code).ok_or_else(|| {
                            Error::line(line, "invalid \\u escape in quoted string")
                        })?;
                        out.push(ch);
                        i += 4;
                    }
                    _ => {
                        return Err(Error::line(line, "unsupported escape in quoted string"));
                    }
                }
                i += 1;
            }
            _ => {
                let ch = input[i..].chars().next().expect("index inside string");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    Err(Error::line(line, "unterminated quoted string"))
}

fn decode_unquoted(token: &str, line: usize) -> Result<Primitive> {
    match token {
        "null" => Ok(Primitive::Null),
        "true" => Ok(Primitive::Bool(true)),
        "false" => Ok(Primitive::Bool(false)),
        _ => {
            if is_json_number(token) {
                let number: f64 = token
                    .parse()
                    .map_err(|_| Error::line(line, format!("invalid number token {token}")))?;
                if !number.is_finite() {
                    return Err(Error::line(line, "numbers must be finite"));
                }
                Ok(Primitive::Number(number))
            } else {
                Ok(Primitive::String(token.to_string()))
            }
        }
    }
}

pub fn is_json_number(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    if bytes[0] == b'-' {
        i = 1;
        if i == bytes.len() {
            return false;
        }
    }
    if bytes[i] == b'0' {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    i == bytes.len()
}

/// Encode a replacement token using the experiment's comma-delimited quoting rules.
pub fn encode_primitive(value: &Primitive) -> Result<String> {
    match value {
        Primitive::Null => Ok("null".into()),
        Primitive::Bool(true) => Ok("true".into()),
        Primitive::Bool(false) => Ok("false".into()),
        Primitive::Number(n) => encode_number(*n),
        Primitive::String(s) => Ok(encode_string(s)),
    }
}

pub fn encode_number(n: f64) -> Result<String> {
    if !n.is_finite() {
        return Err(Error::new("number", "numbers must be finite"));
    }
    if n == 0.0 {
        return Ok("0".into());
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return Ok(format!("{}", n as i64));
    }
    let mut text = n.to_string();
    if text.contains('e') || text.contains('E') {
        text = format!("{n}");
    }
    Ok(text)
}

pub fn encode_string(value: &str) -> String {
    if needs_quotes(value) {
        let mut out = String::from("\"");
        for ch in value.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    } else {
        value.to_string()
    }
}

fn needs_quotes(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.starts_with(' ')
        || value.ends_with(' ')
        || value.starts_with('\t')
        || value.ends_with('\t')
    {
        return true;
    }
    if matches!(value, "true" | "false" | "null") {
        return true;
    }
    if is_numeric_like(value) {
        return true;
    }
    if value.starts_with('-') || value.starts_with('#') {
        return true;
    }
    value
        .chars()
        .any(|c| matches!(c, ':' | '"' | '\\' | '[' | ']' | '{' | '}' | ',') || (c as u32) < 0x20)
}

fn is_numeric_like(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac {
            return false;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp {
            return false;
        }
    }
    i == bytes.len()
}
