//! Replace live Word tables of contents with one-use markers before Pandoc
//! flattens Word content controls and field results into ordinary paragraphs.

use super::{STRICT_WORD_NS, WORD_NS, invalid};
use quick_xml::{events::Event, name::ResolveResult, reader::NsReader};
use std::{
    io::{self, Write},
    ops::Range,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

#[derive(Debug)]
pub(super) struct Replacement {
    pub part: String,
    pub xml: Vec<u8>,
    pub marker: String,
    pub count: usize,
}

pub(super) fn replace(part: &str, xml: &[u8]) -> io::Result<(Option<Replacement>, bool)> {
    let (ranges, prefix, unsupported) = toc_ranges(xml)?;
    if ranges.is_empty() {
        return Ok((None, unsupported));
    }
    let marker = format!("ZXOFFISHTOC{}Z", crate::converter::sha256(xml));
    let paragraph =
        format!("<{prefix}p><{prefix}r><{prefix}t>{marker}</{prefix}t></{prefix}r></{prefix}p>");
    let mut rewritten = Vec::new();
    let mut previous = 0;
    for range in &ranges {
        rewritten.extend_from_slice(&xml[previous..range.start]);
        rewritten.extend_from_slice(paragraph.as_bytes());
        previous = range.end;
    }
    rewritten.extend_from_slice(&xml[previous..]);
    Ok((
        Some(Replacement {
            part: part.into(),
            xml: rewritten,
            marker,
            count: ranges.len(),
        }),
        unsupported,
    ))
}

#[derive(Default)]
struct BodyBlock {
    start: usize,
    control: bool,
    paragraph: bool,
    gallery: bool,
    heading: bool,
    toc_fields: usize,
    unrelated: bool,
}

struct Field {
    start: usize,
    instruction: String,
    separated: bool,
}

fn is_toc(instruction: &str) -> bool {
    let mut words = instruction.split_ascii_whitespace();
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("TOC"))
        && !words.any(|word| word.eq_ignore_ascii_case("\\c") || word.eq_ignore_ascii_case("\\a"))
}

fn toc_ranges(xml: &[u8]) -> io::Result<(Vec<Range<usize>>, String, bool)> {
    let mut reader = NsReader::from_reader(xml);
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut prefix = String::new();
    let mut body_depth = None;
    let mut block = BodyBlock::default();
    let mut elements: Vec<String> = Vec::new();
    let mut fields: Vec<Field> = Vec::new();
    let mut unsupported = false;
    loop {
        let position = reader.buffer_position() as usize;
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|_| invalid("The Word table of contents could not be inspected."))?;
        let word = matches!(namespace, ResolveResult::Bound(ns) if matches!(ns.as_ref(), WORD_NS | STRICT_WORD_NS));
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let local = element.local_name();
                let name = if word { local.as_ref() } else { "" };
                let depth = elements.len();
                if depth == 1 && name == "body" && !empty {
                    let qname = element.name();
                    prefix = qname.as_ref().strip_suffix("body").unwrap_or("").to_owned();
                    body_depth = Some(depth + 1);
                }
                if let Some(body) = body_depth {
                    if depth == body {
                        if name != "p" {
                            unsupported |= fields.iter().any(|field| is_toc(&field.instruction));
                            fields.clear();
                        }
                        block = BodyBlock {
                            start: position,
                            control: name == "sdt",
                            paragraph: name == "p",
                            ..BodyBlock::default()
                        };
                    }
                    let attr = |local: &str| {
                        element.attributes().flatten().find_map(|attribute| {
                            let (ns, name) = reader.resolver().resolve_attribute(attribute.key);
                            (matches!(ns, ResolveResult::Bound(ns) if matches!(ns.as_ref(), WORD_NS | STRICT_WORD_NS))
                                && name.as_ref() == local)
                                .then(|| attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|value| value.into_owned()))
                                .flatten()
                        })
                    };
                    let direct_control_paragraph = block.control
                        && elements
                            .get(body + 1)
                            .is_some_and(|parent| parent == "sdtContent")
                        && elements.get(body + 2).is_some_and(|parent| parent == "p");
                    match name {
                        "docPartGallery" if block.control && depth == body + 3 => {
                            block.gallery = attr("val").is_some_and(|value| {
                                value.eq_ignore_ascii_case("Table of Contents")
                            });
                        }
                        "p" if block.control && depth == body + 2 => block.heading = false,
                        "pStyle" if direct_control_paragraph && fields.is_empty() => {
                            block.heading = attr("val")
                                .is_some_and(|value| value.eq_ignore_ascii_case("TOCHeading"));
                        }
                        "fldSimple"
                            if (block.paragraph || direct_control_paragraph)
                                && fields.is_empty() =>
                        {
                            if attr("instr").as_deref().is_some_and(is_toc) {
                                block.toc_fields += 1;
                            } else {
                                block.unrelated = true;
                            }
                        }
                        "fldChar" if block.paragraph || direct_control_paragraph => {
                            match attr("fldCharType").as_deref() {
                                Some("begin") => fields.push(Field {
                                    start: block.start,
                                    instruction: String::new(),
                                    separated: false,
                                }),
                                Some("separate") => {
                                    if let Some(field) = fields.last_mut() {
                                        field.separated = true;
                                    }
                                }
                                Some("end") => {
                                    if let Some(field) = fields.pop()
                                        && fields.is_empty()
                                    {
                                        if is_toc(&field.instruction) {
                                            if field.start == block.start {
                                                block.toc_fields += 1;
                                            } else {
                                                // Outside a content control the bounds of a cached TOC
                                                // across multiple paragraphs can be ambiguous.
                                                unsupported = true;
                                            }
                                        } else {
                                            block.unrelated = true;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        "t" if (block.control || block.paragraph)
                            && fields.is_empty()
                            && !block.heading
                            && !elements.iter().any(|name| name == "fldSimple") =>
                        {
                            block.unrelated = true;
                        }
                        "tbl" | "drawing" | "pict" | "object" | "altChunk" | "ins" | "del"
                        | "commentRangeStart" | "commentRangeEnd"
                            if block.control || block.paragraph =>
                        {
                            block.unrelated = true
                        }
                        _ => {}
                    }
                }
                if !empty {
                    elements.push(name.to_owned());
                }
            }
            Event::Text(text) if elements.last().is_some_and(|name| name == "instrText") => {
                if let Some(field) = fields.last_mut()
                    && !field.separated
                    && field.instruction.len() <= 4096
                {
                    let remaining = 4097 - field.instruction.len();
                    field.instruction.extend(text.chars().take(remaining));
                }
            }
            Event::End(_) => {
                elements.pop();
                if let Some(body) = body_depth {
                    if elements.len() == body {
                        if block.toc_fields == 1
                            && !block.unrelated
                            && fields.is_empty()
                            && (block.paragraph || block.gallery)
                        {
                            ranges.push(block.start..reader.buffer_position() as usize);
                        } else if block.toc_fields > 0 || block.gallery {
                            unsupported = true;
                        }
                    } else if elements.len() < body {
                        break;
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    unsupported |= fields.iter().any(|field| is_toc(&field.instruction));
    Ok((ranges, prefix, unsupported))
}

pub(super) fn package(source: &[u8], replacement: &Replacement) -> io::Result<Vec<u8>> {
    let mut archive = ZipArchive::new(io::Cursor::new(source))?;
    let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if entry.is_dir() {
            continue;
        }
        if entry.name() == replacement.part {
            writer.start_file(
                entry.name(),
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )?;
            writer.write_all(&replacement.xml)?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    let bytes = writer.finish()?.into_inner();
    if bytes.len() as u64 > super::SOURCE_LIMIT {
        return Err(invalid("The staged DOCX exceeds the 128 MiB source limit."));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_ambiguous_controls_and_replaces_only_a_confirmed_toc() {
        let xml = format!(
            r#"<x:document xmlns:x="{WORD_NS}"><x:body>
<x:sdt><x:sdtPr><x:docPartObj><x:docPartGallery x:val="Table of Contents"/></x:docPartObj></x:sdtPr><x:sdtContent>
<x:p><x:r><x:t>Keep this unrelated text</x:t></x:r></x:p>
</x:sdtContent></x:sdt>
<x:sdt><x:sdtPr><x:docPartObj><x:docPartGallery x:val="Table of Contents"/></x:docPartObj></x:sdtPr><x:sdtContent>
<x:p><x:pPr><x:pStyle x:val="TOCHeading"/></x:pPr><x:r><x:t>Original heading</x:t></x:r></x:p>
<x:p><x:r><x:fldChar x:fldCharType="begin"/></x:r><x:r><x:instrText> TO</x:instrText></x:r><x:r><x:instrText>C \o "1-6" </x:instrText></x:r><x:r><x:fldChar x:fldCharType="separate"/></x:r><x:r><x:t>Outdated 4</x:t></x:r></x:p>
<x:p><x:r><x:fldChar x:fldCharType="end"/></x:r></x:p>
</x:sdtContent></x:sdt>
<x:p><x:r><x:t>Keep neighboring paragraph</x:t></x:r></x:p>
</x:body></x:document>"#
        );
        let (replacement, unsupported) = replace("word/document.xml", xml.as_bytes()).unwrap();
        assert!(unsupported);
        let replacement = replacement.unwrap();
        assert_eq!(replacement.count, 1);
        let body = String::from_utf8(replacement.xml).unwrap();
        assert!(body.contains(&format!("<x:t>{}</x:t>", replacement.marker)));
        assert!(body.contains("Keep this unrelated text"));
        assert!(body.contains("Keep neighboring paragraph"));
        assert!(!body.contains("Outdated 4"));
    }
}
