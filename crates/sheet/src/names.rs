use crate::address::{Address, MergeRange};
use crate::error::{Error, Result};

pub const MAX_NAME_LEN: usize = 255;

/// Sheet-local names: letter or underscore, then letters, digits, underscore or period.
/// Names cannot match A1 or R1C1 addresses, `TRUE`/`FALSE`, `R`/`C`, or function names.
pub fn valid_range_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if name.chars().count() > MAX_NAME_LEN {
        return false;
    }
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.') {
        return false;
    }
    if is_reserved_name(name) {
        return false;
    }
    if Address::parse(&name.to_ascii_uppercase()).is_ok() {
        return false;
    }
    if looks_like_r1c1(name) {
        return false;
    }
    true
}

pub fn is_reserved_name(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "TRUE" | "FALSE" | "SUM" | "VLOOKUP" | "R" | "C"
    )
}

fn looks_like_r1c1(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if upper == "R" || upper == "C" || upper == "RC" {
        return true;
    }
    let bytes = upper.as_bytes();
    if bytes.first() == Some(&b'R') || bytes.first() == Some(&b'C') {
        let rest = &upper[1..];
        if rest.chars().all(|ch| ch.is_ascii_digit()) && !rest.is_empty() {
            return true;
        }
    }
    false
}

pub fn canonical_name(name: &str) -> String {
    name.to_ascii_uppercase()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedRange {
    pub name: String,
    pub range: MergeRange,
}

impl NamedRange {
    pub fn parse(name: &str, target: &str) -> Result<Self> {
        if !valid_range_name(name) {
            return Err(Error::new(
                name,
                "named ranges must start with a letter or underscore and cannot be a cell address or reserved token",
            ));
        }
        let range = if target.contains(':') {
            MergeRange::parse(target)?
        } else {
            let address = Address::parse(target)?;
            MergeRange {
                start: address,
                end: address,
            }
        };
        Ok(Self {
            name: name.to_string(),
            range,
        })
    }

    pub fn target(&self) -> String {
        if self.range.start == self.range.end {
            self.range.start.to_a1()
        } else {
            format!("{}:{}", self.range.start.to_a1(), self.range.end.to_a1())
        }
    }
}

pub fn validate_link_path(path: &str) -> Result<()> {
    if path.is_empty() {
        return Err(Error::new(path, "file reference path is empty"));
    }
    if path.starts_with('/')
        || path.starts_with('\\')
        || path.contains('\\')
        || path.contains(':')
        || path.contains("://")
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(Error::new(
            path,
            "file references must be workspace-root-relative .sheet paths",
        ));
    }
    if !path.to_ascii_lowercase().ends_with(".sheet") {
        return Err(Error::new(
            path,
            "file references must identify a .sheet file",
        ));
    }
    Ok(())
}
