use crate::address::{Address, MergeRange};
use crate::error::{Error, Result};

/// Check that a formula stays inside the P4-01 subset.
pub fn validate_formula(address: &str, formula: &str) -> Result<()> {
    parse(address, formula, None)
}

/// Direct cell references and SUM rectangles, without materializing ranges.
pub fn precedents(formula: &str) -> Result<Vec<MergeRange>> {
    let mut ranges = Vec::new();
    parse("formula", formula, Some(&mut ranges))?;
    Ok(ranges)
}

fn parse(address: &str, formula: &str, ranges: Option<&mut Vec<MergeRange>>) -> Result<()> {
    if !formula.starts_with('=') {
        return Err(Error::address(address, "formula must start with '='"));
    }
    // Bound recursive descent and the expression tree handed to the engine.
    if formula.len() > 4096 || formula.bytes().filter(|b| b"(-+*/".contains(b)).count() > 64 {
        return Err(Error::address(address, "formula is too complex"));
    }
    let mut parser = Parser {
        input: formula.as_bytes(),
        pos: 1,
        ranges,
        address,
    };
    parser.skip_spaces();
    parser.parse_expr()?;
    parser.skip_spaces();
    if parser.pos != parser.input.len() {
        return Err(Error::address(
            address,
            format!("unsupported formula syntax in {formula}"),
        ));
    }
    Ok(())
}

struct Parser<'a, 'b> {
    ranges: Option<&'b mut Vec<MergeRange>>,
    input: &'a [u8],
    pos: usize,
    address: &'a str,
}

impl Parser<'_, '_> {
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
            Some(b) if b.is_ascii_digit() || b == b'.' => self.parse_number(),
            Some(b) if b.is_ascii_alphabetic() => self.parse_name(),
            Some(b'!') => Err(Error::address(
                self.address,
                "external sheet references are outside the supported subset",
            )),
            _ => Err(Error::address(self.address, "unsupported formula syntax")),
        }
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

    fn parse_name(&mut self) -> Result<()> {
        let start = self.pos;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphabetic()) {
            self.pos += 1;
        }
        let letters = &self.input[start..self.pos];
        if self.peek() == Some(b'!') {
            return Err(Error::address(
                self.address,
                "external sheet references are outside the supported subset",
            ));
        }
        if self.peek() == Some(b'(') {
            let name = std::str::from_utf8(letters).unwrap_or("");
            if !name.eq_ignore_ascii_case("SUM") {
                return Err(Error::address(
                    self.address,
                    format!("function {name} is outside the supported subset"),
                ));
            }
            self.pos += 1;
            self.skip_spaces();
            let first = self.parse_cell_ref_from_here()?;
            self.skip_spaces();
            self.expect(b':')?;
            self.skip_spaces();
            let last = self.parse_cell_ref_from_here()?;
            self.skip_spaces();
            self.expect(b')')?;
            let area = u64::from(first.column.abs_diff(last.column) + 1)
                * u64::from(first.row.abs_diff(last.row) + 1);
            if area > 1_048_576 {
                return Err(Error::address(self.address, "SUM range is too large"));
            }
            if let Some(ranges) = &mut self.ranges {
                ranges.push(MergeRange {
                    start: Address::new(first.column.min(last.column), first.row.min(last.row))?,
                    end: Address::new(first.column.max(last.column), first.row.max(last.row))?,
                });
            }
            return Ok(());
        }
        // Cell reference: letters already consumed, now digits.
        if !matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            let name = std::str::from_utf8(letters).unwrap_or("");
            return Err(Error::address(
                self.address,
                format!("unsupported formula name {name}"),
            ));
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.input[start..self.pos]).unwrap_or("");
        let addr = Address::parse(&text.to_ascii_uppercase()).map_err(|_| {
            Error::address(self.address, format!("invalid formula reference {text}"))
        })?;
        if let Some(ranges) = &mut self.ranges {
            ranges.push(MergeRange {
                start: addr,
                end: addr,
            });
        }
        Ok(())
    }

    fn parse_cell_ref_from_here(&mut self) -> Result<Address> {
        let start = self.pos;
        if !matches!(self.peek(), Some(b) if b.is_ascii_alphabetic()) {
            return Err(Error::address(
                self.address,
                "SUM requires a rectangular A1 range",
            ));
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_alphabetic()) {
            self.pos += 1;
        }
        if !matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            return Err(Error::address(
                self.address,
                "SUM requires a rectangular A1 range",
            ));
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.input[start..self.pos]).unwrap_or("");
        Address::parse(&text.to_ascii_uppercase())
            .map_err(|_| Error::address(self.address, format!("invalid formula reference {text}")))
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
