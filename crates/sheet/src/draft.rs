use std::fs;
use std::path::Path;

use crate::calc::{Calculation, calculate};
use crate::error::{Error, Result};
use crate::parse::{CellKind, DataValue, Sheet, parse_sheet};
use crate::token::{Primitive, encode_primitive};

#[derive(Debug, Clone, PartialEq)]
pub enum CellEdit {
    Data(DataValue),
    Formula(String),
}

#[derive(Debug, Clone)]
pub struct Draft {
    source: String,
    sheet: Sheet,
    calculated: Calculation,
    links: Vec<crate::calc::LinkedSheet>,
    identity: Option<String>,
}

impl Draft {
    pub fn from_source(source: impl Into<String>) -> Result<Self> {
        let source = source.into();
        let sheet = parse_sheet(&source)?;
        let calculated = calculate(&sheet)?;
        Ok(Self {
            source,
            sheet,
            calculated,
            links: Vec::new(),
            identity: None,
        })
    }

    pub fn desktop(source: String) -> Result<Self> {
        Self::desktop_linked(source, &[])
    }

    pub fn desktop_linked(source: String, links: &[crate::calc::LinkedSheet]) -> Result<Self> {
        Self::desktop_linked_at(source, links, None)
    }

    pub fn desktop_linked_at(
        source: String,
        links: &[crate::calc::LinkedSheet],
        identity: Option<String>,
    ) -> Result<Self> {
        let sheet = crate::parse_document(&source)?;
        let calculated = crate::calc::calculate_linked_at(&sheet, links, identity.as_deref())?;
        Ok(Self {
            source,
            sheet,
            calculated,
            links: links.to_vec(),
            identity,
        })
    }

    pub fn links(&self) -> &[crate::calc::LinkedSheet] {
        &self.links
    }

    pub fn identity(&self) -> Option<&str> {
        self.identity.as_deref()
    }

    pub fn reopen(&self, source: String) -> Result<Self> {
        Self::desktop_linked_at(source, &self.links, self.identity.clone())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let source = std::str::from_utf8(bytes)
            .map_err(|_| Error::new("document", "sheet must be valid UTF-8"))?;
        Self::from_source(source.to_string())
    }

    pub fn open_path(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).map_err(|err| {
            Error::new(
                path.display().to_string(),
                format!("failed to read file: {err}"),
            )
        })?;
        Self::from_bytes(&bytes)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        fs::write(path, self.source.as_bytes()).map_err(|err| {
            Error::new(
                path.display().to_string(),
                format!("failed to write file: {err}"),
            )
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    pub fn calculated(&self) -> &Calculation {
        &self.calculated
    }

    /// Apply a typed edit against the captured draft bytes.
    ///
    /// Stale or invalid edits leave the draft untouched.
    pub fn replace(&mut self, expected_source: &str, address: &str, edit: CellEdit) -> Result<()> {
        if expected_source != self.source {
            return Err(Error::new(
                address,
                "stale edit: draft bytes changed since the edit was captured",
            ));
        }
        let cell = self.sheet.cell(address)?;
        match (&cell.kind, &edit) {
            (CellKind::Data(_), CellEdit::Data(_))
            | (CellKind::Formula(_), CellEdit::Formula(_)) => {}
            (CellKind::Data(_), CellEdit::Formula(_)) => {
                return Err(Error::address(
                    address,
                    "cannot replace a data cell with a formula in this experiment",
                ));
            }
            (CellKind::Formula(_), CellEdit::Data(_)) => {
                return Err(Error::address(
                    address,
                    "cannot replace a formula cell with a data value in this experiment",
                ));
            }
        }
        if edit_matches(&cell.kind, &edit) {
            return Ok(());
        }
        if let CellEdit::Formula(formula) = &edit {
            crate::formula::validate_formula(address, formula)?;
        }
        if let CellEdit::Data(DataValue::Number(n)) = &edit
            && !n.is_finite()
        {
            return Err(Error::address(address, "numbers must be finite"));
        }
        let replacement = encode_edit(&edit)?;
        let span = cell.span;
        let prefix = checked_slice(&self.source, 0, span.start, address)?;
        let current = checked_slice(&self.source, span.start, span.end, address)?;
        let suffix = checked_slice(&self.source, span.end, self.source.len(), address)?;
        if current.is_empty() && span.start != span.end {
            return Err(Error::address(address, "stored value span is out of date"));
        }
        let mut candidate =
            String::with_capacity(self.source.len() - (span.end - span.start) + replacement.len());
        candidate.push_str(prefix);
        candidate.push_str(&replacement);
        candidate.push_str(suffix);

        let sheet = parse_sheet(&candidate)?;
        validate_edit_result(
            &self.sheet,
            &self.source,
            &sheet,
            &candidate,
            address,
            &edit,
        )?;
        let calculated = calculate(&sheet)?;
        self.source = candidate;
        self.sheet = sheet;
        self.calculated = calculated;
        Ok(())
    }
}

fn checked_slice<'a>(source: &'a str, start: usize, end: usize, address: &str) -> Result<&'a str> {
    source.get(start..end).ok_or_else(|| {
        Error::address(
            address,
            "value span is not a valid UTF-8 range in the current draft",
        )
    })
}

fn validate_edit_result(
    before: &Sheet,
    before_source: &str,
    after: &Sheet,
    after_source: &str,
    address: &str,
    edit: &CellEdit,
) -> Result<()> {
    let target = after.cell(address)?;
    if !edit_matches(&target.kind, edit) {
        return Err(Error::address(
            address,
            "reparsed target does not hold the requested typed value",
        ));
    }
    if before.cells.len() != after.cells.len() {
        return Err(Error::address(
            address,
            "edit changed the set of populated source cells",
        ));
    }
    let target_address = target.address;
    for (cell_address, old) in &before.cells {
        if *cell_address == target_address {
            continue;
        }
        let new = after.cells.get(cell_address).ok_or_else(|| {
            Error::address(
                cell_address.to_a1(),
                "edit removed an unrelated source cell definition",
            )
        })?;
        if old.kind != new.kind {
            return Err(Error::address(
                cell_address.to_a1(),
                "edit changed an unrelated source cell definition",
            ));
        }
        let old_token = checked_slice(before_source, old.span.start, old.span.end, address)?;
        let new_token = checked_slice(after_source, new.span.start, new.span.end, address)?;
        if old_token != new_token {
            return Err(Error::address(
                cell_address.to_a1(),
                "edit changed unrelated source bytes for another cell",
            ));
        }
    }
    Ok(())
}

pub(crate) fn edit_matches(kind: &CellKind, edit: &CellEdit) -> bool {
    match (kind, edit) {
        (CellKind::Formula(current), CellEdit::Formula(next)) => current == next,
        (CellKind::Data(DataValue::Text(current)), CellEdit::Data(DataValue::Text(next))) => {
            current == next
        }
        (CellKind::Data(DataValue::Number(current)), CellEdit::Data(DataValue::Number(next))) => {
            current == next
        }
        _ => false,
    }
}

pub(crate) fn encode_edit(edit: &CellEdit) -> Result<String> {
    match edit {
        CellEdit::Formula(formula) => {
            let encoded = encode_primitive(&Primitive::String(formula.clone()))?;
            if encoded.starts_with('"') {
                Ok(encoded)
            } else {
                Ok(format!("\"{encoded}\""))
            }
        }
        CellEdit::Data(DataValue::Text(text)) => encode_primitive(&Primitive::String(text.clone())),
        CellEdit::Data(DataValue::Number(number)) => encode_primitive(&Primitive::Number(*number)),
    }
}
