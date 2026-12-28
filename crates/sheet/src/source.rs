use crate::error::{Error, Result};
use crate::token::parse_key;

pub fn newline(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

pub fn section(source: &str, key: &str) -> Option<(usize, usize, usize)> {
    let mut offset = 0;
    let mut header = None;
    for line in source.split_inclusive('\n') {
        if !line.starts_with([' ', '#']) && !line.trim().is_empty() {
            if let Some((start, body)) = header {
                return Some((start, body, offset));
            }
            if parse_key(line, 1).is_ok_and(|(k, _)| k == key) {
                header = Some((offset, offset + line.len()));
            }
        }
        offset += line.len();
    }
    header.map(|(start, body)| (start, body, source.len()))
}

pub fn insert(source: &mut String, offset: usize, lines: &str, nl: &str) {
    if offset == source.len() && !source.ends_with('\n') {
        source.push_str(nl);
        source.push_str(lines);
    } else {
        source.insert_str(offset, &format!("{lines}{nl}"));
    }
}

pub fn replace_version(source: &str, version: u32) -> Result<String> {
    let mut found = false;
    let mut out = String::new();
    for line in source.split_inclusive('\n') {
        if !found
            && !line.starts_with([' ', '#'])
            && parse_key(line, 1).is_ok_and(|(k, _)| k == "version")
        {
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let body = line.trim_end_matches(['\r', '\n']);
            let Some((_, rest)) = body.split_once(':') else {
                return Err(Error::new("version", "missing version"));
            };
            let spaces = rest.len() - rest.trim_start().len();
            out.push_str("version:");
            out.push_str(&" ".repeat(spaces.max(1)));
            out.push_str(&version.to_string());
            if rest
                .trim_start()
                .chars()
                .skip_while(|ch| ch.is_ascii_digit() || *ch == '.')
                .any(|ch| !ch.is_whitespace())
            {
                // Keep any trailing spaces after the version token.
                let token = rest.trim_start();
                let digits = token
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                    .count();
                out.push_str(&token[digits..]);
            } else {
                let token = rest.trim_start();
                let digits = token
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                    .count();
                out.push_str(&token[digits..]);
            }
            out.push_str(ending);
            found = true;
        } else {
            out.push_str(line);
        }
    }
    if !found {
        return Err(Error::new("version", "missing version"));
    }
    Ok(out)
}

pub fn ensure_v2(source: &str) -> Result<String> {
    let draft_version = crate::parse_document(source)?.version;
    if draft_version >= 2 {
        Ok(source.to_string())
    } else {
        replace_version(source, 2)
    }
}

pub fn upsert_block(
    source: &str,
    key: &str,
    body_lines: &[String],
    before: &[&str],
) -> Result<String> {
    let nl = newline(source);
    let mut candidate = source.to_string();
    if let Some((start, body, end)) = section(&candidate, key) {
        if body_lines.is_empty() {
            candidate.replace_range(start..end, "");
        } else {
            let mut block = format!("{key}:{nl}");
            for line in body_lines {
                block.push_str(line);
                block.push_str(nl);
            }
            if !source.ends_with('\n') && end == source.len() {
                block.truncate(block.len() - nl.len());
            }
            candidate.replace_range(start..end, &block);
            let _ = body;
        }
    } else if !body_lines.is_empty() {
        let offset = before
            .iter()
            .filter_map(|name| section(&candidate, name).map(|item| item.0))
            .min()
            .unwrap_or(candidate.len());
        let mut block = format!("{key}:");
        for line in body_lines {
            block.push_str(nl);
            block.push_str(line);
        }
        insert(&mut candidate, offset, &block, nl);
        if !source.ends_with('\n') && candidate.ends_with(nl) {
            candidate.truncate(candidate.len() - nl.len());
        }
    }
    Ok(candidate)
}

pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) start: usize,
    pub(crate) header_end: usize,
    pub(crate) value_start: usize,
    pub(crate) end: usize,
}

impl Field {
    pub(crate) fn body(&self) -> std::ops::Range<usize> {
        self.header_end..self.end
    }
}

/// Find direct keys in an already validated TOON object. Trailing trivia belongs to the enclosing
/// object, so replacing or deleting a field does not consume subsequent comments or blank lines.
pub(crate) fn fields(source: &str, body: std::ops::Range<usize>, indent: usize) -> Vec<Field> {
    let mut fields = Vec::<Field>::new();
    let mut offset = body.start;
    for line in source[body].split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let content = line.trim_start_matches(' ');
        if content.trim().is_empty() || content.starts_with('#') {
            continue;
        }
        let depth = line.len() - content.len();
        if depth == indent
            && let Ok((key, key_end)) = crate::token::parse_key(content, 1)
            && let Some(colon) = content[key_end..].find(':')
        {
            fields.push(Field {
                key,
                start,
                header_end: offset,
                value_start: start + indent + key_end + colon + 1,
                end: offset,
            });
        } else if depth > indent
            && let Some(field) = fields.last_mut()
        {
            field.end = offset;
        }
    }
    fields
}
