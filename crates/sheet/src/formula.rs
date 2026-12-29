use crate::address::{Address, MergeRange};
use crate::error::{Error, Result};
use crate::names::{is_reserved_name, valid_range_name};

/// Grammar features enabled for a document version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features {
    pub names: bool,
    pub links: bool,
}

impl Features {
    pub fn v1() -> Self {
        Self {
            names: false,
            links: false,
        }
    }

    pub fn v2() -> Self {
        Self {
            names: true,
            links: true,
        }
    }

    pub fn for_version(version: u32) -> Self {
        if version >= 2 { Self::v2() } else { Self::v1() }
    }
}

/// One A1 token, including optional `$` markers and an optional file qualifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRef {
    pub start: usize,
    pub end: usize,
    pub file: Option<String>,
    pub column: u32,
    pub row: u32,
    pub abs_column: bool,
    pub abs_row: bool,
}

impl CellRef {
    pub fn address(&self) -> Address {
        Address {
            column: self.column,
            row: self.row,
        }
    }

    pub fn a1(&self) -> String {
        format!(
            "{}{}{}{}",
            if self.abs_column { "$" } else { "" },
            crate::address::column_name(self.column),
            if self.abs_row { "$" } else { "" },
            self.row
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefTarget {
    Cell(CellRef),
    Range {
        start: CellRef,
        end: CellRef,
        span_start: usize,
        span_end: usize,
    },
    Name {
        start: usize,
        end: usize,
        name: String,
    },
    LinkedName {
        qualifier: usize,
        end: usize,
        file: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaScan {
    pub refs: Vec<RefTarget>,
    pub files: Vec<String>,
    pub names: Vec<String>,
    pub(crate) lookup_columns: Vec<LookupColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LookupColumn {
    pub table_ref: usize,
    pub argument: std::ops::Range<usize>,
}

/// Check that a formula stays inside the supported subset for `features`.
pub fn validate_formula(address: &str, formula: &str) -> Result<()> {
    validate_formula_with(address, formula, Features::v2())
}

pub fn validate_formula_with(address: &str, formula: &str, features: Features) -> Result<()> {
    parse(address, formula, features, false).map(|_| ())
}

/// Direct cell references, named ranges and linked rectangles, without materializing ranges.
pub fn precedents(formula: &str) -> Result<Vec<MergeRange>> {
    precedents_with(formula, Features::v2())
}

pub fn precedents_with(formula: &str, features: Features) -> Result<Vec<MergeRange>> {
    let scan = parse("formula", formula, features, false)?;
    Ok(scan
        .refs
        .into_iter()
        .filter_map(|item| match item {
            RefTarget::Cell(cell) if cell.file.is_none() => Some(MergeRange {
                start: cell.address(),
                end: cell.address(),
            }),
            RefTarget::Range { start, end, .. } if start.file.is_none() => Some(MergeRange {
                start: Address {
                    column: start.column.min(end.column),
                    row: start.row.min(end.row),
                },
                end: Address {
                    column: start.column.max(end.column),
                    row: start.row.max(end.row),
                },
            }),
            _ => None,
        })
        .collect())
}

pub fn scan_formula(formula: &str, features: Features) -> Result<FormulaScan> {
    parse("formula", formula, features, false)
}

/// Identify reference tokens in a possibly unfinished draft. Calculation stays strict.
pub fn scan_formula_tolerant(formula: &str) -> FormulaScan {
    parse("formula", formula, Features::v2(), true).unwrap_or_else(|_| FormulaScan {
        refs: Vec::new(),
        files: Vec::new(),
        names: Vec::new(),
        lookup_columns: Vec::new(),
    })
}

pub fn file_links(formula: &str) -> Vec<String> {
    scan_formula_tolerant(formula).files
}

fn parse(address: &str, formula: &str, features: Features, tolerant: bool) -> Result<FormulaScan> {
    if !formula.starts_with('=') {
        if tolerant {
            return Ok(FormulaScan {
                refs: Vec::new(),
                files: Vec::new(),
                names: Vec::new(),
                lookup_columns: Vec::new(),
            });
        }
        return Err(Error::address(address, "formula must start with '='"));
    }
    if formula.len() > 4096 || formula.bytes().filter(|b| b"(-+*/".contains(b)).count() > 64 {
        if tolerant {
            return Ok(scan_tokens(formula));
        }
        return Err(Error::address(address, "formula is too complex"));
    }
    let mut parser = Parser {
        input: formula.as_bytes(),
        source: formula,
        pos: 1,
        address,
        features,
        scan: FormulaScan {
            refs: Vec::new(),
            files: Vec::new(),
            names: Vec::new(),
            lookup_columns: Vec::new(),
        },
    };
    parser.skip_spaces();
    if let Err(error) = parser.parse_expr() {
        return if tolerant {
            Ok(scan_tokens(formula))
        } else {
            Err(error)
        };
    }
    parser.skip_spaces();
    if parser.pos != parser.input.len() {
        if tolerant {
            return Ok(scan_tokens(formula));
        }
        return Err(Error::address(
            address,
            format!("unsupported formula syntax in {formula}"),
        ));
    }
    Ok(parser.scan)
}

fn scan_tokens(formula: &str) -> FormulaScan {
    let mut scan = FormulaScan {
        refs: Vec::new(),
        files: Vec::new(),
        names: Vec::new(),
        lookup_columns: Vec::new(),
    };
    let bytes = formula.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    i += 1;
                    if bytes.get(i) == Some(&b'"') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            continue;
        }
        let mut file = None;
        let qualifier = i;
        if bytes[i] == b'\'' {
            if let Some((path, end)) = read_quoted_path(formula, i) {
                let after = skip_spaces_at(bytes, end);
                if bytes.get(after) == Some(&b'!') {
                    scan.files.push(path.clone());
                    file = Some(path);
                    i = skip_spaces_at(bytes, after + 1);
                }
            }
        }
        if let Some(&head) = bytes.get(i)
            && (head == b'$' || head.is_ascii_alphabetic() || head == b'_')
        {
            if let Some((cell, end)) = read_cell_ref(formula, i, file.clone()) {
                let colon = skip_spaces_at(bytes, end);
                if bytes.get(colon) == Some(&b':')
                    && let Some((last, last_end)) =
                        read_cell_ref(formula, skip_spaces_at(bytes, colon + 1), file)
                {
                    scan.refs.push(RefTarget::Range {
                        start: cell,
                        end: last,
                        span_start: i,
                        span_end: last_end,
                    });
                    i = last_end;
                } else {
                    scan.refs.push(RefTarget::Cell(cell));
                    i = end;
                }
                continue;
            }
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                i += 1;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                let name = &formula[start..i];
                if valid_range_name(name) && !is_reserved_name(name) {
                    if let Some(file) = file {
                        scan.refs.push(RefTarget::LinkedName {
                            qualifier,
                            end: i,
                            file,
                            name: name.into(),
                        });
                    } else {
                        scan.names.push(name.to_string());
                        scan.refs.push(RefTarget::Name {
                            start,
                            end: i,
                            name: name.into(),
                        });
                    }
                }
                continue;
            }
        }
        i += 1;
    }
    scan
}

struct Parser<'a> {
    input: &'a [u8],
    source: &'a str,
    pos: usize,
    address: &'a str,
    features: Features,
    scan: FormulaScan,
}

impl Parser<'_> {
    fn parse_expr(&mut self) -> Result<()> {
        self.parse_term()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some(b'+') | Some(b'-') => {
                    self.pos += 1;
                    self.parse_term()?;
                }
                _ => return Ok(()),
            }
        }
    }

    fn parse_term(&mut self) -> Result<()> {
        self.parse_factor()?;
        loop {
            self.skip_spaces();
            match self.peek() {
                Some(b'*') | Some(b'/') => {
                    self.pos += 1;
                    self.parse_factor()?;
                }
                _ => return Ok(()),
            }
        }
    }

    fn parse_factor(&mut self) -> Result<()> {
        self.skip_spaces();
        match self.peek() {
            Some(b'+') | Some(b'-') => {
                self.pos += 1;
                self.parse_factor()
            }
            Some(b'(') => {
                self.pos += 1;
                self.parse_expr()?;
                self.skip_spaces();
                self.expect(b')')
            }
            Some(b'"') => self.parse_string(),
            Some(b'#') => self.parse_broken_reference(),
            Some(b) if b.is_ascii_digit() || b == b'.' => self.parse_number(),
            Some(b'\'') => self.parse_file_ref(),
            Some(b'$') => self.parse_reference_or_range(None),
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => self.parse_name(),
            Some(b'!') => Err(Error::address(
                self.address,
                "external sheet references are outside the supported subset",
            )),
            _ => Err(Error::address(self.address, "unsupported formula syntax")),
        }
    }

    fn parse_broken_reference(&mut self) -> Result<()> {
        if self.input[self.pos..].starts_with(b"#REF!") {
            self.pos += b"#REF!".len();
            Ok(())
        } else {
            Err(Error::address(self.address, "unsupported formula error"))
        }
    }

    fn parse_string(&mut self) -> Result<()> {
        self.pos += 1;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'"' {
                if self.peek() == Some(b'"') {
                    self.pos += 1;
                    continue;
                }
                return Ok(());
            }
        }
        Err(Error::address(self.address, "unclosed string in formula"))
    }

    fn parse_number(&mut self) -> Result<()> {
        let start = self.pos;
        if self.peek() == Some(b'.') {
            return Err(Error::address(
                self.address,
                "unsupported number in formula",
            ));
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
                return Err(Error::address(
                    self.address,
                    "unsupported number in formula",
                ));
            }
            while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if self.pos == start {
            return Err(Error::address(
                self.address,
                "unsupported number in formula",
            ));
        }
        Ok(())
    }

    fn parse_file_ref(&mut self) -> Result<()> {
        if !self.features.links {
            return Err(Error::address(
                self.address,
                "file references require Offish Sheet v2",
            ));
        }
        let start = self.pos;
        let Some((path, end)) = read_quoted_path(self.source, start) else {
            return Err(Error::address(self.address, "invalid file reference"));
        };
        self.pos = end;
        self.skip_spaces();
        self.expect(b'!')?;
        self.skip_spaces();
        if !self.scan.files.iter().any(|item| item == &path) {
            self.scan.files.push(path.clone());
        }
        if read_cell_ref(self.source, self.pos, None).is_some() {
            return self.parse_reference_or_range(Some(path));
        }
        let name_start = self.pos;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        {
            self.pos += 1;
        }
        let name = &self.source[name_start..self.pos];
        if !self.features.names || !valid_range_name(name) {
            return Err(Error::address(self.address, "invalid linked cell name"));
        }
        self.scan.refs.push(RefTarget::LinkedName {
            qualifier: start,
            end: self.pos,
            file: path,
            name: name.into(),
        });
        Ok(())
    }

    fn parse_name(&mut self) -> Result<()> {
        let start = self.pos;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        {
            self.pos += 1;
        }
        let name = std::str::from_utf8(&self.input[start..self.pos]).unwrap_or("");
        self.skip_spaces();
        if self.peek() == Some(b'!') {
            return Err(Error::address(
                self.address,
                "file references must quote a workspace-relative .sheet path",
            ));
        }
        if self.peek() == Some(b'(') {
            return self.parse_call(name);
        }
        if name.eq_ignore_ascii_case("TRUE") || name.eq_ignore_ascii_case("FALSE") {
            return Ok(());
        }
        if self.peek() == Some(b'$') || matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            if let Some((cell, end)) = read_cell_ref(self.source, start, None) {
                self.pos = end;
                self.skip_spaces();
                if self.peek() == Some(b':') {
                    self.pos += 1;
                    self.skip_spaces();
                    let range_start = self.pos;
                    let Some((last, last_end)) = read_cell_ref(self.source, range_start, None)
                    else {
                        return Err(Error::address(
                            self.address,
                            "range requires a second A1 address",
                        ));
                    };
                    self.pos = last_end;
                    self.record_range(cell, last, start, last_end)?;
                } else {
                    self.record_cell(cell);
                }
                return Ok(());
            }
        }
        if let Some((cell, end)) = read_cell_ref(self.source, start, None)
            && end == self.pos
        {
            self.skip_spaces();
            if self.peek() == Some(b':') {
                self.pos += 1;
                self.skip_spaces();
                let range_start = self.pos;
                let Some((last, last_end)) = read_cell_ref(self.source, range_start, None) else {
                    return Err(Error::address(
                        self.address,
                        "range requires a second A1 address",
                    ));
                };
                self.pos = last_end;
                self.record_range(cell, last, start, last_end)?;
            } else {
                self.record_cell(cell);
            }
            return Ok(());
        }
        if self.features.names && valid_range_name(name) && !is_reserved_name(name) {
            self.scan.names.push(name.to_string());
            self.scan.refs.push(RefTarget::Name {
                start,
                end: self.pos,
                name: name.to_string(),
            });
            return Ok(());
        }
        Err(Error::address(
            self.address,
            format!("unsupported formula name {name}"),
        ))
    }

    fn parse_call(&mut self, name: &str) -> Result<()> {
        self.pos += 1;
        if name.eq_ignore_ascii_case("SUM") {
            self.skip_spaces();
            if self.peek() == Some(b'\'') {
                self.parse_file_ref()?;
                self.skip_spaces();
                return self.expect(b')');
            }
            let start_pos = self.pos;
            let first = self.parse_plain_ref()?;
            self.skip_spaces();
            self.expect(b':')?;
            self.skip_spaces();
            let last = self.parse_plain_ref()?;
            let range_end = self.pos;
            self.skip_spaces();
            self.expect(b')')?;
            self.record_range(first, last, start_pos, range_end)?;
            return Ok(());
        }
        if name.eq_ignore_ascii_case("VLOOKUP") {
            self.parse_expr()?;
            self.skip_spaces();
            self.expect(b',')?;
            self.skip_spaces();
            let table_ref = self.scan.refs.len();
            self.parse_table_array()?;
            let has_table_ref = table_ref < self.scan.refs.len();
            self.skip_spaces();
            self.expect(b',')?;
            self.skip_spaces();
            let start = self.pos;
            self.parse_expr()?;
            let argument = start..start + self.source[start..self.pos].trim_end().len();
            self.skip_spaces();
            if self.peek() == Some(b',') {
                self.pos += 1;
                self.parse_expr()?;
                self.skip_spaces();
            }
            self.expect(b')')?;
            if has_table_ref {
                self.scan.lookup_columns.push(LookupColumn {
                    table_ref,
                    argument,
                });
            }
            return Ok(());
        }
        Err(Error::address(
            self.address,
            format!("function {name} is outside the supported subset"),
        ))
    }

    fn parse_table_array(&mut self) -> Result<()> {
        self.skip_spaces();
        if self.peek() == Some(b'#') {
            return self.parse_broken_reference();
        }
        if self.peek() == Some(b'\'') {
            return self.parse_file_ref();
        }
        let start = self.pos;
        if matches!(self.peek(), Some(b) if b.is_ascii_alphabetic() || b == b'_' || b == b'$') {
            while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$')
            {
                self.pos += 1;
            }
            let token = std::str::from_utf8(&self.input[start..self.pos]).unwrap_or("");
            self.skip_spaces();
            if self.peek() == Some(b':') {
                self.pos = start;
                let first = self.parse_plain_ref()?;
                self.skip_spaces();
                self.expect(b':')?;
                self.skip_spaces();
                let last = self.parse_plain_ref()?;
                self.record_range(first, last, start, self.pos)?;
                return Ok(());
            }
            if self.features.names && valid_range_name(token) && !is_reserved_name(token) {
                self.scan.names.push(token.to_string());
                self.scan.refs.push(RefTarget::Name {
                    start,
                    end: start + token.len(),
                    name: token.to_string(),
                });
                return Ok(());
            }
            if let Some((cell, end)) = read_cell_ref(self.source, start, None) {
                self.pos = end;
                self.record_cell(cell);
                return Ok(());
            }
        }
        Err(Error::address(
            self.address,
            "VLOOKUP requires a rectangular table",
        ))
    }

    fn parse_reference_or_range(&mut self, file: Option<String>) -> Result<()> {
        let start = self.pos;
        let Some((first, end)) = read_cell_ref(self.source, start, file.clone()) else {
            return Err(Error::address(self.address, "invalid formula reference"));
        };
        self.pos = end;
        self.skip_spaces();
        if self.peek() == Some(b':') {
            self.pos += 1;
            self.skip_spaces();
            let Some((last, last_end)) = read_cell_ref(self.source, self.pos, file) else {
                return Err(Error::address(
                    self.address,
                    "range requires a second A1 address",
                ));
            };
            self.pos = last_end;
            self.record_range(first, last, start, last_end)?;
        } else {
            self.record_cell(first);
        }
        Ok(())
    }

    fn parse_plain_ref(&mut self) -> Result<CellRef> {
        let start = self.pos;
        let Some((cell, end)) = read_cell_ref(self.source, start, None) else {
            return Err(Error::address(self.address, "expected an A1 reference"));
        };
        self.pos = end;
        Ok(cell)
    }

    fn record_cell(&mut self, cell: CellRef) {
        self.scan.refs.push(RefTarget::Cell(cell));
    }

    fn record_range(
        &mut self,
        start: CellRef,
        end: CellRef,
        span_start: usize,
        span_end: usize,
    ) -> Result<()> {
        if start.file != end.file {
            return Err(Error::address(
                self.address,
                "range endpoints must share one sheet",
            ));
        }
        let area = u64::from(start.column.abs_diff(end.column) + 1)
            * u64::from(start.row.abs_diff(end.row) + 1);
        if area > 1_048_576 {
            return Err(Error::address(self.address, "range is too large"));
        }
        self.scan.refs.push(RefTarget::Range {
            start,
            end,
            span_start,
            span_end,
        });
        Ok(())
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(Error::address(
                self.address,
                format!("expected '{}' in formula", byte as char),
            ))
        }
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ')) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }
}

fn skip_spaces_at(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i) == Some(&b' ') {
        i += 1;
    }
    i
}

pub fn read_quoted_path(source: &str, start: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let mut i = start + 1;
    let mut path = String::new();
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                path.push('\'');
                i += 2;
                continue;
            }
            return Some((path, i + 1));
        }
        path.push(source[i..].chars().next()?);
        i += source[i..].chars().next()?.len_utf8();
    }
    None
}

pub fn read_cell_ref(source: &str, start: usize, file: Option<String>) -> Option<(CellRef, usize)> {
    let bytes = source.as_bytes();
    let mut i = start;
    let abs_column = bytes.get(i) == Some(&b'$');
    if abs_column {
        i += 1;
    }
    let col_start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        i += 1;
    }
    if i == col_start {
        return None;
    }
    let abs_row = bytes.get(i) == Some(&b'$');
    if abs_row {
        i += 1;
    }
    let row_start = i;
    if bytes.get(i) == Some(&b'0') {
        return None;
    }
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == row_start {
        return None;
    }
    if bytes
        .get(i)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.')
    {
        return None;
    }
    let letters_end = if abs_row { row_start - 1 } else { row_start };
    let column =
        crate::address::column_index(&source[col_start..letters_end].to_ascii_uppercase()).ok()?;
    let row: u32 = source[row_start..i].parse().ok()?;
    let address = Address::new(column, row).ok()?;
    Some((
        CellRef {
            start,
            end: i,
            file,
            column: address.column,
            row: address.row,
            abs_column,
            abs_row,
        },
        i,
    ))
}

/// Shift local A1 tokens. `None` from `map` writes `#REF!`. File-qualified tokens stay literal.
pub fn rewrite_formula(
    formula: &str,
    mut map: impl FnMut(&CellRef) -> Option<CellRef>,
    mut rename: impl FnMut(&str) -> Option<String>,
) -> Result<String> {
    if !formula.starts_with('=') {
        return Ok(formula.to_string());
    }
    let scan = scan_formula_tolerant(formula);
    let range_spans: Vec<(usize, usize)> = scan
        .refs
        .iter()
        .filter_map(|item| match item {
            RefTarget::Range {
                span_start,
                span_end,
                ..
            } => Some((*span_start, *span_end)),
            _ => None,
        })
        .collect();
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for item in &scan.refs {
        match item {
            RefTarget::Cell(cell) if cell.file.is_none() => {
                if range_spans
                    .iter()
                    .any(|(start, end)| cell.start >= *start && cell.end <= *end)
                {
                    continue;
                }
                replacements.push((
                    cell.start,
                    cell.end,
                    map(cell)
                        .map(|next| next.a1())
                        .unwrap_or_else(|| "#REF!".into()),
                ));
            }
            RefTarget::Range {
                start,
                end,
                span_start,
                span_end,
            } if start.file.is_none() => match (map(start), map(end)) {
                (Some(a), Some(b)) => {
                    replacements.push((*span_start, *span_end, format!("{}:{}", a.a1(), b.a1())))
                }
                (Some(a), None) => {
                    replacements.push((*span_start, *span_end, format!("{}:{}", a.a1(), a.a1())))
                }
                (None, Some(b)) => {
                    replacements.push((*span_start, *span_end, format!("{}:{}", b.a1(), b.a1())))
                }
                _ => replacements.push((*span_start, *span_end, "#REF!".into())),
            },
            RefTarget::Name { start, end, name } => {
                if let Some(next) = rename(name) {
                    replacements.push((*start, *end, next));
                }
            }
            _ => {}
        }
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
    Ok(out)
}

pub fn rewrite_formula_structural(
    formula: &str,
    axis_row: bool,
    index: u32,
    count: u32,
    insert: bool,
    mut rename: impl FnMut(&str) -> Option<String>,
) -> Result<String> {
    if !formula.starts_with('=') {
        return Ok(formula.to_string());
    }
    let scan = scan_formula_tolerant(formula);
    let range_spans: Vec<(usize, usize)> = scan
        .refs
        .iter()
        .filter_map(|item| match item {
            RefTarget::Range {
                span_start,
                span_end,
                ..
            } => Some((*span_start, *span_end)),
            _ => None,
        })
        .collect();
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for item in &scan.refs {
        match item {
            RefTarget::Cell(cell) if cell.file.is_none() => {
                if range_spans
                    .iter()
                    .any(|(start, end)| cell.start >= *start && cell.end <= *end)
                {
                    continue;
                }
                match map_structural_cell(cell, axis_row, index, count, insert) {
                    Some(next) if next.address() != cell.address() => {
                        replacements.push((cell.start, cell.end, next.a1()));
                    }
                    None if insert => return Err(insert_reference_overflow()),
                    None => replacements.push((cell.start, cell.end, "#REF!".into())),
                    _ => {}
                }
            }
            RefTarget::Range {
                start,
                end,
                span_start,
                span_end,
            } if start.file.is_none() => {
                if let Some((next_start, next_end)) =
                    map_structural_range(start, end, axis_row, index, count, insert)
                {
                    for (old, next) in [(start, next_start), (end, next_end)] {
                        if next.address() != old.address() {
                            replacements.push((old.start, old.end, next.a1()));
                        }
                    }
                } else if insert {
                    return Err(insert_reference_overflow());
                } else {
                    replacements.push((*span_start, *span_end, "#REF!".into()));
                }
            }
            RefTarget::Name { start, end, name } => {
                if let Some(next) = rename(name) {
                    replacements.push((*start, *end, next));
                }
            }
            _ => {}
        }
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
    Ok(out)
}

fn insert_reference_overflow() -> Error {
    Error::new(
        "formula",
        "insert would put a reference outside the worksheet",
    )
}

fn map_structural_range(
    start: &CellRef,
    end: &CellRef,
    axis_row: bool,
    index: u32,
    count: u32,
    insert: bool,
) -> Option<(CellRef, CellRef)> {
    let start_value = if axis_row { start.row } else { start.column };
    let end_value = if axis_row { end.row } else { end.column };
    let (low, high) = (start_value.min(end_value), start_value.max(end_value));
    if !insert && low >= index && high < index + count {
        return None;
    }
    let mut next_start = start.clone();
    let mut next_end = end.clone();
    if insert {
        if start_value >= index {
            if axis_row {
                next_start.row += count;
            } else {
                next_start.column += count;
            }
        }
        if end_value >= index {
            if axis_row {
                next_end.row += count;
            } else {
                next_end.column += count;
            }
        }
    } else {
        let map_edge = |value: u32, is_start: bool| {
            if value < index {
                Some(value)
            } else if value >= index + count {
                Some(value - count)
            } else if is_start {
                Some(index)
            } else if index > 1 {
                Some(index - 1)
            } else {
                None
            }
        };
        let mapped_start = map_edge(start_value, start_value <= end_value)?;
        let mapped_end = map_edge(end_value, end_value < start_value)?;
        if axis_row {
            next_start.row = mapped_start;
            next_end.row = mapped_end;
        } else {
            next_start.column = mapped_start;
            next_end.column = mapped_end;
        }
    }
    Address::new(next_start.column, next_start.row).ok()?;
    Address::new(next_end.column, next_end.row).ok()?;
    Some((next_start, next_end))
}

fn map_structural_cell(
    cell: &CellRef,
    axis_row: bool,
    index: u32,
    count: u32,
    insert: bool,
) -> Option<CellRef> {
    let mut next = cell.clone();
    let value = if axis_row { cell.row } else { cell.column };
    let mapped = if insert {
        if value >= index {
            value.checked_add(count)?
        } else {
            value
        }
    } else if value >= index && value < index + count {
        return None;
    } else if value >= index + count {
        value - count
    } else {
        value
    };
    if axis_row {
        next.row = mapped;
    } else {
        next.column = mapped;
    }
    Address::new(next.column, next.row).ok()?;
    Some(next)
}

pub fn translate_formula(formula: &str, d_col: i32, d_row: i32) -> Result<String> {
    rewrite_formula(
        formula,
        |cell| {
            let column = if cell.abs_column {
                cell.column as i32
            } else {
                cell.column as i32 + d_col
            };
            let row = if cell.abs_row {
                cell.row as i32
            } else {
                cell.row as i32 + d_row
            };
            if column < 1 || row < 1 {
                return None;
            }
            Address::new(column as u32, row as u32)
                .ok()
                .map(|address| CellRef {
                    start: cell.start,
                    end: cell.end,
                    file: cell.file.clone(),
                    column: address.column,
                    row: address.row,
                    abs_column: cell.abs_column,
                    abs_row: cell.abs_row,
                })
        },
        |_| None,
    )
}
