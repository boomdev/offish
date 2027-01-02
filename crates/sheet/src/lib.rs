//! Offish Sheet: parse a restricted TOON sheet, calculate with
//! IronCalc, and patch individual source values without rewriting the file.

mod address;
mod calc;
mod clipboard;
mod draft;
mod edit;
mod error;
mod fill;
mod formula;
mod layout;
mod moving;
mod names;
mod ops;
mod parse;
mod source;
mod structure;
mod token;

pub use address::{Address, MergeRange};
pub use calc::{
    Calculation, Computed, LinkedSheet, MAX_LINK_BYTES, MAX_LINK_DEPTH, MAX_LINK_FILES, calculate,
    calculate_linked, calculate_linked_at, collect_link_paths,
};
pub use clipboard::{
    ClipboardPayload, PasteMode, copy_range, paste_range, paste_writes_file_links,
};
pub use draft::{CellEdit, Draft};
pub use edit::{grid_input, is_future_version};
pub use error::Error;
pub use formula::{
    CellRef, Features, FormulaScan, RefTarget, file_links, precedents, scan_formula,
    scan_formula_tolerant, translate_formula,
};
pub use layout::{CellStyle, format_display, style_properties, supported_style};
pub use names::{NamedRange, valid_range_name, validate_link_path};
pub use ops::{SheetOp, copy_selection, operation_needs_upgrade};
pub use parse::{Cell, CellKind, DataValue, Sheet, parse_document, parse_sheet};
pub use source::ensure_v2;
pub use token::Span;

/// Parse, calculate and return a draft that owns the original source bytes.
pub fn open_sheet(source: &str) -> error::Result<Draft> {
    Draft::from_source(source.to_string())
}
