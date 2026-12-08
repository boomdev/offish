//! PDF import: per-page Poppler text, geometry, offline OCR, and one published folder.

use crate::converter::{self, ImportControl};
use crate::workspace::Workspace;
use pulldown_cmark::{Event, Options, Parser, Tag};
use quick_xml::{events::Event as XmlEvent, reader::Reader};
use std::{collections::BTreeMap, io, path::Path};
#[cfg(target_os = "linux")]
use std::{env, fs};

const LABEL: &str = "PDF import";
const PAGE_LIMIT: u32 = 10_000;
const GEOMETRY_XML_LIMIT: usize = 16 * 1024 * 1024;
const XML_DEPTH: usize = 128;
const TEXT_COMMAND: &str = "pdftotext -layout -f PAGE -l PAGE /input/source.pdf -";
const BBOX_COMMAND: &str = "pdftotext -bbox-layout -f PAGE -l PAGE /input/source.pdf -";
const RENDER_COMMAND: &str =
    "pdftoppm -r 300 -png -f PAGE -l PAGE -singlefile /input/source.pdf /tmp/scratch/page";
const OCR_COMMAND: &str = "tesseract /tmp/scratch/page.png stdout -l eng";
const GAP_REASON: &str = "Inter-word gaps on rows whose starting midpoints are at least 8 pt apart overlap horizontally by at least 36 pt.";
const GEOMETRY_REASON: &str =
    "Word geometry was unavailable or unusable, so reading order could not be checked.";
const LAYOUT_LOSS: &str = "Page layout is not reconstructed. Text stays under its original page heading, and columns, positions, and images are not rebuilt.";

#[cfg(target_os = "linux")]
const EXTRACT_SCRIPT: &str = r#"set -eu
finish() {
  tar -C /output -cf - .
}
usable_file() {
  local line trimmed
  while IFS= read -r line || [ -n "$line" ]; do
    trimmed=$line
    # Same UTF-8 set as Rust usable_text, independent of the C.UTF-8 space class.
    # Bash leaves U+00A0, U+0085, U+2007 and U+202F after [[:space:]] removal.
    trimmed=${trimmed//[$' \t\v\f\r']/}
    trimmed=${trimmed//[$'\u0001'-$'\u001f']/}
    trimmed=${trimmed//$'\u007f'/}
    trimmed=${trimmed//[$'\u0080'-$'\u009f']/}
    trimmed=${trimmed//$'\u00a0'/}
    trimmed=${trimmed//$'\u1680'/}
    trimmed=${trimmed//[$'\u2000'-$'\u200a']/}
    trimmed=${trimmed//$'\u2028'/}
    trimmed=${trimmed//$'\u2029'/}
    trimmed=${trimmed//$'\u202f'/}
    trimmed=${trimmed//$'\u205f'/}
    trimmed=${trimmed//$'\u3000'/}
    trimmed=${trimmed//$'\ufffd'/}
    trimmed=${trimmed//$'\ufffc'/}
    if [ -n "$trimmed" ]; then
      return 0
    fi
  done < "$1"
  return 1
}
if ! pdfinfo /input/source.pdf > /tmp/scratch/info.txt 2>/tmp/scratch/info.err; then
  encrypted=0
  while IFS= read -r line || [ -n "$line" ]; do
    lower=${line,,}
    case "$lower" in
      *encrypt*) encrypted=1 ;;
    esac
  done < /tmp/scratch/info.err
  if [ "$encrypted" -eq 1 ]; then
    printf '%s\n' encrypted > /output/failure
  else
    printf '%s\n' malformed > /output/failure
  fi
  finish
  exit 0
fi
encrypted_line=
pages=
while IFS= read -r line || [ -n "$line" ]; do
  lower=${line,,}
  case "$lower" in
    encrypted:*)
      encrypted_line=${lower#encrypted:}
      encrypted_line=${encrypted_line#"${encrypted_line%%[![:space:]]*}"}
      encrypted_line=${encrypted_line%"${encrypted_line##*[![:space:]]}"}
      ;;
    pages:*)
      pages=${lower#pages:}
      pages=${pages#"${pages%%[![:space:]]*}"}
      pages=${pages%%[[:space:]]*}
      ;;
  esac
done < /tmp/scratch/info.txt
case "$encrypted_line" in
  ""|no) ;;
  *) printf '%s\n' encrypted > /output/failure; finish; exit 0 ;;
esac
case "$pages" in
  ''|*[!0-9]*) printf '%s\n' malformed > /output/failure; finish; exit 0 ;;
esac
pages=$((10#$pages))
if [ "$pages" -lt 1 ]; then
  printf '%s\n' malformed > /output/failure
  finish
  exit 0
fi
if [ "$pages" -gt 10000 ]; then
  printf '%s\n' limit > /output/failure
  finish
  exit 0
fi
pdftotext -v > /output/version-pdftotext.txt 2>&1 || true
page=1
ocr_versions=0
while [ "$page" -le "$pages" ]; do
  printf -v id '%04d' "$page"
  layout="/output/p${id}-layout.txt"
  outcome="/output/p${id}-outcome.txt"
  if pdftotext -layout -f "$page" -l "$page" /input/source.pdf - > "$layout" 2>/tmp/scratch/page.err && usable_file "$layout"; then
    printf '%s\n' embedded > "$outcome"
    bbox="/output/p${id}-bbox.xml"
    if ! pdftotext -bbox-layout -f "$page" -l "$page" /input/source.pdf - > "$bbox" 2>/tmp/scratch/bbox.err; then
      printf '%s\n' missing > "/output/p${id}-geometry.txt"
    fi
  else
    if [ ! -x /usr/bin/pdftoppm ]; then
      printf '%s\n' prerequisite:pdftoppm > /output/failure
      finish
      exit 0
    fi
    if [ ! -x /usr/bin/tesseract ]; then
      printf '%s\n' prerequisite:tesseract > /output/failure
      finish
      exit 0
    fi
    if [ ! -f /usr/share/tessdata/eng.traineddata ]; then
      printf '%s\n' prerequisite:eng > /output/failure
      finish
      exit 0
    fi
    if [ "$ocr_versions" -eq 0 ]; then
      pdftoppm -v > /output/version-pdftoppm.txt 2>&1 || true
      tesseract --version > /output/version-tesseract.txt 2>&1 || true
      ocr_versions=1
    fi
    if ! pdftoppm -r 300 -png -f "$page" -l "$page" -singlefile /input/source.pdf /tmp/scratch/page 2>/tmp/scratch/render.err; then
      printf '%s\n' unreadable > "$outcome"
      printf '%s\n' 'The page could not be rendered for OCR.' > "/output/p${id}-reason.txt"
      : > "$layout"
    elif ! tesseract /tmp/scratch/page.png stdout -l eng > "$layout" 2>/tmp/scratch/ocr.err; then
      printf '%s\n' unreadable > "$outcome"
      printf '%s\n' 'OCR could not read this page.' > "/output/p${id}-reason.txt"
      : > "$layout"
    elif usable_file "$layout"; then
      printf '%s\n' ocr > "$outcome"
    else
      printf '%s\n' unreadable > "$outcome"
      printf '%s\n' 'OCR returned no usable text.' > "/output/p${id}-reason.txt"
    fi
  fi
  page=$((page + 1))
done
printf '%s\n' "$pages" > /output/page-count.txt
finish
"#;

#[derive(Clone, Debug, serde::Serialize)]
pub struct PageNote {
    pub page: u32,
    pub detail: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Imported {
    pub markdown_path: String,
    pub report_path: String,
    pub source_sha256: String,
    pub converter: String,
    pub command: String,
    pub warnings: Vec<PageNote>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug)]
struct Extraction {
    versions: Vec<String>,
    used_ocr: bool,
    used_geometry: bool,
    pages: Vec<SourcePage>,
}

#[derive(Clone, Debug)]
struct SourcePage {
    number: u32,
    text: String,
    kind: PageKind,
}

#[derive(Clone, Debug)]
enum PageKind {
    Embedded { geometry: Geometry },
    Ocr,
    Unreadable { reason: String },
}

#[derive(Clone, Debug)]
enum Geometry {
    #[cfg_attr(not(test), allow(dead_code))]
    Boxes(Vec<WordBox>),
    Xml(Vec<u8>),
    Unavailable,
}

#[derive(Clone, Copy, Debug)]
struct WordBox {
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
}

#[derive(Clone, Copy)]
struct OrderedY(f64);

impl PartialEq for OrderedY {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for OrderedY {}

impl PartialOrd for OrderedY {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrderedY {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[cfg(test)]
thread_local! {
    static BEFORE_PUBLICATION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[derive(Debug)]
enum GeometryFault {
    Unavailable,
    Fatal(io::Error),
}

pub fn import_pdf(
    workspace: &Workspace,
    source: &str,
    parent: &str,
    name: &str,
    control: &ImportControl,
) -> io::Result<Imported> {
    import_pdf_between(workspace, source, workspace, parent, name, control)
}

pub fn import_pdf_between(
    source_workspace: &Workspace,
    source: &str,
    destination_workspace: &Workspace,
    parent: &str,
    name: &str,
    control: &ImportControl,
) -> io::Result<Imported> {
    prerequisites()?;
    import_between_with(
        source_workspace,
        source,
        destination_workspace,
        parent,
        name,
        control,
        extract_isolated,
    )
}

#[cfg(windows)]
const POPPLER_PACKAGE: &str = "oschwartz10612.Poppler";
#[cfg(windows)]
const TESSERACT_PACKAGE: &str = "UB-Mannheim.TesseractOCR";
#[cfg(target_os = "linux")]
const POPPLER_PACKAGE: &str = "poppler";
#[cfg(target_os = "linux")]
const TESSERACT_PACKAGE: &str = "tesseract";

#[cfg(windows)]
fn prerequisites() -> io::Result<()> {
    for tool in ["pdftotext", "pdfinfo"] {
        converter::tool_on_path(tool, POPPLER_PACKAGE, LABEL)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn prerequisites() -> io::Result<()> {
    for (tool, package) in [
        ("pdftotext", "poppler"),
        ("pdfinfo", "poppler"),
        ("bwrap", "bubblewrap"),
        ("systemd-run", "systemd"),
        ("systemctl", "systemd"),
        ("bash", "bash"),
        ("tar", "tar"),
    ] {
        converter::tool_on_path(tool, package, LABEL)?;
    }
    Ok(())
}

fn import_between_with(
    source_workspace: &Workspace,
    source: &str,
    destination_workspace: &Workspace,
    parent: &str,
    name: &str,
    control: &ImportControl,
    convert: impl FnOnce(&[u8], &ImportControl) -> io::Result<Extraction>,
) -> io::Result<Imported> {
    let source_path = Path::new(source);
    if source.ends_with('/')
        || !source_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        return Err(converter::invalid(
            "Choose a PDF file. Other formats are not imported here.",
        ));
    }
    let stem = source_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| converter::invalid("Choose a PDF with a valid file name."))?;
    let markdown_name = format!("{stem}.md");
    let source_copy = "source/source.pdf";
    let report_path = "source/import-report.md";
    control.check()?;
    let destination = destination_workspace.prepare_import_destination(parent, name)?;
    let original = source_workspace.read_bounded(source, converter::SOURCE_LIMIT)?;
    let hash = converter::sha256(&original);
    control.check()?;
    let extraction = convert(&original, control)?;
    control.check()?;
    let again = source_workspace.read_bounded(source, converter::SOURCE_LIMIT)?;
    if again != original {
        return Err(converter::invalid(
            "The PDF changed during import. Nothing was published, and the original file was left in place.",
        ));
    }
    let rendered = render_document(&extraction, &hash, control)?;
    if rendered.markdown.len() > converter::MARKDOWN_LIMIT {
        return Err(converter::invalid(
            "The Markdown exceeds the 16 MiB editor limit. Nothing was published.",
        ));
    }
    reject_active_markup(&rendered.markdown)?;
    let source_key = source_copy.to_string();
    let mut bundle = BTreeMap::new();
    bundle.insert(markdown_name.clone(), rendered.markdown.into_bytes());
    bundle.insert(source_key.clone(), original);
    bundle.insert(report_path.to_string(), rendered.report.into_bytes());
    let warning = destination_workspace.publish_new_directory(
        parent,
        &destination,
        name,
        |root| converter::write_tree(root, &bundle),
        || {
            #[cfg(test)]
            if let Some(hook) = BEFORE_PUBLICATION.with(|hook| hook.borrow_mut().take()) {
                hook();
            }
            let again = source_workspace.read_bounded(source, converter::SOURCE_LIMIT)?;
            match bundle.get(&source_key) {
                Some(staged) if again.as_slice() == staged.as_slice() => control.begin_publication(),
                _ => Err(converter::invalid(
                    "The PDF changed during import. Nothing was published, and the original file was left in place.",
                )),
            }
        },
    )?;
    Ok(Imported {
        markdown_path: child_path(parent, name, &markdown_name),
        report_path: child_path(parent, name, report_path),
        source_sha256: hash,
        converter: rendered.converter,
        command: rendered.command,
        warnings: rendered.warnings,
        warning,
    })
}

fn child_path(parent: &str, name: &str, file: &str) -> String {
    match parent.is_empty() {
        true => format!("{name}/{file}"),
        false => format!("{parent}/{name}/{file}"),
    }
}

#[derive(Debug)]
struct Rendered {
    markdown: String,
    report: String,
    converter: String,
    command: String,
    warnings: Vec<PageNote>,
}

fn render_document(
    extraction: &Extraction,
    hash: &str,
    control: &ImportControl,
) -> io::Result<Rendered> {
    let mut assessed = Vec::new();
    for page in &extraction.pages {
        control.check()?;
        assessed.push(assess_page(page, control)?);
    }
    if assessed.is_empty()
        || assessed
            .iter()
            .all(|page| !usable_text(&page.text) || page.unreadable)
    {
        return Err(converter::invalid(
            "This PDF has no usable text. Nothing was published.",
        ));
    }
    let markdown = render_markdown(&assessed);
    let warnings: Vec<PageNote> = assessed
        .iter()
        .filter_map(|page| {
            page.warning.clone().map(|detail| PageNote {
                page: page.number,
                detail,
            })
        })
        .collect();
    let converter = extraction.versions.join("; ");
    let mut commands = vec![TEXT_COMMAND];
    if extraction.used_geometry {
        commands.push(BBOX_COMMAND);
    }
    if extraction.used_ocr {
        commands.push(RENDER_COMMAND);
        commands.push(OCR_COMMAND);
    }
    let command = commands.join("\n");
    let report = render_report(hash, &assessed, &converter, &commands, &warnings);
    Ok(Rendered {
        markdown,
        report,
        converter,
        command,
        warnings,
    })
}

struct AssessedPage {
    number: u32,
    text: String,
    outcome: String,
    warning: Option<String>,
    unreadable: bool,
}

fn assess_page(page: &SourcePage, control: &ImportControl) -> io::Result<AssessedPage> {
    control.check()?;
    match &page.kind {
        PageKind::Unreadable { reason } => Ok(AssessedPage {
            number: page.number,
            text: String::new(),
            outcome: format!("unreadable: {reason}"),
            warning: Some(format!("Page {} is unreadable: {reason}", page.number)),
            unreadable: true,
        }),
        PageKind::Ocr => Ok(AssessedPage {
            number: page.number,
            text: page_body(&page.text),
            outcome: "offline English OCR".to_string(),
            warning: None,
            unreadable: false,
        }),
        PageKind::Embedded { geometry } => {
            if !usable_text(&page.text) {
                let reason = "The extracted text was not usable.";
                return Ok(AssessedPage {
                    number: page.number,
                    text: String::new(),
                    outcome: format!("unreadable: {reason}"),
                    warning: Some(format!("Page {} is unreadable: {reason}", page.number)),
                    unreadable: true,
                });
            }
            let uncertain = match geometry {
                Geometry::Unavailable => Some(GEOMETRY_REASON.to_string()),
                Geometry::Boxes(words) => geometry_warning(words, control)?,
                Geometry::Xml(xml) => match parse_words(xml) {
                    Ok(words) => geometry_warning(&words, control)?,
                    Err(GeometryFault::Unavailable) => Some(GEOMETRY_REASON.to_string()),
                    Err(GeometryFault::Fatal(error)) => return Err(error),
                },
            };
            let warning = uncertain.map(|reason| {
                format!(
                    "Reading order on page {} is uncertain: {reason}",
                    page.number
                )
            });
            let mut outcome = "embedded text".to_string();
            if let Some(warning) = &warning {
                outcome = format!("embedded text. {warning}");
            }
            Ok(AssessedPage {
                number: page.number,
                text: page_body(&page.text),
                outcome,
                warning,
                unreadable: false,
            })
        }
    }
}

fn geometry_warning(words: &[WordBox], control: &ImportControl) -> io::Result<Option<String>> {
    if words.is_empty() {
        return Ok(Some(GEOMETRY_REASON.to_string()));
    }
    Ok(if reading_order_uncertain(words, control)? {
        Some(GAP_REASON.to_string())
    } else {
        None
    })
}

fn page_body(text: &str) -> String {
    text.trim_end_matches(['\n', '\r', '\u{000c}']).to_string()
}

fn render_markdown(pages: &[AssessedPage]) -> String {
    let mut markdown = String::new();
    for page in pages {
        if !markdown.is_empty() {
            markdown.push('\n');
        }
        markdown.push_str(&format!("# Page {}\n", page.number));
        if let Some(warning) = &page.warning {
            markdown.push_str(&format!("\n> {warning}\n"));
        }
        if !page.text.is_empty() {
            markdown.push('\n');
            markdown.push_str(&escape_pdf_text(&page.text));
            if !markdown.ends_with('\n') {
                markdown.push('\n');
            }
        }
    }
    markdown
}

fn render_report(
    hash: &str,
    pages: &[AssessedPage],
    converter: &str,
    commands: &[&str],
    warnings: &[PageNote],
) -> String {
    let mut report = String::new();
    report.push_str("# Import report\n\n");
    report.push_str(&format!("Source SHA-256: `{hash}`\n\n"));
    report.push_str(&format!("Converter: {converter}\n\n"));
    report.push_str("Commands:\n\n");
    for command in commands {
        report.push_str(&format!("- `{command}`\n"));
    }
    report.push_str(
        "\nThe original PDF was left in place. This folder contains a byte copy at `source.pdf`.\n\n",
    );
    report.push_str("## Pages\n\n");
    for page in pages {
        report.push_str(&format!(
            "- Page {}: {}.\n",
            page.number,
            page.outcome.trim_end_matches('.')
        ));
    }
    report.push_str("\n## Losses\n\n");
    if warnings.is_empty() {
        report.push_str("No reading-order or unreadable-page warnings were reported.\n\n");
    } else {
        for warning in warnings {
            report.push_str(&format!("- {}\n", warning.detail));
        }
        report.push('\n');
    }
    report.push_str(LAYOUT_LOSS);
    report.push('\n');
    report
}

/// Visible embedded text. Whitespace-only extraction, including form feeds, is not usable.
/// A string made only of controls, U+FFFD, or U+FFFC is not usable either.
/// The isolated job applies the same rule before it renders a page for OCR.
fn usable_text(text: &str) -> bool {
    text.chars()
        .any(|ch| !ch.is_whitespace() && !ch.is_control() && ch != '\u{FFFD}' && ch != '\u{FFFC}')
}

fn reading_order_uncertain(words: &[WordBox], control: &ImportControl) -> io::Result<bool> {
    control.check()?;
    if words.len() < 2 {
        return Ok(false);
    }
    let mut order: Vec<&WordBox> = words.iter().collect();
    order.sort_by(|left, right| {
        midpoint_y(left)
            .total_cmp(&midpoint_y(right))
            .then_with(|| left.x_min.total_cmp(&right.x_min))
    });
    struct Row<'a> {
        anchor: f64,
        words: Vec<&'a WordBox>,
    }
    let mut rows: Vec<Row> = Vec::new();
    for word in order {
        let y = midpoint_y(word);
        if rows.last().is_some_and(|row| (y - row.anchor).abs() <= 3.0) {
            rows.last_mut().expect("row").words.push(word);
        } else {
            rows.push(Row {
                anchor: y,
                words: vec![word],
            });
        }
    }
    // A gap narrower than 36 pt cannot overlap another gap by 36 pt.
    // Closed intervals contracted by 18 pt touch exactly when the originals overlap by >= 36.
    let mut events = Vec::new();
    for row in &mut rows {
        row.words
            .sort_by(|left, right| left.x_min.total_cmp(&right.x_min));
        for pair in row.words.windows(2) {
            let start = pair[0].x_max;
            let end = pair[1].x_min;
            if end - start < 36.0 {
                continue;
            }
            events.push((start + 18.0, 0u8, row.anchor));
            events.push((end - 18.0, 1u8, row.anchor));
        }
    }
    events.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut active: BTreeMap<OrderedY, u32> = BTreeMap::new();
    for (index, (_, side, y)) in events.iter().enumerate() {
        if index % 64 == 0 {
            control.check()?;
        }
        let key = OrderedY(*y);
        if *side == 0 {
            if let (Some((min_y, _)), Some((max_y, _))) =
                (active.first_key_value(), active.last_key_value())
            {
                if min_y.0 <= y - 8.0 || max_y.0 >= y + 8.0 {
                    return Ok(true);
                }
            }
            *active.entry(key).or_insert(0) += 1;
        } else if let Some(count) = active.get_mut(&key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                active.remove(&key);
            }
        }
    }
    Ok(false)
}

fn midpoint_y(word: &WordBox) -> f64 {
    (word.y_min + word.y_max) / 2.0
}

fn parse_words(xml: &[u8]) -> Result<Vec<WordBox>, GeometryFault> {
    if xml.len() > GEOMETRY_XML_LIMIT {
        return Err(GeometryFault::Fatal(converter::invalid(
            "The PDF geometry exceeds the 16 MiB XML size limit. Nothing was published.",
        )));
    }
    // pdftotext -bbox-layout always prefixes a public XHTML doctype and does not
    // declare entities. The identifier is not fetched. Any other doctype still fails.
    let xml = strip_poppler_doctype(xml);
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().check_end_names = true;
    let mut buffer = Vec::new();
    let mut depth = 0usize;
    let mut words = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buffer);
        match event {
            Ok(XmlEvent::Start(element)) => {
                depth += 1;
                if depth > XML_DEPTH {
                    return Err(depth_fault());
                }
                if element.name().local_name().as_ref() == "word" {
                    words.push(word_from_element(&element)?);
                }
            }
            Ok(XmlEvent::Empty(element)) => {
                depth += 1;
                if depth > XML_DEPTH {
                    return Err(depth_fault());
                }
                if element.name().local_name().as_ref() == "word" {
                    words.push(word_from_element(&element)?);
                }
                depth -= 1;
            }
            Ok(XmlEvent::End(_)) => depth = depth.saturating_sub(1),
            Ok(XmlEvent::DocType(_)) => return Err(entity_fault()),
            Ok(XmlEvent::GeneralRef(reference)) => {
                if !predefined_reference(&reference) {
                    return Err(entity_fault());
                }
            }
            Ok(XmlEvent::Eof) => break,
            Ok(_) => {}
            Err(error) => {
                let text = error.to_string().to_ascii_lowercase();
                if text.contains("entit") || text.contains("doctype") {
                    return Err(entity_fault());
                }
                return Err(GeometryFault::Unavailable);
            }
        }
        buffer.clear();
    }
    Ok(words)
}

fn word_from_element(
    element: &quick_xml::events::BytesStart<'_>,
) -> Result<WordBox, GeometryFault> {
    let x_min = coordinate(element, "xMin")?;
    let y_min = coordinate(element, "yMin")?;
    let x_max = coordinate(element, "xMax")?;
    let y_max = coordinate(element, "yMax")?;
    if x_max < x_min || y_max < y_min {
        return Err(GeometryFault::Unavailable);
    }
    Ok(WordBox {
        x_min,
        y_min,
        x_max,
        y_max,
    })
}

fn coordinate(
    element: &quick_xml::events::BytesStart<'_>,
    name: &str,
) -> Result<f64, GeometryFault> {
    let attribute = element
        .try_get_attribute(name)
        .map_err(|_| GeometryFault::Unavailable)?
        .ok_or(GeometryFault::Unavailable)?;
    let value = attribute
        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .map_err(|error| {
            let text = error.to_string().to_ascii_lowercase();
            if text.contains("entit") {
                entity_fault()
            } else {
                GeometryFault::Unavailable
            }
        })?;
    let number: f64 = value.parse().map_err(|_| GeometryFault::Unavailable)?;
    if !number.is_finite() {
        return Err(GeometryFault::Unavailable);
    }
    Ok(number)
}

fn predefined_reference(reference: &quick_xml::events::BytesRef<'_>) -> bool {
    let name = reference.as_ref();
    matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
        || name.strip_prefix('#').is_some_and(|number| {
            number.starts_with('x') && number[1..].chars().all(|ch| ch.is_ascii_hexdigit())
                || number.chars().all(|ch| ch.is_ascii_digit())
        })
}

fn depth_fault() -> GeometryFault {
    GeometryFault::Fatal(converter::invalid(
        "The PDF geometry exceeds the 128-level XML nesting limit. Nothing was published.",
    ))
}

fn entity_fault() -> GeometryFault {
    GeometryFault::Fatal(converter::invalid(
        "The PDF geometry contains an XML document type or external entity. Nothing was published.",
    ))
}

/// Escapes PDF text so the Markdown parser keeps it literal, including ampersand
/// character references. Importer headings and warnings are the only added structure.
/// Periods and commas in prose stay literal.
fn escape_pdf_text(text: &str) -> String {
    let mut out = String::new();
    for (index, line) in text.replace('\r', "").split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&escape_pdf_line(line));
    }
    out
}

fn escape_pdf_line(line: &str) -> String {
    let chars: Vec<char> = line
        .chars()
        .filter(|ch| *ch == '\t' || !ch.is_control())
        .collect();
    let mut out = String::new();
    if indented_code_line(&chars) {
        out.push('\u{2060}');
    }
    let marker = block_marker_index(&chars);
    for (index, ch) in chars.into_iter().enumerate() {
        if inline_markup(ch) || marker == Some(index) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn inline_markup(ch: char) -> bool {
    matches!(
        ch,
        '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '!' | '<' | '>' | '|' | '~' | '#' | '&'
    )
}

/// CommonMark indented code counts tabs as stops every four columns.
fn indented_code_line(chars: &[char]) -> bool {
    let mut column = 0;
    for ch in chars {
        match *ch {
            ' ' => column += 1,
            '\t' => column += 4 - (column % 4),
            _ => return column >= 4,
        }
    }
    false
}

/// Index of a block marker that backslash escapes do not otherwise neutralize.
/// Markers are recognized only with at most three columns of leading indentation.
fn block_marker_index(chars: &[char]) -> Option<usize> {
    let mut index = 0;
    let mut column = 0;
    while index < chars.len() {
        match chars[index] {
            ' ' => column += 1,
            '\t' => column += 4 - (column % 4),
            _ => break,
        }
        index += 1;
        if column > 3 {
            return None;
        }
    }
    let rest = chars.get(index..)?;
    let first = *rest.first()?;
    if matches!(first, '-' | '+') && (rest.len() == 1 || rest[1] == ' ' || rest[1] == '\t') {
        return Some(index);
    }
    if first == '-' && hyphen_break_or_setext(rest) {
        return Some(index);
    }
    if first == '=' && setext_run(rest, '=') {
        return Some(index);
    }
    ordered_delimiter(rest).map(|offset| index + offset)
}

fn hyphen_break_or_setext(rest: &[char]) -> bool {
    let mut hyphens = 0;
    let mut internal_space = false;
    let mut in_run = true;
    for ch in rest {
        match ch {
            '-' => {
                if !in_run {
                    internal_space = true;
                }
                hyphens += 1;
                in_run = true;
            }
            ' ' | '\t' => {
                if hyphens == 0 {
                    return false;
                }
                in_run = false;
            }
            _ => return false,
        }
    }
    hyphens >= 3 || (hyphens >= 1 && !internal_space)
}

fn setext_run(rest: &[char], marker: char) -> bool {
    let mut seen = 0usize;
    for (index, ch) in rest.iter().enumerate() {
        if *ch == marker {
            seen += 1;
            continue;
        }
        if matches!(ch, ' ' | '\t') && seen > 0 {
            return rest[index..].iter().all(|ch| matches!(ch, ' ' | '\t'));
        }
        return false;
    }
    seen >= 1
}

fn ordered_delimiter(rest: &[char]) -> Option<usize> {
    let mut index = 0;
    while index < rest.len() && index < 9 && rest[index].is_ascii_digit() {
        index += 1;
    }
    if index == 0 || index >= rest.len() || !matches!(rest[index], '.' | ')') {
        return None;
    }
    let after = index + 1;
    if after == rest.len() || rest[after] == ' ' || rest[after] == '\t' {
        Some(index)
    } else {
        None
    }
}

/// Poppler writes this public identifier in front of every bbox-layout page.
/// It has no internal subset. Matching bytes are removed before the XML parser
/// so a document type that declares entities still fails the import.
fn strip_poppler_doctype(xml: &[u8]) -> &[u8] {
    const DOCTYPE: &[u8] = b"<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">";
    let start = xml
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        .unwrap_or(xml.len());
    xml[start..].strip_prefix(DOCTYPE).unwrap_or(xml)
}

fn reject_active_markup(markdown: &str) -> io::Result<()> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::HtmlBlock)
            | Event::Start(Tag::Image { .. })
            | Event::Start(Tag::Link { .. })
            | Event::Start(Tag::CodeBlock(_)) => {
                return Err(converter::invalid(
                    "The extracted text could not be made safe for Markdown. Nothing was published.",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Run the Poppler and Tesseract steps of `EXTRACT_SCRIPT`, one contained
/// process each, and collect the same result files.
#[cfg(windows)]
fn extract_isolated(bytes: &[u8], control: &ImportControl) -> io::Result<Extraction> {
    use std::ffi::OsStr;
    let pdftotext = converter::tool_on_path("pdftotext", POPPLER_PACKAGE, LABEL)?;
    let pdfinfo = converter::tool_on_path("pdfinfo", POPPLER_PACKAGE, LABEL)?;
    let mut job = converter::windows::Job::start(LABEL, "source.pdf", bytes, control)?;
    let input = job.input.clone();
    let input = input.as_os_str();
    let mut files = BTreeMap::new();
    let info = job.run(&pdfinfo, &[input], None)?;
    if !info.success {
        let stderr = String::from_utf8_lossy(&info.stderr).to_lowercase();
        return Err(failure_error(if stderr.contains("encrypt") {
            "encrypted"
        } else {
            "malformed"
        }));
    }
    let (encrypted, pages) = pdf_info(&String::from_utf8_lossy(&info.stdout));
    if !matches!(encrypted.as_str(), "" | "no") {
        return Err(failure_error("encrypted"));
    }
    if pages.is_empty() || !pages.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(failure_error("malformed"));
    }
    let pages = pages.trim_start_matches('0');
    let pages: u32 = match pages.parse() {
        _ if pages.is_empty() => return Err(failure_error("malformed")),
        Ok(count) if count <= PAGE_LIMIT => count,
        _ => return Err(failure_error("limit")),
    };
    let both = |output: converter::windows::Output| [output.stdout, output.stderr].concat();
    files.insert(
        "version-pdftotext.txt".into(),
        both(job.run(&pdftotext, &["-v".as_ref()], None)?),
    );
    let usable = |bytes: &[u8]| std::str::from_utf8(bytes).map_or(true, usable_text);
    let mut ocr: Option<(std::path::PathBuf, std::path::PathBuf)> = None;
    let image = job.scratch.join("page");
    for page in 1..=pages {
        let id = format!("{page:04}");
        let number = page.to_string();
        let range = |mode: &'static str| -> [&OsStr; 9] {
            [
                mode.as_ref(),
                "-eol".as_ref(),
                "unix".as_ref(),
                "-f".as_ref(),
                number.as_ref(),
                "-l".as_ref(),
                number.as_ref(),
                input,
                "-".as_ref(),
            ]
        };
        let layout = job.run(&pdftotext, &range("-layout"), None)?;
        if layout.success && usable(&layout.stdout) {
            files.insert(format!("p{id}-layout.txt"), layout.stdout);
            files.insert(format!("p{id}-outcome.txt"), b"embedded\n".to_vec());
            let bbox = job.run(&pdftotext, &range("-bbox-layout"), None)?;
            if bbox.success {
                files.insert(format!("p{id}-bbox.xml"), bbox.stdout);
            } else {
                files.insert(format!("p{id}-geometry.txt"), b"missing\n".to_vec());
            }
            continue;
        }
        if ocr.is_none() {
            let pdftoppm = converter::windows::find_tool("pdftoppm")
                .ok_or_else(|| failure_error("prerequisite:pdftoppm"))?;
            let tesseract = converter::windows::find_tool("tesseract")
                .ok_or_else(|| failure_error("prerequisite:tesseract"))?;
            let data = tesseract.with_file_name("tessdata").join("eng.traineddata");
            if !data.is_file() {
                return Err(failure_error("prerequisite:eng"));
            }
            files.insert(
                "version-pdftoppm.txt".into(),
                both(job.run(&pdftoppm, &["-v".as_ref()], None)?),
            );
            files.insert(
                "version-tesseract.txt".into(),
                both(job.run(&tesseract, &["--version".as_ref()], None)?),
            );
            ocr = Some((pdftoppm, tesseract));
        }
        let (pdftoppm, tesseract) = ocr.as_ref().expect("OCR tools");
        let rendered = job.run(
            pdftoppm,
            &[
                "-r".as_ref(),
                "300".as_ref(),
                "-png".as_ref(),
                "-f".as_ref(),
                number.as_ref(),
                "-l".as_ref(),
                number.as_ref(),
                "-singlefile".as_ref(),
                input,
                image.as_os_str(),
            ],
            None,
        )?;
        let (outcome, reason, text) = if !rendered.success {
            (
                "unreadable",
                Some("The page could not be rendered for OCR."),
                Vec::new(),
            )
        } else {
            let png = image.with_extension("png");
            let read = job.run(
                tesseract,
                &[
                    png.as_os_str(),
                    "stdout".as_ref(),
                    "-l".as_ref(),
                    "eng".as_ref(),
                ],
                None,
            )?;
            let text = String::from_utf8_lossy(&read.stdout)
                .replace("\r\n", "\n")
                .into_bytes();
            if !read.success {
                (
                    "unreadable",
                    Some("OCR could not read this page."),
                    Vec::new(),
                )
            } else if usable(&text) {
                ("ocr", None, text)
            } else {
                ("unreadable", Some("OCR returned no usable text."), text)
            }
        };
        files.insert(format!("p{id}-layout.txt"), text);
        files.insert(
            format!("p{id}-outcome.txt"),
            format!("{outcome}\n").into_bytes(),
        );
        if let Some(reason) = reason {
            files.insert(
                format!("p{id}-reason.txt"),
                format!("{reason}\n").into_bytes(),
            );
        }
    }
    files.insert("page-count.txt".into(), format!("{pages}\n").into_bytes());
    control.check()?;
    extraction_from_files(files)
}

/// The `Encrypted:` value and the first word of the `Pages:` value, lowercased.
#[cfg(windows)]
fn pdf_info(info: &str) -> (String, String) {
    let mut encrypted = String::new();
    let mut pages = String::new();
    for line in info.lines() {
        let lower = line.to_lowercase();
        if let Some(value) = lower.strip_prefix("encrypted:") {
            encrypted = value.trim().to_string();
        } else if let Some(value) = lower.strip_prefix("pages:") {
            pages = value.split_whitespace().next().unwrap_or("").to_string();
        }
    }
    (encrypted, pages)
}

#[cfg(target_os = "linux")]
fn extract_isolated(bytes: &[u8], control: &ImportControl) -> io::Result<Extraction> {
    control.check()?;
    let pdftotext = converter::tool_on_path("pdftotext", "poppler", LABEL)?;
    let pdfinfo = converter::tool_on_path("pdfinfo", "poppler", LABEL)?;
    let bwrap = converter::tool_on_path("bwrap", "bubblewrap", LABEL)?;
    let bash = converter::tool_on_path("bash", "bash", LABEL)?;
    let tar_bin = converter::tool_on_path("tar", "tar", LABEL)?;
    let mut binaries = vec![
        (pdfinfo, "/usr/bin/pdfinfo".into()),
        (pdftotext, "/usr/bin/pdftotext".into()),
        (bash, "/usr/bin/bash".into()),
        (tar_bin, "/usr/bin/tar".into()),
    ];
    if let Some(path) = converter::resolve_tool("pdftoppm", env::var_os("PATH").as_deref()) {
        binaries.push((path, "/usr/bin/pdftoppm".into()));
    }
    if let Some(path) = converter::resolve_tool("tesseract", env::var_os("PATH").as_deref()) {
        binaries.push((path, "/usr/bin/tesseract".into()));
    }
    let mut optional_dirs = vec![
        ("/etc/fonts".into(), "/etc/fonts".into()),
        ("/usr/share/fonts".into(), "/usr/share/fonts".into()),
    ];
    let mut extra_env = Vec::new();
    if fs::metadata("/usr/share/tessdata")
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        optional_dirs.push(("/usr/share/tessdata".into(), "/usr/share/tessdata".into()));
        extra_env.push(("TESSDATA_PREFIX", "/usr/share/tessdata"));
    }
    let job = converter::IsolatedJob {
        label: LABEL,
        unit_prefix: "offish-pdf",
        input_name: "source.pdf",
        guest_input: "/input/source.pdf",
        budget: converter::CONVERSION_BUDGET,
        script: EXTRACT_SCRIPT.to_string(),
        binaries,
        symlinks: vec![("bash", "/usr/bin/sh")],
        optional_dirs,
        extra_env,
    };
    let (status, stdout, stderr) = converter::run_isolated(bytes, control, &bwrap, &job)?;
    control.check()?;
    if !status.success() {
        return Err(converter::invalid(&format!(
            "Poppler could not extract this PDF. Nothing was published. {}",
            converter::diagnostic_text(&stderr, &[])
        )));
    }
    extraction_from_files(converter::read_result_tar(&stdout)?)
}

fn extraction_from_files(files: BTreeMap<String, Vec<u8>>) -> io::Result<Extraction> {
    if let Some(failure) = files.get("failure") {
        return Err(failure_error(std::str::from_utf8(failure).unwrap_or("")));
    }
    for name in files.keys() {
        if !allowed_result(name) {
            return Err(converter::invalid(
                "The converter returned an unexpected file. Nothing was published.",
            ));
        }
    }
    let count = page_count(files.get("page-count.txt").ok_or_else(|| {
        converter::invalid("The converter did not return a page inventory. Nothing was published.")
    })?)?;
    let pdftotext = tool_version(files.get("version-pdftotext.txt"), "pdftotext")?;
    let mut versions = vec![pdftotext];
    let mut pages = Vec::with_capacity(count as usize);
    let mut used_ocr = false;
    let mut used_geometry = false;
    for number in 1..=count {
        let id = format!("{number:04}");
        let outcome = text_file(&files, &format!("p{id}-outcome.txt"))?;
        let layout = files.get(&format!("p{id}-layout.txt")).ok_or_else(|| {
            converter::invalid("The converter omitted a page result. Nothing was published.")
        })?;
        let text = String::from_utf8(layout.clone()).map_err(|_| {
            converter::invalid("A page result was not valid UTF-8. Nothing was published.")
        })?;
        let kind = match outcome.trim() {
            "embedded" => {
                used_geometry = true;
                let geometry = if text_file(&files, &format!("p{id}-geometry.txt"))
                    .ok()
                    .as_deref()
                    == Some("missing")
                {
                    Geometry::Unavailable
                } else if let Some(xml) = files.get(&format!("p{id}-bbox.xml")) {
                    Geometry::Xml(xml.clone())
                } else {
                    Geometry::Unavailable
                };
                PageKind::Embedded { geometry }
            }
            "ocr" => {
                used_ocr = true;
                PageKind::Ocr
            }
            "unreadable" => PageKind::Unreadable {
                reason: text_file(&files, &format!("p{id}-reason.txt"))
                    .unwrap_or_else(|_| "The page could not be read.".to_string()),
            },
            _ => {
                return Err(converter::invalid(
                    "The converter returned an unusable page outcome. Nothing was published.",
                ));
            }
        };
        pages.push(SourcePage { number, text, kind });
    }
    if used_ocr || files.contains_key("version-tesseract.txt") {
        versions.push(tool_version(files.get("version-pdftoppm.txt"), "pdftoppm")?);
        versions.push(tool_version(
            files.get("version-tesseract.txt"),
            "tesseract",
        )?);
        used_ocr = true;
    }
    Ok(Extraction {
        versions,
        used_ocr,
        used_geometry,
        pages,
    })
}

fn allowed_result(name: &str) -> bool {
    matches!(
        name,
        "failure"
            | "page-count.txt"
            | "version-pdftotext.txt"
            | "version-pdftoppm.txt"
            | "version-tesseract.txt"
    ) || page_part(name).is_some_and(|(_, suffix)| {
        matches!(
            suffix,
            "layout.txt" | "outcome.txt" | "reason.txt" | "bbox.xml" | "geometry.txt"
        )
    })
}

fn page_part(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix('p')?;
    let (digits, suffix) = rest.split_once('-')?;
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse().ok()?;
    if number == 0 {
        return None;
    }
    Some((number, suffix))
}

fn page_count(bytes: &[u8]) -> io::Result<u32> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| converter::invalid("The page inventory was not readable."))?;
    let count: u32 = text
        .trim()
        .parse()
        .map_err(|_| converter::invalid("The page inventory was not readable."))?;
    if count == 0 || count > PAGE_LIMIT {
        return Err(converter::invalid(
            "The PDF exceeds the 10,000 page inventory limit. Nothing was published.",
        ));
    }
    Ok(count)
}

fn text_file(files: &BTreeMap<String, Vec<u8>>, name: &str) -> io::Result<String> {
    let bytes = files.get(name).ok_or_else(|| {
        converter::invalid("The converter omitted a page result. Nothing was published.")
    })?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| {
        converter::invalid("A page result was not valid UTF-8. Nothing was published.")
    })?;
    let mut clean: String = text
        .chars()
        .filter(|ch| !ch.is_control() || *ch == '\n')
        .take(200)
        .collect();
    clean = clean.trim().to_string();
    if clean.is_empty() {
        return Err(converter::invalid(
            "The converter returned an empty page result. Nothing was published.",
        ));
    }
    Ok(clean)
}

fn tool_version(bytes: Option<&Vec<u8>>, tool: &str) -> io::Result<String> {
    let bytes = bytes.ok_or_else(|| {
        converter::invalid(&format!(
            "The isolated converter did not report the {tool} version. Nothing was published."
        ))
    })?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| {
        converter::invalid("The converter version was not readable. Nothing was published.")
    })?;
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.is_empty()
        || line.len() > 200
        || line.contains('`')
        || line.chars().any(|ch| ch.is_control())
        || !line.to_ascii_lowercase().contains(tool)
    {
        return Err(converter::invalid(
            "The isolated converter did not identify its tool version. Nothing was published.",
        ));
    }
    Ok(line.to_string())
}

#[cfg(target_os = "linux")]
const ENGLISH_DATA: &str = "PDF import needs English trained data from the tesseract-data-eng package. Install it and try again. The editor stays available.";
#[cfg(windows)]
const ENGLISH_DATA: &str = "PDF import needs English trained data (eng.traineddata) in the Tesseract tessdata folder. Install it and try again. The editor stays available.";

fn failure_error(token: &str) -> io::Error {
    match token.trim() {
        "encrypted" => converter::invalid("This PDF is encrypted. Nothing was published."),
        "malformed" => converter::invalid("This PDF could not be read. Nothing was published."),
        "limit" => converter::invalid(
            "The PDF exceeds the 10,000 page inventory limit. Nothing was published.",
        ),
        "prerequisite:pdftoppm" => io::Error::new(
            io::ErrorKind::NotFound,
            converter::missing_prerequisite(LABEL, "pdftoppm", POPPLER_PACKAGE),
        ),
        "prerequisite:tesseract" => io::Error::new(
            io::ErrorKind::NotFound,
            converter::missing_prerequisite(LABEL, "tesseract", TESSERACT_PACKAGE),
        ),
        "prerequisite:eng" => converter::invalid(ENGLISH_DATA),
        _ => {
            converter::invalid("The converter returned an unusable result. Nothing was published.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use std::{env, fs};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "offish-pdf-test-{}-{}",
                std::process::id(),
                converter::JOBS.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(crate::platform::canonicalize(&path).unwrap())
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn idle() -> ImportControl {
        ImportControl::labelled(LABEL)
    }

    fn word(x_min: f64, x_max: f64, y: f64) -> WordBox {
        WordBox {
            x_min,
            x_max,
            y_min: y,
            y_max: y,
        }
    }

    fn embedded(text: &str, geometry: Geometry) -> Extraction {
        Extraction {
            versions: vec!["pdftotext version test".into()],
            used_ocr: false,
            used_geometry: !matches!(geometry, Geometry::Unavailable),
            pages: vec![SourcePage {
                number: 1,
                text: text.into(),
                kind: PageKind::Embedded { geometry },
            }],
        }
    }

    #[test]
    fn usable_text_rejects_whitespace_and_unusable_extraction() {
        assert!(!usable_text(""));
        assert!(!usable_text(" \n\t\u{000c}"));
        assert!(!usable_text("\u{FFFD}\u{FFFC}"));
        assert!(!usable_text("\u{0001}\u{007f}"));
        assert!(usable_text(" Hello "));
        assert!(usable_text("![logo](secret.png)"));
        for sample in [
            "",
            " \n\t\u{000c}",
            "\u{00A0}",
            "\u{00A0}\n\u{2007}\u{202F}",
            "\u{0085}",
            "\u{1680}",
            "\u{3000}",
            "\u{FFFD}\u{FFFC}",
            "\u{0001}",
        ] {
            assert!(!usable_text(sample), "rust should reject {sample:?}");
            #[cfg(target_os = "linux")]
            assert!(!shell_usable(sample), "shell should reject {sample:?}");
        }
        #[cfg(target_os = "linux")]
        assert_eq!(shell_usable(" Hello "), usable_text(" Hello "));
        #[cfg(target_os = "linux")]
        assert!(shell_usable("A\u{00A0}B"));
        assert!(usable_text("A\u{00A0}B"));
    }

    #[cfg(target_os = "linux")]
    fn shell_usable(text: &str) -> bool {
        let dir = TempDir::new();
        let path = dir.0.join("layout.txt");
        fs::write(&path, text).unwrap();
        let prelude = EXTRACT_SCRIPT.split_once("if ! pdfinfo").unwrap().0;
        let script = format!("{prelude}\nusable_file \"$1\"\n");
        std::process::Command::new("bash")
            .arg("--noprofile")
            .arg("--norc")
            .arg("-c")
            .arg(script)
            .arg("bash")
            .arg(&path)
            .env("LC_ALL", "C.UTF-8")
            .status()
            .unwrap()
            .success()
    }

    struct ParsedMarkdown {
        text: String,
        headings: usize,
        blockquotes: usize,
        plain: bool,
    }

    fn parsed_markdown(markdown: &str) -> ParsedMarkdown {
        let mut options = Options::empty();
        options.insert(Options::ENABLE_TABLES);
        options.insert(Options::ENABLE_STRIKETHROUGH);
        let mut text = String::new();
        let mut headings = 0;
        let mut blockquotes = 0;
        let mut plain = true;
        for event in Parser::new_ext(markdown, options) {
            match event {
                Event::Text(value) => text.push_str(&value),
                Event::SoftBreak | Event::HardBreak => text.push('\n'),
                Event::Start(Tag::Heading { .. }) => headings += 1,
                Event::Start(Tag::BlockQuote(_)) => blockquotes += 1,
                Event::Start(Tag::Paragraph) | Event::End(_) => {}
                _ => plain = false,
            }
        }
        ParsedMarkdown {
            text,
            headings,
            blockquotes,
            plain,
        }
    }

    #[test]
    fn geometry_rule_uses_the_documented_boundaries() {
        let same_row = vec![word(0.0, 10.0, 0.0), word(20.0, 30.0, 3.0)];
        assert!(!reading_order_uncertain(&same_row, &idle()).unwrap());
        let next_row = vec![word(0.0, 10.0, 0.0), word(20.0, 30.0, 3.25)];
        assert!(!reading_order_uncertain(&next_row, &idle()).unwrap());

        let flagged = vec![
            word(0.0, 10.0, 0.0),
            word(46.0, 60.0, 0.0),
            word(0.0, 10.0, 8.0),
            word(46.0, 60.0, 8.0),
        ];
        assert!(reading_order_uncertain(&flagged, &idle()).unwrap());

        let short_overlap = vec![
            word(0.0, 10.0, 0.0),
            word(45.5, 60.0, 0.0),
            word(0.0, 10.0, 8.0),
            word(45.5, 60.0, 8.0),
        ];
        assert!(!reading_order_uncertain(&short_overlap, &idle()).unwrap());

        let close_rows = vec![
            word(0.0, 10.0, 0.0),
            word(100.0, 120.0, 0.0),
            word(0.0, 10.0, 7.5),
            word(100.0, 120.0, 7.5),
        ];
        assert!(!reading_order_uncertain(&close_rows, &idle()).unwrap());

        let separated_gaps = vec![
            word(0.0, 10.0, 0.0),
            word(50.0, 70.0, 0.0),
            word(100.0, 110.0, 20.0),
            word(200.0, 220.0, 20.0),
        ];
        assert!(!reading_order_uncertain(&separated_gaps, &idle()).unwrap());
    }

    #[test]
    fn dense_geometry_preserves_the_gap_rule() {
        let control = idle();
        let single_column: Vec<WordBox> = (0..2_000)
            .map(|index| {
                let x = f64::from(index) * 12.0;
                word(x, x + 8.0, 0.0)
            })
            .collect();
        assert!(!reading_order_uncertain(&single_column, &control).unwrap());

        let disjoint: Vec<WordBox> = (0..1_500)
            .flat_map(|index| {
                let y = f64::from(index) * 10.0;
                let x = f64::from(index) * 80.0;
                [word(x, x + 10.0, y), word(x + 50.0, x + 60.0, y)]
            })
            .collect();
        assert!(!reading_order_uncertain(&disjoint, &control).unwrap());

        let overlapping: Vec<WordBox> = (0..1_500)
            .flat_map(|index| {
                let y = f64::from(index) * 10.0;
                [word(0.0, 10.0, y), word(50.0, 70.0, y)]
            })
            .collect();
        assert!(reading_order_uncertain(&overlapping, &control).unwrap());

        let cancelled = idle();
        cancelled.cancel().unwrap();
        let error = reading_order_uncertain(&overlapping, &cancelled).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
        let error = render_document(&sample_extraction(), "abc", &cancelled).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
    }

    #[test]
    fn missing_or_invalid_geometry_keeps_text_and_marks_the_page() {
        for geometry in [
            Geometry::Unavailable,
            Geometry::Boxes(Vec::new()),
            Geometry::Xml(b"<page>not words".to_vec()),
            Geometry::Xml(br#"<word xMin="NaN" yMin="0" xMax="1" yMax="1">Hi</word>"#.to_vec()),
        ] {
            let rendered =
                render_document(&embedded("Kept words", geometry), "abc", &idle()).unwrap();
            assert!(rendered.markdown.contains("# Page 1\n"));
            assert!(
                rendered.markdown.contains("Kept words"),
                "{}",
                rendered.markdown
            );
            assert!(
                rendered
                    .markdown
                    .contains("Reading order on page 1 is uncertain"),
                "{}",
                rendered.markdown
            );
            assert!(rendered.report.contains("page 1"), "{}", rendered.report);
            assert!(
                rendered.report.contains(GEOMETRY_REASON),
                "{}",
                rendered.report
            );
            assert_eq!(rendered.warnings.len(), 1);
        }
    }

    #[test]
    fn predefined_entities_parse_and_external_entities_fail() {
        let xml = br#"<?xml version="1.0"?>
<page><word xMin="0" yMin="0" xMax="10" yMax="10">A &amp; B</word></page>"#;
        let words = parse_words(xml).unwrap();
        assert_eq!(words.len(), 1);
        let poppler = br#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd"><html><body><doc><page><word xMin="60" yMin="33" xMax="80" yMax="44">Left</word></page></doc></body></html>"#;
        assert_eq!(parse_words(poppler).unwrap().len(), 1);
        let hostile = br#"<?xml version="1.0"?>
<!DOCTYPE page [<!ENTITY x SYSTEM "file:///etc/passwd">]>
<page><word xMin="0" yMin="0" xMax="1" yMax="1">&x;</word></page>"#;
        match parse_words(hostile) {
            Err(GeometryFault::Fatal(error)) => {
                assert!(error.to_string().contains("external entity"), "{error}")
            }
            other => panic!("expected an entity failure, got {other:?}"),
        }
    }

    #[test]
    fn geometry_limit_failures_stop_the_import() {
        let mut nested = String::new();
        for _ in 0..130 {
            nested.push_str("<a>");
        }
        nested.push_str(r#"<word xMin="0" yMin="0" xMax="1" yMax="1">Hi</word>"#);
        for _ in 0..130 {
            nested.push_str("</a>");
        }
        match parse_words(nested.as_bytes()) {
            Err(GeometryFault::Fatal(error)) => {
                assert!(error.to_string().contains("128-level"), "{error}")
            }
            other => panic!("expected a depth failure, got {other:?}"),
        }
        let huge = vec![b' '; GEOMETRY_XML_LIMIT + 1];
        match parse_words(&huge) {
            Err(GeometryFault::Fatal(error)) => {
                assert!(error.to_string().contains("16 MiB"), "{error}")
            }
            other => panic!("expected a size failure, got {other:?}"),
        }
    }

    #[test]
    fn pdf_text_stays_literal_markdown() {
        let hostile = "\
![logo](assets/secret.png)
<script>alert(1)</script>
[click](https://evil.test)
# heading
*keep* **bold** _under_ ~~strike~~
- list item
+ plus item
1. ordered item
1) paren item
---
***
___
Title
====
Another
--
> quoted
| secret | path |
| --- | --- |
    indented code
 \tmixed tab code
   \tthree spaces tab
https://example.test/a
3.14 stays
&copy;
&#169;
&#xA9;
Fish & chips
© real
";
        let rendered = render_document(
            &embedded(hostile, Geometry::Boxes(vec![word(0.0, 10.0, 0.0)])),
            "abc",
            &idle(),
        )
        .unwrap();
        reject_active_markup(&rendered.markdown).unwrap();
        let parsed = parsed_markdown(&rendered.markdown);
        assert_eq!(parsed.headings, 1, "{:?}", rendered.markdown);
        assert_eq!(parsed.blockquotes, 0, "{:?}", rendered.markdown);
        assert!(parsed.plain, "{:?}", rendered.markdown);
        for fragment in [
            "logo",
            "secret.png",
            "alert",
            "evil.test",
            "# heading",
            "*keep*",
            "**bold**",
            "_under_",
            "~~strike~~",
            "- list item",
            "+ plus item",
            "1. ordered item",
            "1) paren item",
            "---",
            "***",
            "___",
            "Title",
            "====",
            "Another",
            "> quoted",
            "| secret | path |",
            "indented code",
            "mixed tab code",
            "three spaces tab",
            "https://example.test/a",
            "3.14 stays",
            "&copy;",
            "&#169;",
            "&#xA9;",
            "Fish & chips",
            "© real",
        ] {
            assert!(
                parsed.text.contains(fragment),
                "missing {fragment} in {}",
                parsed.text
            );
        }

        let warned = render_document(
            &embedded("# Not a heading\n*still visible*", Geometry::Unavailable),
            "abc",
            &idle(),
        )
        .unwrap();
        let warned_parsed = parsed_markdown(&warned.markdown);
        assert_eq!(warned_parsed.headings, 1, "{}", warned.markdown);
        assert_eq!(warned_parsed.blockquotes, 1, "{}", warned.markdown);
        assert!(warned_parsed.plain, "{}", warned.markdown);
        assert!(
            warned_parsed.text.contains("# Not a heading"),
            "{}",
            warned_parsed.text
        );
        assert!(
            warned_parsed.text.contains("*still visible*"),
            "{}",
            warned_parsed.text
        );
        assert!(
            warned_parsed
                .text
                .contains("Reading order on page 1 is uncertain"),
            "{}",
            warned_parsed.text
        );
        assert!(warned.report.contains(GEOMETRY_REASON), "{}", warned.report);
    }

    #[test]
    fn ocr_prerequisites_are_required_only_when_a_page_needs_ocr() {
        assert!(!usable_text(" \n\u{000c}"));
        assert!(usable_text("Single column"));
        let text_only = failure_error("prerequisite:eng");
        #[cfg(target_os = "linux")]
        assert!(
            text_only.to_string().contains("tesseract-data-eng"),
            "{text_only}"
        );
        #[cfg(windows)]
        assert!(
            text_only.to_string().contains("eng.traineddata"),
            "{text_only}"
        );
        assert!(text_only.to_string().contains("editor stays available"));
        let missing_tool = failure_error("prerequisite:tesseract");
        assert!(
            missing_tool
                .to_string()
                .contains(&format!("{TESSERACT_PACKAGE} package")),
            "{missing_tool}"
        );
        #[cfg(target_os = "linux")]
        assert!(
            !EXTRACT_SCRIPT.contains("prerequisite:tesseract")
                || EXTRACT_SCRIPT.find("usable_file").unwrap()
                    < EXTRACT_SCRIPT.find("prerequisite:tesseract").unwrap()
        );
        let rendered = render_document(
            &Extraction {
                versions: vec!["pdftotext version test".into()],
                used_ocr: false,
                used_geometry: true,
                pages: vec![SourcePage {
                    number: 1,
                    text: "Single column".into(),
                    kind: PageKind::Embedded {
                        geometry: Geometry::Boxes(vec![word(0.0, 40.0, 0.0)]),
                    },
                }],
            },
            "abc",
            &idle(),
        )
        .unwrap();
        assert!(!rendered.converter.contains("tesseract"));
        assert!(!rendered.command.contains("tesseract"));
        assert!(rendered.warnings.is_empty(), "{:?}", rendered.warnings);
    }

    #[test]
    fn unreadable_pages_keep_readable_neighbours_and_empty_documents_fail() {
        let mixed = Extraction {
            versions: vec!["pdftotext version test".into()],
            used_ocr: false,
            used_geometry: true,
            pages: vec![
                SourcePage {
                    number: 1,
                    text: "Readable page".into(),
                    kind: PageKind::Embedded {
                        geometry: Geometry::Boxes(vec![word(0.0, 20.0, 0.0)]),
                    },
                },
                SourcePage {
                    number: 2,
                    text: String::new(),
                    kind: PageKind::Unreadable {
                        reason: "The page could not be rendered for OCR.".into(),
                    },
                },
            ],
        };
        let rendered = render_document(&mixed, "abc", &idle()).unwrap();
        assert!(rendered.markdown.contains("# Page 1\n"));
        assert!(rendered.markdown.contains("# Page 2\n"));
        assert!(rendered.markdown.contains("Readable page"));
        assert!(rendered.markdown.contains("Page 2 is unreadable"));
        assert!(rendered.report.contains("Page 2 is unreadable"));
        let empty = Extraction {
            versions: vec!["pdftotext version test".into()],
            used_ocr: true,
            used_geometry: false,
            pages: vec![SourcePage {
                number: 1,
                text: String::new(),
                kind: PageKind::Unreadable {
                    reason: "OCR returned no usable text.".into(),
                },
            }],
        };
        let error = render_document(&empty, "abc", &idle()).unwrap_err();
        assert!(error.to_string().contains("no usable text"), "{error}");
    }

    fn sample_extraction() -> Extraction {
        Extraction {
            versions: vec!["pdftotext version test".into()],
            used_ocr: false,
            used_geometry: true,
            pages: vec![SourcePage {
                number: 1,
                text: "Hello from the PDF.".into(),
                kind: PageKind::Embedded {
                    geometry: Geometry::Boxes(vec![word(72.0, 180.0, 100.0)]),
                },
            }],
        }
    }

    #[test]
    fn publication_preserves_bytes_and_refuses_collisions_and_source_changes() {
        let root = TempDir::new();
        let source = b"%PDF-1.4\nsynthetic\n".to_vec();
        fs::write(root.0.join("Brief.PDF"), &source).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let imported = import_between_with(
            &workspace,
            "Brief.PDF",
            &workspace,
            "nested",
            "bundle",
            &ImportControl::labelled(LABEL),
            |bytes, _| {
                assert_eq!(bytes, source);
                Ok(sample_extraction())
            },
        );
        fs::create_dir(root.0.join("nested")).unwrap();
        let imported = imported.unwrap_err();
        assert!(
            imported.to_string().contains("not found")
                || imported.kind() == io::ErrorKind::NotFound,
            "{imported}"
        );

        let imported = import_between_with(
            &workspace,
            "Brief.PDF",
            &workspace,
            "nested",
            "bundle",
            &ImportControl::labelled(LABEL),
            |bytes, _| {
                assert_eq!(bytes, source);
                Ok(sample_extraction())
            },
        )
        .unwrap();
        let folder = root.0.join("nested/bundle");
        assert_eq!(fs::read(folder.join("source/source.pdf")).unwrap(), source);
        assert_eq!(fs::read(root.0.join("Brief.PDF")).unwrap(), source);
        assert_eq!(imported.source_sha256, converter::sha256(&source));
        let markdown = fs::read_to_string(folder.join("Brief.md")).unwrap();
        assert!(markdown.contains("# Page 1\n"), "{markdown}");
        assert!(markdown.contains("Hello from the PDF."));
        let report = fs::read_to_string(folder.join("source/import-report.md")).unwrap();
        assert!(report.contains(&imported.source_sha256), "{report}");
        assert!(report.contains(LAYOUT_LOSS), "{report}");

        let error = import_between_with(
            &workspace,
            "Brief.PDF",
            &workspace,
            "nested",
            "bundle",
            &ImportControl::labelled(LABEL),
            |_, _| Ok(sample_extraction()),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert_eq!(fs::read(root.0.join("Brief.PDF")).unwrap(), source);

        let error = import_between_with(
            &workspace,
            "Brief.PDF",
            &workspace,
            "nested",
            "other",
            &ImportControl::labelled(LABEL),
            |_, _| {
                fs::write(root.0.join("Brief.PDF"), b"%PDF-changed\n")?;
                Ok(sample_extraction())
            },
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("changed during import"),
            "{error}"
        );
        assert!(!root.0.join("nested/other").exists());
        fs::write(root.0.join("Brief.PDF"), &source).unwrap();
    }

    #[test]
    fn source_change_after_conversion_is_rejected_at_publication() {
        let root = TempDir::new();
        let source = b"%PDF-1.4\nsynthetic\n".to_vec();
        let path = root.0.join("Brief.PDF");
        fs::write(&path, &source).unwrap();
        fs::create_dir(root.0.join("nested")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let pdf = path.clone();
        struct ClearHook;
        impl Drop for ClearHook {
            fn drop(&mut self) {
                BEFORE_PUBLICATION.with(|hook| {
                    hook.borrow_mut().take();
                });
            }
        }
        let _clear = ClearHook;
        BEFORE_PUBLICATION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::write(&pdf, b"%PDF-changed-late\n").unwrap();
            }));
        });
        let error = import_between_with(
            &workspace,
            "Brief.PDF",
            &workspace,
            "nested",
            "late",
            &ImportControl::labelled(LABEL),
            |bytes, _| {
                assert_eq!(bytes, source);
                Ok(sample_extraction())
            },
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("changed during import"),
            "{error}"
        );
        assert!(!root.0.join("nested/late").exists());
        assert_eq!(fs::read(&path).unwrap(), b"%PDF-changed-late\n");
    }

    #[test]
    fn failure_and_cancellation_publish_nothing() {
        let root = TempDir::new();
        let source = b"%PDF-1.4\nsynthetic\n".to_vec();
        fs::write(root.0.join("notes.pdf"), &source).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let error = import_between_with(
            &workspace,
            "notes.pdf",
            &workspace,
            "",
            "notes",
            &ImportControl::labelled(LABEL),
            |_, _| Err(converter::invalid("Poppler could not extract this PDF.")),
        )
        .unwrap_err();
        assert!(error.to_string().contains("Poppler"), "{error}");
        assert!(!root.0.join("notes").exists());
        assert_eq!(fs::read(root.0.join("notes.pdf")).unwrap(), source);

        let control = ImportControl::labelled(LABEL);
        let error = import_between_with(
            &workspace,
            "notes.pdf",
            &workspace,
            "",
            "notes",
            &control,
            |_, control| {
                control.cancel()?;
                Ok(sample_extraction())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
        assert!(!root.0.join("notes").exists());
        assert_eq!(fs::read(root.0.join("notes.pdf")).unwrap(), source);
    }

    #[test]
    fn alternate_root_subfolder_receives_the_bundle() {
        let source_root = TempDir::new();
        let destination_root = TempDir::new();
        let source = b"%PDF-1.4\ncross-root\n".to_vec();
        fs::write(source_root.0.join("scan.PDF"), &source).unwrap();
        fs::create_dir(destination_root.0.join("incoming")).unwrap();
        let source_workspace = Workspace::open(&source_root.0).unwrap();
        let destination_workspace = Workspace::open(&destination_root.0).unwrap();
        let imported = import_between_with(
            &source_workspace,
            "scan.PDF",
            &destination_workspace,
            "incoming",
            "scan",
            &ImportControl::labelled(LABEL),
            |bytes, _| {
                assert_eq!(bytes, source);
                Ok(sample_extraction())
            },
        )
        .unwrap();
        assert_eq!(imported.markdown_path, "incoming/scan/scan.md");
        assert!(destination_root.0.join("incoming/scan/scan.md").is_file());
        assert_eq!(
            fs::read(destination_root.0.join("incoming/scan/source/source.pdf")).unwrap(),
            source
        );
        assert_eq!(fs::read(source_root.0.join("scan.PDF")).unwrap(), source);
        assert!(fs::read_dir(&source_root.0).unwrap().count() == 1);
    }

    #[test]
    fn destination_replaced_during_conversion_is_not_published() {
        let root = TempDir::new();
        let source = b"%PDF-1.4\nsynthetic\n".to_vec();
        fs::write(root.0.join("brief.pdf"), &source).unwrap();
        fs::create_dir(root.0.join("destination")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let error = import_between_with(
            &workspace,
            "brief.pdf",
            &workspace,
            "destination",
            "brief",
            &ImportControl::labelled(LABEL),
            |_, _| {
                fs::rename(root.0.join("destination"), root.0.join("moved"))?;
                fs::create_dir(root.0.join("destination"))?;
                Ok(sample_extraction())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("destination moved"), "{error}");
        assert_eq!(fs::read_dir(root.0.join("moved")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(root.0.join("destination")).unwrap().count(), 0);
        assert_eq!(fs::read(root.0.join("brief.pdf")).unwrap(), source);
    }

    fn isolation_blocked(error: &io::Error) -> bool {
        if env::var_os("OFFISH_REQUIRE_PDF_ISOLATION").is_some() {
            return false;
        }
        let text = error.to_string().to_ascii_lowercase();
        text.contains("failed to connect to bus")
            || text.contains("not been booted")
            || text.contains("interactive authentication")
            || text.contains("access denied")
            || text.contains("permission denied")
            || text.contains("systemd user manager")
            || text.contains("needs pdftotext")
            || text.contains("needs pdfinfo")
    }

    #[test]
    fn text_only_import_does_not_need_ocr_tools() {
        let root = TempDir::new();
        let bytes = text_pdf(&[("Single column control.", 72.0, 720.0)]);
        fs::write(root.0.join("plain.pdf"), &bytes).unwrap();
        fs::create_dir(root.0.join("inbox")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        match import_pdf(
            &workspace,
            "plain.pdf",
            "inbox",
            "plain",
            &ImportControl::labelled(LABEL),
        ) {
            Err(error) if isolation_blocked(&error) => {
                eprintln!("PDF_IMPORT_BLOCKED: {error}");
            }
            Err(error) => panic!("{error}"),
            Ok(imported) => {
                assert!(
                    !imported
                        .converter
                        .to_ascii_lowercase()
                        .contains("tesseract"),
                    "{}",
                    imported.converter
                );
                assert!(
                    !imported.command.contains("tesseract"),
                    "{}",
                    imported.command
                );
                let markdown = fs::read_to_string(root.0.join("inbox/plain/plain.md")).unwrap();
                assert!(markdown.contains("Single column control."), "{markdown}");
                assert!(!markdown.contains("uncertain"), "{markdown}");
                assert_eq!(fs::read(root.0.join("plain.pdf")).unwrap(), bytes);
                assert_eq!(
                    fs::read(root.0.join("inbox/plain/source/source.pdf")).unwrap(),
                    bytes
                );
            }
        }
    }

    #[test]
    fn unicode_whitespace_page_uses_ocr_and_embedded_page_does_not() {
        let pixels = match scan_rgb() {
            Ok(pixels) => pixels,
            Err(error) => {
                if env::var_os("OFFISH_REQUIRE_PDF_ISOLATION").is_some() {
                    panic!("{error}");
                }
                eprintln!("PDF_IMPORT_BLOCKED: {error}");
                return;
            }
        };
        let bytes = whitespace_and_embedded_pdf(&pixels);
        let root = TempDir::new();
        fs::write(root.0.join("mixed.pdf"), &bytes).unwrap();
        fs::create_dir(root.0.join("inbox")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        match import_pdf(
            &workspace,
            "mixed.pdf",
            "inbox",
            "mixed",
            &ImportControl::labelled(LABEL),
        ) {
            Err(error) if isolation_blocked(&error) => {
                eprintln!("PDF_IMPORT_BLOCKED: {error}");
            }
            Err(error) => panic!("{error}"),
            Ok(imported) => {
                eprintln!("PDF_IMPORT_VERSIONS: {}", imported.converter);
                let markdown = fs::read_to_string(root.0.join("inbox/mixed/mixed.md")).unwrap();
                let report =
                    fs::read_to_string(root.0.join("inbox/mixed/source/import-report.md")).unwrap();
                let page1 = page_section(&markdown, 1);
                let page2 = page_section(&markdown, 2);
                assert!(page1.contains("Embedded page stays literal."), "{page1}");
                assert!(!page1.to_ascii_lowercase().contains("ocr"), "{page1}");
                assert!(!page1.contains("uncertain"), "{page1}");
                assert!(
                    page2.to_ascii_lowercase().contains("pilot")
                        || page2.to_ascii_lowercase().contains("december"),
                    "{page2}"
                );
                assert!(report.contains("- Page 1: embedded text."), "{report}");
                assert!(
                    report.contains("- Page 2: offline English OCR."),
                    "{report}"
                );
                assert!(
                    imported
                        .converter
                        .to_ascii_lowercase()
                        .contains("tesseract"),
                    "{}",
                    imported.converter
                );
                assert_eq!(fs::read(root.0.join("mixed.pdf")).unwrap(), bytes);
                assert_eq!(
                    fs::read(root.0.join("inbox/mixed/source/source.pdf")).unwrap(),
                    bytes
                );
            }
        }
    }

    #[test]
    fn native_mixed_pdf_import_matches_p3_t04() {
        let bytes = match mixed_fixture() {
            Ok(bytes) => bytes,
            Err(error) => {
                if env::var_os("OFFISH_REQUIRE_PDF_ISOLATION").is_some() {
                    panic!("{error}");
                }
                eprintln!("PDF_IMPORT_BLOCKED: {error}");
                return;
            }
        };
        let source_root = TempDir::new();
        let destination_root = TempDir::new();
        fs::write(source_root.0.join("mixed.PDF"), &bytes).unwrap();
        fs::create_dir(destination_root.0.join("incoming")).unwrap();
        let source_workspace = Workspace::open(&source_root.0).unwrap();
        let destination_workspace = Workspace::open(&destination_root.0).unwrap();
        let started = Instant::now();
        let imported = import_pdf_between(
            &source_workspace,
            "mixed.PDF",
            &destination_workspace,
            "incoming",
            "mixed",
            &ImportControl::labelled(LABEL),
        );
        match imported {
            Err(error) if isolation_blocked(&error) => {
                eprintln!("PDF_IMPORT_BLOCKED: {error}");
            }
            Err(error) => panic!("{error}"),
            Ok(imported) => {
                assert!(started.elapsed() < Duration::from_secs(60));
                eprintln!("PDF_IMPORT_VERSIONS: {}", imported.converter);
                assert!(
                    imported
                        .converter
                        .to_ascii_lowercase()
                        .contains("pdftotext"),
                    "{}",
                    imported.converter
                );
                assert!(
                    imported
                        .converter
                        .to_ascii_lowercase()
                        .contains("tesseract"),
                    "{}",
                    imported.converter
                );
                assert_eq!(imported.source_sha256, converter::sha256(&bytes));
                assert_eq!(fs::read(source_root.0.join("mixed.PDF")).unwrap(), bytes);
                let copy = destination_root.0.join("incoming/mixed/source/source.pdf");
                assert_eq!(fs::read(&copy).unwrap(), bytes);
                let markdown =
                    fs::read_to_string(destination_root.0.join("incoming/mixed/mixed.md")).unwrap();
                let report = fs::read_to_string(
                    destination_root
                        .0
                        .join("incoming/mixed/source/import-report.md"),
                )
                .unwrap();
                assert!(markdown.contains("# Page 1\n"), "{markdown}");
                assert!(markdown.contains("# Page 2\n"), "{markdown}");
                assert!(markdown.contains("# Page 3\n"), "{markdown}");
                assert!(markdown.contains("# Page 4\n"), "{markdown}");
                let page1 = page_section(&markdown, 1);
                let page2 = page_section(&markdown, 2);
                let page3 = page_section(&markdown, 3);
                let page4 = page_section(&markdown, 4);
                for line in [
                    "The pilot date is 14 December.",
                    "The pilot has five seats.",
                    "The budget is 3,200 dollars.",
                ] {
                    assert!(page1.contains(line), "{page1}");
                }
                assert!(!page1.contains("uncertain"), "{page1}");
                assert!(
                    page2.to_ascii_lowercase().contains("december")
                        || page2.to_ascii_lowercase().contains("pilot"),
                    "{page2}"
                );
                for line in [
                    "Left column first.",
                    "Left column second.",
                    "Right column first.",
                    "Right column second.",
                ] {
                    assert!(page3.contains(line), "{page3}");
                }
                assert!(
                    page3.contains("Reading order on page 3 is uncertain"),
                    "{page3}"
                );
                assert!(page3.contains("36 pt"), "{page3}");
                assert!(report.contains("page 3"), "{report}");
                assert!(report.contains("36 pt"), "{report}");
                assert!(page4.contains("Single column control."), "{page4}");
                assert!(!page4.contains("uncertain"), "{page4}");
                assert!(imported.warnings.iter().any(|note| note.page == 3));
                assert!(imported.warnings.iter().all(|note| note.page != 4));
                assert_eq!(imported.markdown_path, "incoming/mixed/mixed.md");
            }
        }
    }

    fn page_section<'a>(markdown: &'a str, page: u32) -> &'a str {
        let heading = format!("# Page {page}\n");
        let start = markdown
            .find(&heading)
            .unwrap_or_else(|| panic!("missing {heading} in {markdown}"))
            + heading.len();
        let rest = &markdown[start..];
        let end = rest.find("\n# Page ").unwrap_or(rest.len());
        &rest[..end]
    }

    fn text_pdf(lines: &[(&str, f64, f64)]) -> Vec<u8> {
        let mut stream = String::from("BT\n/F1 12 Tf\n");
        for (text, x, y) in lines {
            stream.push_str(&format!("1 0 0 1 {x} {y} Tm\n{} Tj\n", pdf_literal(text)));
        }
        stream.push_str("ET\n");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut body = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(body.len());
            write!(&mut body, "{} 0 obj\n{object}\nendobj\n", index + 1).unwrap();
        }
        let xref = body.len();
        write!(&mut body, "xref\n0 {}\n", objects.len() + 1).unwrap();
        body.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets.iter().skip(1) {
            write!(&mut body, "{offset:010} 00000 n \n").unwrap();
        }
        write!(
            &mut body,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .unwrap();
        body
    }

    fn pdf_literal(text: &str) -> String {
        let mut out = String::from("(");
        for byte in text.bytes() {
            match byte {
                b'(' | b')' | b'\\' => {
                    out.push('\\');
                    out.push(byte as char);
                }
                32..=126 => out.push(byte as char),
                _ => out.push_str(&format!("\\{byte:03o}")),
            }
        }
        out.push(')');
        out
    }

    fn mixed_fixture() -> io::Result<Vec<u8>> {
        if let Ok(path) = env::var("OFFISH_PDF_FIXTURE") {
            return fs::read(path);
        }
        let pixels = scan_rgb()?;
        Ok(mixed_pdf(&pixels))
    }

    fn fixture_font() -> io::Result<PathBuf> {
        if let Some(value) = env::var_os("OFFISH_FIXTURE_FONT") {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Ok(path);
            }
            return Err(io::Error::other(format!(
                "OFFISH_FIXTURE_FONT is not a font file: {}",
                path.display()
            )));
        }
        for candidate in [
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/LiberationSans-Regular.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            let path = Path::new(candidate);
            if path.is_file() {
                return Ok(path.to_path_buf());
            }
        }
        if let Some(root) = env::var_os("SystemRoot") {
            let path = Path::new(&root).join(r"Fonts\arial.ttf");
            if path.is_file() {
                return Ok(path);
            }
        }
        if let Ok(matched) = std::process::Command::new("fc-match")
            .args(["--format", "%{file}", "Liberation Sans"])
            .output()
        {
            let path = PathBuf::from(String::from_utf8_lossy(&matched.stdout).trim());
            if matched.status.success() && path.is_file() {
                return Ok(path);
            }
        }
        Err(io::Error::other(
            "PDF fixture needs Liberation Sans or DejaVu Sans. Set OFFISH_FIXTURE_FONT to a TrueType file.",
        ))
    }

    fn scan_rgb() -> io::Result<Vec<u8>> {
        let font = fixture_font()?;
        let script = r#"
from PIL import Image, ImageDraw, ImageFont
import sys
font = ImageFont.truetype(sys.argv[1], 64)
width, height = int(sys.argv[2]), int(sys.argv[3])
image = Image.new("RGB", (width, height), "white")
draw = ImageDraw.Draw(image)
for index, line in enumerate(sys.argv[4:]):
    draw.text((48, 36 + index * 140), line, fill="black", font=font)
sys.stdout.buffer.write(image.tobytes())
"#;
        let output = std::process::Command::new("python3")
            .arg("-c")
            .arg(script)
            .arg(&font)
            .arg("1600")
            .arg("480")
            .arg("The pilot date is 14 December.")
            .arg("The pilot has five seats.")
            .arg("The budget is 3,200 dollars.")
            .output()
            .map_err(|error| {
                io::Error::other(format!("PDF fixture needs python3 and Pillow: {error}"))
            })?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "PDF fixture image was not drawn. {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        if output.stdout.len() != 1600 * 480 * 3 {
            return Err(io::Error::other(
                "PDF fixture image had an unexpected size.",
            ));
        }
        Ok(output.stdout)
    }

    fn mixed_pdf(pixels: &[u8]) -> Vec<u8> {
        let width = 1600u32;
        let height = 480u32;
        let width_pt = f64::from(width) * 72.0 / 300.0;
        let height_pt = f64::from(height) * 72.0 / 300.0;
        let page1 = show_text(&[
            ("The pilot date is 14 December.", 72.0, 750.0),
            ("The pilot has five seats.", 72.0, 730.0),
            ("The budget is 3,200 dollars.", 72.0, 710.0),
        ]);
        let page3 = show_text(&[
            ("Left column first.", 60.0, 750.0),
            ("Right column first.", 330.0, 750.0),
            ("Left column second.", 60.0, 725.0),
            ("Right column second.", 330.0, 725.0),
        ]);
        let page4 = show_text(&[
            ("Single column control.", 72.0, 750.0),
            ("It stays in one column.", 72.0, 720.0),
        ]);
        let image_content = format!("q\n{width_pt} 0 0 {height_pt} 48 620 cm\n/Im1 Do\nQ\n");
        let mut image = pixels.to_vec();
        image.push(b'\n');
        let objects = [
            bytes(b"<< /Type /Catalog /Pages 2 0 R >>"),
            bytes(b"<< /Type /Pages /Count 4 /Kids [3 0 R 5 0 R 8 0 R 10 0 R] >>"),
            page_object(4, Some(12), None),
            content_object(&page1),
            page_object(6, None, Some(7)),
            content_object(image_content.as_bytes()),
            image_object(width, height, &image),
            page_object(9, Some(12), None),
            content_object(&page3),
            page_object(11, Some(12), None),
            content_object(&page4),
            bytes(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
        ];
        pdf_file(&objects)
    }

    fn whitespace_and_embedded_pdf(pixels: &[u8]) -> Vec<u8> {
        let width = 1600u32;
        let height = 480u32;
        let width_pt = f64::from(width) * 72.0 / 300.0;
        let height_pt = f64::from(height) * 72.0 / 300.0;
        let sentence = "The pilot date is 14 December.";
        let page1 = show_text(&[("Embedded page stays literal.", 72.0, 720.0)]);
        // Invisible text maps to U+1680, which Poppler writes and Rust treats as whitespace.
        // The painted image is the legible raster. Poppler omits U+00A0, so the shell test
        // covers that character directly.
        let page2 = format!(
            "q\n{width_pt} 0 0 {height_pt} 48 360 cm\n/Im1 Do\nQ\nBT\n/F1 12 Tf\n3 Tr\n1 0 0 1 72 80 Tm\n{} Tj\nET\n",
            pdf_literal(sentence)
        );
        let mut codes: Vec<u8> = sentence.bytes().collect();
        codes.sort_unstable();
        codes.dedup();
        let mut entries = String::new();
        for code in &codes {
            entries.push_str(&format!("<{code:02X}> <1680>\n"));
        }
        let cmap = format!(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n{} beginbfchar\n{entries}endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n",
            codes.len()
        );
        let mut image = pixels.to_vec();
        image.push(b'\n');
        let objects = [
            bytes(b"<< /Type /Catalog /Pages 2 0 R >>"),
            bytes(b"<< /Type /Pages /Count 2 /Kids [3 0 R 6 0 R] >>"),
            page_object(4, Some(5), None),
            content_object(&page1),
            bytes(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
            page_object(7, Some(8), Some(10)),
            content_object(page2.as_bytes()),
            bytes(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 9 0 R >>"),
            pdf_stream("", cmap.as_bytes()),
            image_object(width, height, &image),
        ];
        pdf_file(&objects)
    }

    fn show_text(lines: &[(&str, f64, f64)]) -> Vec<u8> {
        let mut stream = String::from("BT\n/F1 12 Tf\n");
        for (text, x, y) in lines {
            stream.push_str(&format!("1 0 0 1 {x} {y} Tm\n{} Tj\n", pdf_literal(text)));
        }
        stream.push_str("ET\n");
        stream.into_bytes()
    }

    fn page_object(contents: u32, font: Option<u32>, image: Option<u32>) -> Vec<u8> {
        let mut resources = String::new();
        if let Some(font) = font {
            resources.push_str(&format!("/Font << /F1 {font} 0 R >> "));
        }
        if let Some(image) = image {
            resources.push_str(&format!("/XObject << /Im1 {image} 0 R >> "));
        }
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {contents} 0 R /Resources << {resources}>> >>").into_bytes()
    }

    fn content_object(data: &[u8]) -> Vec<u8> {
        pdf_stream("", data)
    }

    fn image_object(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        pdf_stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8"
            ),
            data,
        )
    }

    fn pdf_stream(extra: &str, data: &[u8]) -> Vec<u8> {
        let header = if extra.is_empty() {
            format!("<< /Length {} >>\nstream\n", data.len())
        } else {
            format!("<< {extra} /Length {} >>\nstream\n", data.len())
        };
        let mut object = header.into_bytes();
        object.extend_from_slice(data);
        object.extend_from_slice(b"endstream");
        object
    }

    fn pdf_file(objects: &[Vec<u8>]) -> Vec<u8> {
        let mut body = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(body.len());
            write!(&mut body, "{} 0 obj\n", index + 1).unwrap();
            body.extend_from_slice(object);
            body.extend_from_slice(b"\nendobj\n");
        }
        let xref = body.len();
        write!(&mut body, "xref\n0 {}\n", objects.len() + 1).unwrap();
        body.extend_from_slice(b"0000000000 65535 f \n");
        for offset in offsets.iter().skip(1) {
            write!(&mut body, "{offset:010} 00000 n \n").unwrap();
        }
        write!(
            &mut body,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .unwrap();
        body
    }

    fn bytes(text: &[u8]) -> Vec<u8> {
        text.to_vec()
    }
}
