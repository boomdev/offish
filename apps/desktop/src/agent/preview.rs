//! Only the top-level summary is suitable for provisional chat display.
//! A connector must still validate its complete result before committing an answer.
const PREVIEW_SCAN_LIMIT: usize = 64 * 1024;
const MAX_PREVIEW_DEPTH: u32 = 8;
const SUMMARY_LIMIT: usize = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nest {
    Object,
    Array,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    Start,
    Fence,
    Key,
    Colon,
    Value,
    After,
    String,
    Literal,
    Number,
}

pub(super) struct SummaryPreview {
    summary: String,
    emitted: usize,
    blocked: bool,
    closed: bool,
    summary_done: bool,
    scanned: usize,
    depth: u32,
    stack: Vec<Nest>,
    mode: ScanMode,
    summary_string: bool,
    collecting_key: bool,
    key: String,
    escape: u8,
    high: Option<u16>,
    hex: String,
    literal: &'static str,
    literal_at: usize,
    saw_digit: bool,
    after_comma: bool,
}

impl Default for SummaryPreview {
    fn default() -> Self {
        Self {
            summary: String::new(),
            emitted: 0,
            blocked: false,
            closed: false,
            summary_done: false,
            scanned: 0,
            depth: 0,
            stack: Vec::new(),
            mode: ScanMode::Start,
            summary_string: false,
            collecting_key: false,
            key: String::new(),
            escape: 0,
            high: None,
            hex: String::new(),
            literal: "",
            literal_at: 0,
            saw_digit: false,
            after_comma: false,
        }
    }
}

impl SummaryPreview {
    pub(super) fn close(&mut self) {
        self.closed = true;
    }

    pub(super) fn push(&mut self, delta: &str, secret: &str) -> Option<String> {
        self.push_filtered(delta, &[secret])
    }

    pub(super) fn push_filtered(&mut self, delta: &str, secrets: &[&str]) -> Option<String> {
        if self.blocked || self.closed || delta.is_empty() {
            return None;
        }
        for ch in delta.chars() {
            self.scanned = self.scanned.saturating_add(ch.len_utf8());
            if !self.summary_string && !self.summary_done && self.scanned > PREVIEW_SCAN_LIMIT {
                self.blocked = true;
                return None;
            }
            if self.feed(ch).is_err() {
                self.blocked = true;
                return None;
            }
            if self.closed {
                break;
            }
        }
        self.emit(secrets)
    }

    fn emit(&mut self, secrets: &[&str]) -> Option<String> {
        if secrets
            .iter()
            .any(|secret| !secret.is_empty() && self.summary[self.emitted..].contains(secret))
        {
            self.blocked = true;
            return None;
        }
        let hold = if self.summary_done {
            0
        } else {
            secrets
                .iter()
                .map(|secret| trailing_secret_prefix(&self.summary[self.emitted..], secret))
                .max()
                .unwrap_or(0)
        };
        let mut end = self.summary.len().saturating_sub(hold);
        while end > 0 && !self.summary.is_char_boundary(end) {
            end -= 1;
        }
        if end < self.emitted || !self.summary.is_char_boundary(self.emitted) {
            self.blocked = true;
            return None;
        }
        let next = self.summary[self.emitted..end].to_owned();
        self.emitted = end;
        if next.is_empty() { None } else { Some(next) }
    }

    fn feed(&mut self, ch: char) -> Result<(), ()> {
        let mut pending = Some(ch);
        while let Some(current) = pending.take() {
            pending = self.step(current)?;
            if self.closed {
                break;
            }
        }
        Ok(())
    }

    fn step(&mut self, ch: char) -> Result<Option<char>, ()> {
        if ch.is_ascii_whitespace()
            && !matches!(
                self.mode,
                ScanMode::String | ScanMode::Literal | ScanMode::Number
            )
        {
            return Ok(None);
        }
        match self.mode {
            ScanMode::Start if ch == '`' => {
                self.key.push(ch);
                self.mode = ScanMode::Fence;
                Ok(None)
            }
            ScanMode::Fence if ch != '{' => {
                self.key.push(ch);
                if !"```json".starts_with(&self.key) {
                    return Err(());
                }
                Ok(None)
            }
            ScanMode::Start | ScanMode::Fence => {
                if ch != '{' || !matches!(self.key.as_str(), "" | "```" | "```json") {
                    return Err(());
                }
                self.enter(Nest::Object)?;
                Ok(None)
            }
            ScanMode::Key => {
                if ch == '}' && !self.after_comma && self.key.is_empty() {
                    self.leave()?;
                    return Ok(None);
                }
                if ch != '"' {
                    return Err(());
                }
                self.collecting_key = true;
                self.key.clear();
                self.begin_string();
                Ok(None)
            }
            ScanMode::Colon => {
                if ch != ':' {
                    return Err(());
                }
                self.mode = ScanMode::Value;
                Ok(None)
            }
            ScanMode::Value => self.begin_value(ch),
            ScanMode::After => match ch {
                ',' => {
                    self.after_comma = true;
                    self.mode = if self.stack.last() == Some(&Nest::Array) {
                        ScanMode::Value
                    } else {
                        ScanMode::Key
                    };
                    Ok(None)
                }
                '}' | ']' => self.leave_with(ch),
                _ => Err(()),
            },
            ScanMode::String => {
                if self.string_char(ch)? {
                    self.finish_string()?;
                }
                Ok(None)
            }
            ScanMode::Literal => {
                let expected = self.literal.as_bytes()[self.literal_at] as char;
                if ch != expected {
                    return Err(());
                }
                self.literal_at += 1;
                if self.literal_at == self.literal.len() {
                    self.mode = ScanMode::After;
                    self.after_comma = false;
                }
                Ok(None)
            }
            ScanMode::Number => {
                if ch.is_ascii_digit() {
                    self.saw_digit = true;
                    return Ok(None);
                }
                if matches!(ch, '-' | '+' | '.' | 'e' | 'E') {
                    return Ok(None);
                }
                if !self.saw_digit {
                    return Err(());
                }
                self.mode = ScanMode::After;
                self.after_comma = false;
                Ok(Some(ch))
            }
        }
    }

    fn begin_value(&mut self, ch: char) -> Result<Option<char>, ()> {
        self.after_comma = false;
        match ch {
            '"' => {
                self.summary_string = self.depth == 1
                    && self.stack.last() == Some(&Nest::Object)
                    && self.key == "summary";
                self.collecting_key = false;
                self.begin_string();
                Ok(None)
            }
            '{' => {
                self.enter(Nest::Object)?;
                Ok(None)
            }
            '[' => {
                self.enter(Nest::Array)?;
                self.mode = ScanMode::Value;
                Ok(None)
            }
            't' => self.begin_literal("true", ch),
            'f' => self.begin_literal("false", ch),
            'n' => self.begin_literal("null", ch),
            '-' | '0'..='9' => {
                self.mode = ScanMode::Number;
                self.saw_digit = ch.is_ascii_digit();
                Ok(None)
            }
            _ => Err(()),
        }
    }

    fn begin_literal(&mut self, word: &'static str, ch: char) -> Result<Option<char>, ()> {
        self.literal = word;
        self.literal_at = 0;
        self.mode = ScanMode::Literal;
        self.step(ch)
    }

    fn begin_string(&mut self) {
        self.mode = ScanMode::String;
        self.escape = 0;
        self.hex.clear();
    }

    fn finish_string(&mut self) -> Result<(), ()> {
        if self.high.is_some() {
            return Err(());
        }
        if self.collecting_key {
            self.collecting_key = false;
            self.mode = ScanMode::Colon;
            return Ok(());
        }
        let summary = self.summary_string;
        self.summary_string = false;
        self.mode = ScanMode::After;
        self.after_comma = false;
        if summary {
            self.summary_done = true;
            self.closed = true;
        }
        Ok(())
    }

    fn enter(&mut self, kind: Nest) -> Result<(), ()> {
        if self.depth >= MAX_PREVIEW_DEPTH {
            return Err(());
        }
        self.depth += 1;
        self.stack.push(kind);
        self.mode = if kind == Nest::Object {
            ScanMode::Key
        } else {
            ScanMode::Value
        };
        self.after_comma = false;
        self.key.clear();
        Ok(())
    }

    fn leave(&mut self) -> Result<(), ()> {
        self.stack.pop().ok_or(())?;
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 && !self.summary_done {
            return Err(());
        }
        self.mode = ScanMode::After;
        self.after_comma = false;
        Ok(())
    }

    fn leave_with(&mut self, ch: char) -> Result<Option<char>, ()> {
        let expected = match self.stack.last() {
            Some(Nest::Object) if ch == '}' => true,
            Some(Nest::Array) if ch == ']' => true,
            _ => false,
        };
        if !expected {
            return Err(());
        }
        self.leave()?;
        Ok(None)
    }

    fn string_char(&mut self, ch: char) -> Result<bool, ()> {
        match self.escape {
            1 => {
                self.escape = 0;
                if ch == 'u' {
                    self.escape = 2;
                    self.hex.clear();
                    return Ok(false);
                }
                if self.high.is_some() {
                    return Err(());
                }
                let decoded = match ch {
                    '"' | '\\' | '/' => ch,
                    'b' => '\u{0008}',
                    'f' => '\u{000c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => return Err(()),
                };
                self.push_decoded(decoded)?;
                Ok(false)
            }
            2 => {
                if !ch.is_ascii_hexdigit() {
                    return Err(());
                }
                self.hex.push(ch);
                if self.hex.len() < 4 {
                    return Ok(false);
                }
                let code = u16::from_str_radix(&self.hex, 16).map_err(|_| ())?;
                self.hex.clear();
                self.escape = 0;
                self.push_code(code)?;
                Ok(false)
            }
            _ => {
                if ch == '\\' {
                    self.escape = 1;
                    return Ok(false);
                }
                if ch == '"' {
                    return Ok(true);
                }
                if (ch as u32) < 0x20 || self.high.is_some() {
                    return Err(());
                }
                self.push_decoded(ch)?;
                Ok(false)
            }
        }
    }

    fn push_code(&mut self, code: u16) -> Result<(), ()> {
        if (0xD800..=0xDBFF).contains(&code) {
            if self.high.is_some() {
                return Err(());
            }
            self.high = Some(code);
            return Ok(());
        }
        if (0xDC00..=0xDFFF).contains(&code) {
            let Some(high) = self.high.take() else {
                return Err(());
            };
            let point = 0x10000 + (((high as u32 - 0xD800) << 10) | (code as u32 - 0xDC00));
            let Some(decoded) = char::from_u32(point) else {
                return Err(());
            };
            return self.push_decoded(decoded);
        }
        if self.high.is_some() {
            return Err(());
        }
        let Some(decoded) = char::from_u32(code as u32) else {
            return Err(());
        };
        self.push_decoded(decoded)
    }

    fn push_decoded(&mut self, ch: char) -> Result<(), ()> {
        if self.collecting_key {
            if self.key.len() >= 64 {
                return Err(());
            }
            self.key.push(ch);
        } else if self.summary_string {
            if self.summary.len().saturating_add(ch.len_utf8()) > SUMMARY_LIMIT {
                return Err(());
            }
            self.summary.push(ch);
        }
        Ok(())
    }
}

fn trailing_secret_prefix(text: &str, secret: &str) -> usize {
    if secret.len() < 2 || text.is_empty() {
        return 0;
    }
    let text_bytes = text.as_bytes();
    let secret_bytes = secret.as_bytes();
    let max = (secret_bytes.len() - 1).min(text_bytes.len());
    for size in (1..=max).rev() {
        let start = text_bytes.len() - size;
        if text.is_char_boundary(start) && secret_bytes.starts_with(&text_bytes[start..]) {
            return size;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_top_level_summary_streams_even_with_fences_or_nested_changes() {
        let mut preview = SummaryPreview::default();
        for part in [
            "``",
            "`js",
            "on\n",
            r#"{"changes":[{"summary":"private"}],"summary":"#,
        ] {
            assert_eq!(preview.push(part, ""), None);
        }
        let long = "x".repeat(8192);
        assert_eq!(preview.push(&format!("\"{long}"), ""), Some(long));
        assert_eq!(
            preview.push(r#"!","replacement":"private"}```"#, ""),
            Some("!".into())
        );
        assert_eq!(preview.push("late text", ""), None);
    }

    #[test]
    fn summary_preview_decodes_split_escapes_and_suppresses_credentials() {
        let raw = r#"{"requires_edit":false,"summary":"A\nB\\C\"D\u0045\uD83D\uDE00"}"#;
        let expected = "A\nB\\C\"D\u{0045}\u{1F600}";
        for boundary in 0..=raw.len() {
            let mut preview = SummaryPreview::default();
            let mut shown = String::new();
            for part in [&raw[..boundary], &raw[boundary..]] {
                if let Some(next) = preview.push(part, "") {
                    shown.push_str(&next);
                }
            }
            assert_eq!(shown, expected, "split at {boundary}");
        }
        assert!(!expected.contains('{'));

        let mut leaked = String::new();
        let escaped = r#"{"summary":"prefix \u0073ekret-token"}"#;
        for boundary in 0..=escaped.len() {
            let mut hidden = SummaryPreview::default();
            leaked.clear();
            for part in [&escaped[..boundary], &escaped[boundary..]] {
                if let Some(next) = hidden.push(part, "sekret-token") {
                    leaked.push_str(&next);
                }
            }
            assert!(
                !leaked.contains("sekret-token"),
                "escaped split at {boundary}"
            );
        }
        let secret = "k".repeat(180);
        let shown = SummaryPreview::default()
            .push(r#"{"summary":"Hi"}"#, &secret)
            .unwrap();
        assert_eq!(shown, "Hi");
        assert!(
            SummaryPreview::default()
                .push("{\"summary\":\"bad\nb\"}", "")
                .is_none()
        );
        assert!(
            SummaryPreview::default()
                .push(r#"{"summary":{"nested":true}}"#, "")
                .is_none()
        );
        let mut huge = SummaryPreview::default();
        assert!(huge.push(&" ".repeat(PREVIEW_SCAN_LIMIT + 1), "").is_none());
        let exact = format!("{{\"summary\":\"{}\"}}", "a".repeat(SUMMARY_LIMIT));
        assert_eq!(
            SummaryPreview::default().push(&exact, "").unwrap(),
            "a".repeat(SUMMARY_LIMIT)
        );
        let over = format!("{{\"summary\":\"{}é\"}}", "a".repeat(SUMMARY_LIMIT - 1));
        assert!(SummaryPreview::default().push(&over, "").is_none());
    }
}
