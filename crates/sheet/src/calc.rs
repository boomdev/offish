use std::collections::{BTreeMap, BTreeSet};

use ironcalc_base::Model;
use ironcalc_base::cell::CellValue;
use ironcalc_base::types::CellType;

use crate::address::Address;
use crate::error::{Error, Result};
use crate::formula::{file_links, validate_formula_with};
use crate::names::validate_link_path;
use crate::parse::{CellKind, DataValue, Sheet};

#[derive(Debug, Clone, PartialEq)]
pub enum Computed {
    Empty,
    Text(String),
    Number(f64),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Calculation {
    pub values: BTreeMap<Address, Computed>,
}

impl Calculation {
    pub fn get(&self, address: &str) -> Result<&Computed> {
        let address = Address::parse(address)?;
        self.values
            .get(&address)
            .ok_or_else(|| Error::address(address.to_a1(), "no calculated value for this address"))
    }

    pub fn number(&self, address: &str) -> Result<f64> {
        match self.get(address)? {
            Computed::Number(n) => Ok(*n),
            other => Err(Error::address(
                address,
                format!("expected a number, found {other:?}"),
            )),
        }
    }

    /// Missing addresses are reported as empty, matching an unoccupied cell.
    pub fn value_or_empty(&self, address: &str) -> Result<Computed> {
        let address = Address::parse(address)?;
        Ok(self
            .values
            .get(&address)
            .cloned()
            .unwrap_or(Computed::Empty))
    }

    pub fn display(&self, address: &str) -> Result<String> {
        Ok(match self.get(address)? {
            Computed::Empty => String::new(),
            Computed::Text(s) | Computed::Error(s) => s.clone(),
            Computed::Number(n) => format_number(*n),
        })
    }
}

pub const MAX_LINK_FILES: usize = 32;
pub const MAX_LINK_DEPTH: usize = 8;
pub const MAX_LINK_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct LinkedSheet {
    pub path: String,
    pub sheet: Sheet,
}

pub fn calculate(sheet: &Sheet) -> Result<Calculation> {
    calculate_linked(sheet, &[])
}

pub fn calculate_linked(sheet: &Sheet, links: &[LinkedSheet]) -> Result<Calculation> {
    calculate_linked_at(sheet, links, None)
}

pub fn calculate_linked_at(
    sheet: &Sheet,
    links: &[LinkedSheet],
    identity: Option<&str>,
) -> Result<Calculation> {
    if links.len() > MAX_LINK_FILES {
        return Err(Error::new("links", "too many linked worksheets"));
    }
    let mut model = Model::new_empty("Sheet", "en", "UTC", "en")
        .map_err(|reason| Error::new("ironcalc", reason))?;
    let mut names = BTreeMap::new();
    if let Some(path) = identity {
        names.insert(path.to_string(), ("Sheet".into(), sheet));
    }
    for (index, link) in links.iter().enumerate() {
        if validate_link_path(&link.path).is_err() {
            continue;
        }
        let ident = format!("L{index}");
        model
            .add_sheet(&ident)
            .map_err(|reason| Error::new(&link.path, reason))?;
        names.insert(link.path.clone(), (ident, &link.sheet));
    }
    let cycles = cyclic_paths(sheet, links, identity);
    for (index, link) in links.iter().enumerate() {
        if names.get(&link.path).is_none() {
            continue;
        }
        fill_sheet(&mut model, (index + 1) as u32, &link.sheet, &names, &cycles)?;
    }
    fill_sheet(&mut model, 0, sheet, &names, &cycles)?;
    model.evaluate();

    let mut values = BTreeMap::new();
    for cell in sheet.cells.values() {
        let row = cell.address.row as i32;
        let column = cell.address.column as i32;
        let formatted = model
            .get_formatted_cell_value(0, row, column)
            .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
        let raw = model
            .get_cell_value_by_index(0, row, column)
            .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
        let cell_type = model
            .get_cell_type(0, row, column)
            .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
        let computed = if cell_type == CellType::ErrorValue {
            Computed::Error(formatted)
        } else {
            match raw {
                CellValue::None => Computed::Empty,
                CellValue::String(text) => Computed::Text(text),
                CellValue::Number(number) => Computed::Number(number),
                CellValue::Boolean(flag) => {
                    Computed::Text(if flag { "TRUE".into() } else { "FALSE".into() })
                }
            }
        };
        values.insert(cell.address, computed);
    }
    Ok(Calculation { values })
}

fn fill_sheet(
    model: &mut Model,
    index: u32,
    sheet: &Sheet,
    links: &BTreeMap<String, (String, &Sheet)>,
    cycles: &BTreeSet<String>,
) -> Result<()> {
    for cell in sheet.cells.values() {
        let row = cell.address.row as i32;
        let column = cell.address.column as i32;
        match &cell.kind {
            CellKind::Data(DataValue::Text(text)) => {
                model
                    .update_cell_with_text(index, row, column, text)
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
            CellKind::Data(DataValue::Number(number)) => {
                model
                    .update_cell_with_number(index, row, column, *number)
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
            CellKind::Formula(formula) => {
                let safe =
                    engine_formula(cell.address.to_a1().as_str(), formula, sheet, links, cycles);
                model
                    .update_cell_with_formula(index, row, column, safe)
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
        }
    }
    Ok(())
}

fn engine_formula(
    address: &str,
    formula: &str,
    sheet: &Sheet,
    links: &BTreeMap<String, (String, &Sheet)>,
    cycles: &BTreeSet<String>,
) -> String {
    if validate_formula_with(address, formula, sheet.features()).is_err() {
        return "=#NAME?".into();
    }
    let rewritten = expand_names(formula, sheet);
    rewrite_qualified(&rewritten, links, cycles)
}

fn rewrite_qualified(
    formula: &str,
    links: &BTreeMap<String, (String, &Sheet)>,
    cycles: &BTreeSet<String>,
) -> String {
    let scan = crate::formula::scan_formula_tolerant(formula);
    let mut replacements = Vec::new();
    for item in &scan.refs {
        use crate::formula::RefTarget;
        let (cell, reference_end) = match item {
            RefTarget::Cell(cell) => (cell, cell.end),
            RefTarget::Range {
                start, span_end, ..
            } => (start, *span_end),
            RefTarget::LinkedName {
                qualifier,
                end,
                file,
                name,
            } => {
                let replacement = if cycles.contains(file) {
                    "#CIRC!".into()
                } else if let Some((id, sheet)) = links.get(file)
                    && let Some(named) = sheet.named_range(name)
                {
                    format!("{id}!{}", named.target())
                } else {
                    "#REF!".into()
                };
                replacements.push((*qualifier, *end, replacement));
                continue;
            }
            _ => continue,
        };
        let Some(path) = &cell.file else {
            continue;
        };
        let Some((start, end)) = qualifier_span(formula, cell.start) else {
            continue;
        };
        if validate_link_path(path).is_err() || !links.contains_key(path) {
            replacements.push((start, reference_end, "#REF!".into()));
            continue;
        }
        if cycles.contains(path) {
            replacements.push((start, reference_end, "#CIRC!".into()));
            continue;
        }
        replacements.push((start, end, format!("{}!", links[path].0)));
    }
    replacements.sort_by_key(|item| item.0);
    let mut out = String::new();
    let mut cursor = 0;
    for (start, end, value) in replacements {
        if start < cursor {
            continue;
        }
        out.push_str(&formula[cursor..start]);
        out.push_str(&value);
        cursor = end;
    }
    out.push_str(&formula[cursor..]);
    out
}

fn qualifier_span(formula: &str, address_start: usize) -> Option<(usize, usize)> {
    let bytes = formula.as_bytes();
    let mut i = address_start;
    while i > 0 && bytes[i - 1] == b' ' {
        i -= 1;
    }
    if i == 0 || bytes[i - 1] != b'!' {
        return None;
    }
    let bang = i - 1;
    let mut j = bang;
    while j > 0 && bytes[j - 1] == b' ' {
        j -= 1;
    }
    if j == 0 || bytes[j - 1] != b'\'' {
        return None;
    }
    let mut k = j - 1;
    while k > 0 {
        k -= 1;
        if bytes[k] == b'\'' {
            if k > 0 && bytes[k - 1] == b'\'' {
                k -= 1;
                continue;
            }
            return Some((k, bang + 1));
        }
    }
    None
}

fn cyclic_paths(sheet: &Sheet, links: &[LinkedSheet], identity: Option<&str>) -> BTreeSet<String> {
    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let root = identity.unwrap_or("").to_string();
    graph.insert(root.clone(), collect_link_paths(sheet));
    for link in links {
        graph.insert(link.path.clone(), collect_link_paths(&link.sheet));
    }
    let mut cyclic = BTreeSet::new();
    for start in graph.keys() {
        if reaches_self(&graph, start) {
            cyclic.insert(start.clone());
        }
    }
    cyclic
}

fn reaches_self(graph: &BTreeMap<String, Vec<String>>, start: &str) -> bool {
    let mut stack = graph.get(start).cloned().unwrap_or_default();
    let mut seen = BTreeSet::new();
    while let Some(node) = stack.pop() {
        if node == start {
            return true;
        }
        if !seen.insert(node.clone()) {
            continue;
        }
        if let Some(next) = graph.get(&node) {
            stack.extend(next.iter().cloned());
        }
    }
    false
}

fn expand_names(formula: &str, sheet: &Sheet) -> String {
    crate::formula::rewrite_formula(
        formula,
        |cell| Some(cell.clone()),
        |name| {
            sheet.named_range(name).map(|named| {
                if named.range.start == named.range.end {
                    named.range.start.to_a1()
                } else {
                    format!("{}:{}", named.range.start.to_a1(), named.range.end.to_a1())
                }
            })
        },
    )
    .unwrap_or_else(|_| formula.to_string())
}

pub fn collect_link_paths(sheet: &Sheet) -> Vec<String> {
    if sheet.version < 2 {
        return Vec::new();
    }
    let mut paths = BTreeSet::new();
    for cell in sheet.cells.values() {
        if let CellKind::Formula(formula) = &cell.kind {
            if validate_formula_with(&cell.address.to_a1(), formula, sheet.features()).is_err() {
                continue;
            }
            for path in file_links(formula) {
                if validate_link_path(&path).is_ok() {
                    paths.insert(path);
                }
            }
        }
    }
    paths.into_iter().collect()
}

fn format_number(n: f64) -> String {
    n.to_string()
}
