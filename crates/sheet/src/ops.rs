use serde_json::Value;

use crate::clipboard::{ClipboardPayload, PasteMode, copy_range, paste_range};
use crate::error::{Error, Result};
use crate::formula::rewrite_formula;
use crate::names::{NamedRange, canonical_name, valid_range_name};
use crate::parse::CellKind;
use crate::source::{ensure_v2, fields, insert, newline, section, upsert_block};
use crate::token::parse_key;
use crate::{Address, Draft, MergeRange, grid_input};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub enum SheetOp {
    Cell {
        address: String,
        input: String,
    },
    Style {
        range: String,
        style: serde_json::Map<String, Value>,
    },
    Clear {
        range: String,
    },
    Merge {
        range: String,
    },
    Unmerge {
        range: String,
    },
    Paste {
        origin: String,
        mode: String,
        payload: ClipboardPayload,
    },
    Move {
        range: String,
        origin: String,
    },
    Fill {
        origin: String,
        target: String,
    },
    NameCreate {
        name: String,
        range: String,
    },
    NameRename {
        from: String,
        to: String,
    },
    NameRetarget {
        name: String,
        range: String,
    },
    NameDelete {
        name: String,
    },
    Insert {
        axis: String,
        index: u32,
        count: u32,
    },
    Delete {
        axis: String,
        index: u32,
        count: u32,
    },
    Resize {
        axis: String,
        index: u32,
        size: f64,
    },
    Upgrade,
}

impl SheetOp {
    pub fn from_value(value: &Value) -> Result<Self> {
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("operation", "missing operation type"))?;
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| Error::new(kind, format!("missing {key}")))
        };
        let number = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| Error::new(kind, format!("missing {key}")))
        };
        Ok(match kind {
            "cell" => Self::Cell {
                address: text("address")?,
                input: text("input")?,
            },
            "style" => Self::Style {
                range: text("range")?,
                style: value
                    .get("style")
                    .and_then(Value::as_object)
                    .cloned()
                    .ok_or_else(|| Error::new(kind, "missing style properties"))?,
            },
            "clear" => Self::Clear {
                range: text("range")?,
            },
            "merge" => Self::Merge {
                range: text("range")?,
            },
            "unmerge" => Self::Unmerge {
                range: text("range")?,
            },
            "paste" => Self::Paste {
                origin: text("origin")?,
                mode: text("mode")?,
                payload: ClipboardPayload::from_value(
                    value
                        .get("payload")
                        .ok_or_else(|| Error::new(kind, "missing payload"))?,
                ),
            },
            "move" => Self::Move {
                range: text("range")?,
                origin: text("origin")?,
            },
            "fill" => Self::Fill {
                origin: text("origin")?,
                target: text("target")?,
            },
            "nameCreate" => Self::NameCreate {
                name: text("name")?,
                range: text("range")?,
            },
            "nameRename" => Self::NameRename {
                from: text("from")?,
                to: text("to")?,
            },
            "nameRetarget" => Self::NameRetarget {
                name: text("name")?,
                range: text("range")?,
            },
            "deleteName" => Self::NameDelete {
                name: text("name")?,
            },
            "insert" => Self::Insert {
                axis: text("axis")?,
                index: number("index")?,
                count: number("count")?,
            },
            "delete" => Self::Delete {
                axis: text("axis")?,
                index: number("index")?,
                count: number("count")?,
            },
            "resize" => Self::Resize {
                axis: text("axis")?,
                index: number("index")?,
                size: value
                    .get("size")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| Error::new(kind, "missing size"))?,
            },
            "upgrade" => Self::Upgrade,
            other => return Err(Error::new(other, "unknown spreadsheet operation")),
        })
    }
}

impl SheetOp {
    pub fn needs_v2(&self) -> bool {
        matches!(
            self,
            Self::NameCreate { .. }
                | Self::NameRename { .. }
                | Self::NameRetarget { .. }
                | Self::Resize { .. }
                | Self::Upgrade
        )
    }
}

impl Draft {
    pub fn apply_op(&self, op: &SheetOp) -> Result<Self> {
        match op {
            SheetOp::Cell { address, input } => self.edited(address, grid_input(input)),
            SheetOp::Style { range, style } => self.style_range(parse_rect(range)?, style),
            SheetOp::Clear { range } => self.cleared(range),
            SheetOp::Merge { range } => self.merge_cells(parse_rect(range)?),
            SheetOp::Unmerge { range } => self.unmerge_cells(parse_rect(range)?),
            SheetOp::Paste {
                origin,
                mode,
                payload,
            } => paste_range(self, origin, PasteMode::parse(mode)?, payload),
            SheetOp::Move { range, origin } => {
                self.move_range(parse_rect(range)?, Address::parse(origin)?)
            }
            SheetOp::Fill { origin, target } => self.filled(origin, target),
            SheetOp::NameCreate { name, range } => self.name_create(name, range),
            SheetOp::NameRename { from, to } => self.name_rename(from, to),
            SheetOp::NameRetarget { name, range } => self.name_retarget(name, range),
            SheetOp::NameDelete { name } => self.name_delete(name),
            SheetOp::Insert { axis, index, count } => self.insert_axis(axis, *index, *count),
            SheetOp::Delete { axis, index, count } => self.delete_axis(axis, *index, *count),
            SheetOp::Resize { axis, index, size } => self.resized(axis, *index, *size),
            SheetOp::Upgrade => self.reopen(ensure_v2(self.source())?),
        }
    }

    pub fn cleared(&self, range: &str) -> Result<Self> {
        let area = parse_rect(range)?;
        let mut edits = BTreeMap::new();
        for address in self.sheet().cells.keys() {
            if area.contains(*address) {
                edits.insert(*address, None);
            }
        }
        if edits.is_empty() {
            return Ok(self.clone());
        }
        self.edited_batch(&edits)
    }

    fn name_create(&self, name: &str, range: &str) -> Result<Self> {
        if !valid_range_name(name) {
            return Err(Error::new(name, "invalid named range"));
        }
        if self.sheet().named_range(name).is_some() {
            return Err(Error::new(name, "named range already exists"));
        }
        let mut names = self.sheet().named_ranges.clone();
        names.push(NamedRange::parse(name, range)?);
        write_names(&self.reopen(ensure_v2(self.source())?)?, &names)
    }

    /// Add a preferred name without invalidating older links to the same cell.
    pub fn name_cell_alias(&self, address: Address, name: &str) -> Result<Self> {
        let next = NamedRange::parse(name, &address.to_a1())?;
        if let Some(existing) = self.sheet().named_range(name) {
            if existing.range != next.range {
                return Err(Error::new(
                    name,
                    "that name already points to a different cell or range",
                ));
            }
            return if existing.name == name {
                Ok(self.clone())
            } else {
                self.name_rename(&existing.name, name)
            };
        }
        let mut source = ensure_v2(self.source())?;
        let Some((_, body, end)) = section(&source, "namedRanges") else {
            return write_names(self, &[next]);
        };
        let preferred = self
            .sheet()
            .named_ranges
            .iter()
            .find(|item| item.range == next.range);
        let offset = fields(&source, body..end, 2)
            .into_iter()
            .find(|field| preferred.is_some_and(|item| item.name == field.key))
            .map_or(end, |field| field.start);
        let nl = newline(&source);
        insert(
            &mut source,
            offset,
            &format!("  {}: \"{}\"", next.name, next.target()),
            nl,
        );
        self.reopen(source)
    }

    fn name_rename(&self, from: &str, to: &str) -> Result<Self> {
        if !valid_range_name(to) {
            return Err(Error::new(to, "invalid named range"));
        }
        if self.sheet().named_range(to).is_some() && canonical_name(from) != canonical_name(to) {
            return Err(Error::new(to, "named range already exists"));
        }
        let mut names = self.sheet().named_ranges.clone();
        let Some(item) = names
            .iter_mut()
            .find(|item| canonical_name(&item.name) == canonical_name(from))
        else {
            return Err(Error::new(from, "named range not found"));
        };
        item.name = to.to_string();
        let renamed = write_names(self, &names)?;
        rewrite_name_tokens(&renamed, from, to)
    }

    fn name_retarget(&self, name: &str, range: &str) -> Result<Self> {
        let mut names = self.sheet().named_ranges.clone();
        let Some(item) = names
            .iter_mut()
            .find(|item| canonical_name(&item.name) == canonical_name(name))
        else {
            return Err(Error::new(name, "named range not found"));
        };
        *item = NamedRange::parse(&item.name, range)?;
        write_names(self, &names)
    }

    fn name_delete(&self, name: &str) -> Result<Self> {
        let Some(item) = self.sheet().named_range(name) else {
            return Err(Error::new(name, "named range not found"));
        };
        let source = self.source();
        let (header, body, end) = section(source, "namedRanges")
            .ok_or_else(|| Error::new("namedRanges", "missing names section"))?;
        let mut start = body;
        for line in source[body..end].split_inclusive('\n') {
            if line
                .strip_prefix("  ")
                .is_some_and(|entry| parse_key(entry, 1).is_ok_and(|(key, _)| key == item.name))
            {
                let mut candidate = source.to_string();
                candidate.replace_range(start..start + line.len(), "");
                if self.sheet().named_ranges.len() == 1 {
                    candidate.replace_range(header..body, "");
                }
                if !source.ends_with('\n') && candidate.ends_with('\n') {
                    candidate.truncate(candidate.len() - newline(source).len());
                }
                return self.reopen(candidate);
            }
            start += line.len();
        }
        Err(Error::new(name, "missing named range entry"))
    }
}

fn write_names(draft: &Draft, names: &[NamedRange]) -> Result<Draft> {
    let source = ensure_v2(draft.source())?;
    let lines = names
        .iter()
        .map(|item| format!("  {}: \"{}\"", item.name, item.target()))
        .collect::<Vec<_>>();
    draft.reopen(upsert_block(&source, "namedRanges", &lines, &["layout"])?)
}

fn rewrite_name_tokens(draft: &Draft, from: &str, to: &str) -> Result<Draft> {
    let mut edits = BTreeMap::new();
    for cell in draft.sheet().cells.values() {
        let CellKind::Formula(formula) = &cell.kind else {
            continue;
        };
        let rewritten = rewrite_formula(
            formula,
            |cell| Some(cell.clone()),
            |name| (canonical_name(name) == canonical_name(from)).then(|| to.to_string()),
        )?;
        if rewritten != *formula {
            edits.insert(cell.address, Some(crate::CellEdit::Formula(rewritten)));
        }
    }
    if edits.is_empty() {
        Ok(draft.clone())
    } else {
        draft.edited_batch(&edits)
    }
}

fn parse_rect(text: &str) -> Result<MergeRange> {
    if text.contains(':') {
        MergeRange::parse(text)
    } else {
        let address = Address::parse(text)?;
        Ok(MergeRange {
            start: address,
            end: address,
        })
    }
}

pub fn operation_needs_upgrade(source: &str, op: &SheetOp) -> Result<bool> {
    op.needs_upgrade(crate::parse_document(source)?.version)
}

impl SheetOp {
    pub fn needs_upgrade(&self, version: u32) -> Result<bool> {
        if version >= 2 {
            return Ok(false);
        }
        if self.needs_v2() {
            return Ok(true);
        }
        if let SheetOp::Cell { input, .. } = self
            && input.starts_with('=')
            && !crate::formula::file_links(input).is_empty()
        {
            return Ok(true);
        }
        if let SheetOp::Paste { mode, payload, .. } = self {
            let paste_mode = match mode.as_str() {
                "values" => crate::clipboard::PasteMode::Values,
                "formulas" => crate::clipboard::PasteMode::Formulas,
                "format" => crate::clipboard::PasteMode::Format,
                _ => crate::clipboard::PasteMode::All,
            };
            if crate::clipboard::paste_writes_file_links(paste_mode, payload)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

pub fn copy_selection(draft: &Draft, range: &str) -> Result<ClipboardPayload> {
    copy_range(draft, range)
}
