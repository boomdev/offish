//! Offish Sheet v1: parse a restricted TOON sheet, calculate with
//! IronCalc, and patch individual source values without rewriting the file.

mod address;
mod calc;
mod draft;
mod edit;
mod error;
mod formula;
mod parse;
mod token;

pub use address::{Address, MergeRange};
pub use calc::{Calculation, Computed, calculate};
pub use draft::{CellEdit, Draft};
pub use edit::{grid_input, is_future_version};
pub use error::Error;
pub use formula::precedents;
pub use parse::{Cell, CellKind, DataValue, Sheet, parse_document, parse_sheet};
pub use token::Span;

/// Parse, calculate and return a draft that owns the original source bytes.
pub fn open_sheet(source: &str) -> error::Result<Draft> {
    Draft::from_source(source.to_string())
}
