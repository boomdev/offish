use std::collections::BTreeMap;

use ironcalc_base::Model;
use ironcalc_base::cell::CellValue;
use ironcalc_base::types::CellType;

use crate::address::Address;
use crate::error::{Error, Result};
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

pub fn calculate(sheet: &Sheet) -> Result<Calculation> {
    let mut model = Model::new_empty("Sheet", "en", "UTC", "en")
        .map_err(|reason| Error::new("ironcalc", reason))?;
    for cell in sheet.cells.values() {
        let row = cell.address.row as i32;
        let column = cell.address.column as i32;
        match &cell.kind {
            CellKind::Data(DataValue::Text(text)) => {
                model
                    .update_cell_with_text(0, row, column, text)
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
            CellKind::Data(DataValue::Number(number)) => {
                model
                    .update_cell_with_number(0, row, column, *number)
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
            CellKind::Formula(formula) => {
                // An inert error expression propagates to dependents, unlike a blank.
                let safe =
                    if crate::formula::validate_formula(&cell.address.to_a1(), formula).is_ok() {
                        formula.as_str()
                    } else {
                        "=#NAME?"
                    };
                model
                    .update_cell_with_formula(0, row, column, safe.to_owned())
                    .map_err(|reason| Error::address(cell.address.to_a1(), reason))?;
            }
        }
    }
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

fn format_number(n: f64) -> String {
    n.to_string()
}
