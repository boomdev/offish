use crate::error::{Error, Result};

pub const MAX_COLUMN: u32 = 16_384;
pub const MAX_ROW: u32 = 1_048_576;

/// Upper-case A1 address. Columns and rows are 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address {
    pub column: u32,
    pub row: u32,
}

impl Address {
    pub fn new(column: u32, row: u32) -> Result<Self> {
        if !(1..=MAX_COLUMN).contains(&column) {
            return Err(Error::new(
                format!("column {column}"),
                format!("column must be between 1 and {MAX_COLUMN}"),
            ));
        }
        if !(1..=MAX_ROW).contains(&row) {
            return Err(Error::new(
                format!("row {row}"),
                format!("row must be between 1 and {MAX_ROW}"),
            ));
        }
        Ok(Self { column, row })
    }

    pub fn parse(text: &str) -> Result<Self> {
        parse_address(text).map_err(|reason| Error::address(text, reason))
    }

    pub fn to_a1(self) -> String {
        format!("{}{}", column_name(self.column), self.row)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", column_name(self.column), self.row)
    }
}

use std::fmt;

pub fn parse_address(text: &str) -> std::result::Result<Address, String> {
    if text.is_empty() {
        return Err("empty address".into());
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_uppercase() {
        i += 1;
    }
    if i == 0 {
        return Err("address must start with an upper-case column letter".into());
    }
    if i == bytes.len() {
        return Err("address is missing a row number".into());
    }
    if !bytes[i].is_ascii_digit() {
        return Err("address must use upper-case A1 form".into());
    }
    if bytes[i] == b'0' {
        return Err("row number must not have a leading zero".into());
    }
    let mut row: u32 = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            return Err("address must use upper-case A1 form".into());
        }
        row = row
            .checked_mul(10)
            .and_then(|n| n.checked_add(u32::from(bytes[i] - b'0')))
            .ok_or_else(|| "row number is too large".to_string())?;
        i += 1;
    }
    let letters = text.bytes().take_while(u8::is_ascii_uppercase).count();
    let column = column_index(&text[..letters])?;
    Address::new(column, row).map_err(|e| e.reason)
}

pub fn column_index(name: &str) -> std::result::Result<u32, String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err("column must be upper-case letters A-XFD".into());
    }
    let mut n: u32 = 0;
    for b in name.bytes() {
        n = n
            .checked_mul(26)
            .and_then(|v| v.checked_add(u32::from(b - b'A' + 1)))
            .ok_or_else(|| "column is too large".to_string())?;
    }
    if n == 0 || n > MAX_COLUMN {
        return Err(format!("column must be between A and XFD, got {name}"));
    }
    Ok(n)
}

pub fn column_name(mut column: u32) -> String {
    let mut name = String::new();
    while column > 0 {
        let digit = (column - 1) % 26;
        name.insert(0, char::from(b'A' + digit as u8));
        column = (column - 1) / 26;
    }
    name
}

/// Inclusive A1 rectangle such as `A1:D1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeRange {
    pub start: Address,
    pub end: Address,
}

impl MergeRange {
    pub fn parse(text: &str) -> Result<Self> {
        let Some((left, right)) = text.split_once(':') else {
            return Err(Error::new(text, "merge range must use A1:B2 form"));
        };
        if right.contains(':') {
            return Err(Error::new(text, "merge range must use A1:B2 form"));
        }
        let start = Address::parse(left)?;
        let end = Address::parse(right)?;
        if start.column > end.column || start.row > end.row {
            return Err(Error::new(
                text,
                "merge range start must be the top-left cell",
            ));
        }
        Ok(Self { start, end })
    }

    pub fn contains(self, address: Address) -> bool {
        address.column >= self.start.column
            && address.column <= self.end.column
            && address.row >= self.start.row
            && address.row <= self.end.row
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.start.column <= other.end.column
            && other.start.column <= self.end.column
            && self.start.row <= other.end.row
            && other.start.row <= self.end.row
    }
}
