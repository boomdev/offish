//! P4-01 feasibility experiment: parse a restricted TOON sheet, calculate with
//! IronCalc, and patch individual source values without rewriting the file.

mod address;
mod calc;
mod draft;
mod error;
mod formula;
mod parse;
mod token;

pub use address::{Address, MergeRange};
pub use calc::{Calculation, Computed, calculate};
pub use draft::{CellEdit, Draft};
pub use error::Error;
pub use parse::{BUDGET_SHEET, Cell, CellKind, DataValue, Sheet, parse_sheet};
pub use token::Span;

/// Parse, calculate and return a draft that owns the original source bytes.
pub fn open_sheet(source: &str) -> error::Result<Draft> {
    Draft::from_source(source.to_string())
}
