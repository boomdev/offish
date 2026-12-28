//! Typed projections of a single saved revision. A cursor resumes at the
//! first unsent cell (column-major), or a UTF-8 byte in a long cell record.
use super::{Address, CellKind, DataValue, Draft, MergeRange};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Query {
    range: Option<String>,
    query: Option<String>,
    formulas_only: Option<bool>,
    precedents: Option<String>,
    from: Option<String>,
    offset: Option<usize>,
}

fn address(text: &str) -> io::Result<Address> {
    Address::parse(text).map_err(|_| io::Error::other("Expected an uppercase A1 address."))
}

pub(crate) fn overview(draft: &Draft, revision: &str) -> io::Result<String> {
    let sheet = draft.sheet();
    let mut rows = 0;
    let mut columns = 0;
    let mut formulas = 0;
    for cell in sheet.cells.values() {
        rows = rows.max(cell.address.row);
        columns = columns.max(cell.address.column);
        formulas += usize::from(matches!(cell.kind, CellKind::Formula(_)));
    }
    let first = page(draft, &Query::default(), 4096, || Ok(()))?;
    Ok(
        json!({"revision":revision, "version":sheet.version, "occupied":sheet.cells.len(), "last_row":rows,
        "last_column_number":columns,"formulas":formulas,"merges":sheet.merges.len(),
        "first_page":first})
        .to_string(),
    )
}

pub(crate) fn page(
    draft: &Draft,
    request: &Query,
    limit: usize,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<Value> {
    let sheet = draft.sheet();
    let range = request
        .range
        .as_deref()
        .map(|text| {
            if text.contains(':') {
                MergeRange::parse(text)
                    .map_err(|_| io::Error::other("Expected a rectangle like A1:D9."))
            } else {
                let start = address(text)?;
                Ok(MergeRange { start, end: start })
            }
        })
        .transpose()?;
    let inputs = request
        .precedents
        .as_deref()
        .map(|text| {
            let addr = address(text)?;
            let Some(CellKind::Formula(f)) = sheet.cells.get(&addr).map(|c| &c.kind) else {
                return Err(io::Error::other(
                    "Choose a formula cell to inspect its inputs.",
                ));
            };
            offish_sheet::precedents(f).map_err(|_| io::Error::other("Unsupported formula."))
        })
        .transpose()?;
    let search = request.query.as_deref().unwrap_or("").to_lowercase();
    let from = request
        .from
        .as_deref()
        .map(address)
        .transpose()?
        .unwrap_or(Address { column: 1, row: 1 });
    let mut offset = request.offset.unwrap_or_default();
    let mut remaining = limit - 256;
    let mut cells = Vec::new();
    let mut next = Value::Null;
    let start = range.map_or(from, |r| from.max(r.start));
    for (i, (&addr, cell)) in sheet.cells.range(start..).enumerate() {
        if i % 256 == 0 {
            check()?;
        }
        if range.is_some_and(|r| addr > r.end) {
            break;
        }
        if range.is_some_and(|r| !r.contains(addr))
            || inputs
                .as_ref()
                .is_some_and(|ranges| !ranges.iter().any(|r| r.contains(addr)))
            || request.formulas_only.unwrap_or(false) && !matches!(cell.kind, CellKind::Formula(_))
        {
            continue;
        }
        let a = addr.to_a1();
        let value = draft.calculated().display(&a).map_err(io::Error::other)?;
        let (kind, formula) = match &cell.kind {
            CellKind::Data(DataValue::Number(_)) => ("number", None),
            CellKind::Data(DataValue::Text(_)) => ("text", None),
            CellKind::Formula(f) => ("formula", Some(f)),
        };
        if !search.is_empty()
            && !value.to_lowercase().contains(&search)
            && !formula.is_some_and(|f| f.to_lowercase().contains(&search))
        {
            continue;
        }
        let mut record = json!({"address":a,"kind":kind,"value":value});
        if let Some(f) = formula {
            record["formula"] = json!(f);
        }
        if let Some(style) = sheet.styles.get(&a) {
            let style = offish_sheet::style_properties(style);
            if !style.is_empty() {
                record["style"] = json!(style);
            }
        }
        let encoded = record.to_string();
        if offset == 0 && encoded.len() < remaining {
            remaining -= encoded.len() + 1;
            cells.push(record);
        } else if !cells.is_empty() {
            next = json!({"from":a});
            break;
        } else {
            if addr != from && offset != 0
                || !encoded.is_char_boundary(offset)
                || offset >= encoded.len()
            {
                return Err(io::Error::other("Invalid cell continuation."));
            }
            // Escaping an already encoded JSON record at most doubles its size.
            let mut end = encoded.floor_char_boundary(offset + remaining / 2);
            end = end.min(encoded.len());
            cells.push(json!({"address":a,"fragment":&encoded[offset..end]}));
            if end < encoded.len() {
                next = json!({"from":a,"offset":end});
                break;
            }
            offset = 0;
            remaining = 0;
        }
    }
    Ok(json!({"cells":cells,"next":next}))
}
