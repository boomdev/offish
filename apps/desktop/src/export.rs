//! Offline export of a saved Markdown revision and its confined raster images.

use crate::{
    converter, markdown,
    workspace::{Workspace, context::ContextReader},
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path},
};

const IMAGE_LIMIT: u64 = 4 * 1024 * 1024;
const IMAGE_COUNT: usize = 256;
#[cfg(target_os = "linux")]
const LABEL: &str = "Document export";
#[cfg(target_os = "linux")]
const PANDOC_VERSION: &str = "pandoc 3.11";
#[cfg(target_os = "linux")]
const PDF_ENGINE_VERSION: &str = "WeasyPrint version 70.0";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Docx,
    Pdf,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }
}

pub struct Snapshot {
    markdown: String,
    assets: BTreeMap<String, Vec<u8>>,
    substitutions: BTreeSet<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub converter: String,
    pub style: String,
    pub substitutions: Vec<String>,
}

pub struct Rendered {
    pub bytes: Vec<u8>,
    pub report: Report,
}

pub fn snapshot_in_root(
    root: &Workspace,
    private: &[std::path::PathBuf],
    path: &str,
    expected_revision: &str,
) -> io::Result<Snapshot> {
    let mut reader = ContextReader::new(private);
    let source = reader.selection_document(root, path)?;
    if source.revision != expected_revision {
        return Err(converter::invalid(
            "The Markdown changed. Reload it before exporting.",
        ));
    }
    let original = source
        .text
        .ok_or_else(|| converter::invalid("Choose a saved UTF-8 Markdown document."))?;
    if original.contains('\0') || original.len() > converter::MARKDOWN_LIMIT {
        return Err(converter::invalid(
            "The Markdown contains a NUL or exceeds the 16 MiB export limit.",
        ));
    }
    let front_matter = markdown::front_matter_range(&original);
    let markdown = original[front_matter.as_ref().map_or_else(
        || usize::from(original.starts_with('\u{feff}')) * '\u{feff}'.len_utf8(),
        |range| range.end,
    )..]
        .to_owned();
    let mut substitutions = BTreeSet::new();
    if front_matter.is_some() {
        substitutions
            .insert("Front matter stays in the source Markdown and is omitted from the export.");
    }
    let mut assets = BTreeMap::new();
    let mut image_urls = BTreeMap::new();
    let mut checked: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut input_size = markdown.len() as u64;
    let mut options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    options.insert(Options::ENABLE_GFM);
    let mut in_table = false;
    for event in Parser::new_ext(&markdown, options) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                substitutions.insert("Headings use the export template's heading styles.");
            }
            Event::Start(Tag::List(_)) => {
                substitutions
                    .insert("Lists use the export template's numbering, bullets, and indentation.");
            }
            Event::TaskListMarker(_) => {
                substitutions.insert("Task checkboxes render as static marks.");
            }
            Event::Start(Tag::Table(_)) => {
                in_table = true;
                substitutions.insert("Pipe tables use the export template's table style and automatic column sizing.");
            }
            Event::End(TagEnd::Table) => in_table = false,
            Event::Start(Tag::Link { dest_url, .. }) if portable_link(&dest_url) => {
                substitutions.insert("Web, email, and document anchor links use the export template's hyperlink style.");
            }
            Event::Start(Tag::Link { .. }) => {
                substitutions.insert(
                    "Local-file and unsupported link targets are exported as their labels.",
                );
            }
            Event::Start(Tag::CodeBlock(_)) => {
                substitutions.insert("Code blocks use monospace text with the export template's wrapping and spacing.");
            }
            Event::Start(Tag::BlockQuote(_)) => {
                substitutions
                    .insert("Block quotes use the export template's indentation and spacing.");
            }
            Event::InlineHtml(html) if in_table && html.as_ref() == "<br>" => {
                substitutions.insert("Offish table cell breaks become line breaks in the export.");
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                substitutions.insert("Raw HTML is treated as text and has no active formatting.");
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let Some(path) = image_path(path, &dest_url) else {
                    substitutions.insert("Remote, embedded, or out-of-scope images are exported as their alternative text.");
                    continue;
                };
                let Some(extension) = raster_extension(&path) else {
                    substitutions.insert(
                        "Images other than PNG and JPEG are exported as their alternative text.",
                    );
                    continue;
                };
                let saved = if let Some(saved) = checked.get(&path) {
                    saved.clone()
                } else {
                    if checked.len() >= IMAGE_COUNT {
                        return Err(converter::invalid(
                            "Export supports up to 256 distinct workspace images.",
                        ));
                    }
                    let saved = match reader.read_bounded_bytes(root, &path, IMAGE_LIMIT) {
                        Ok(bytes) if valid_raster(extension, &bytes) => {
                            input_size += bytes.len() as u64;
                            if input_size > converter::SOURCE_LIMIT {
                                return Err(converter::invalid(
                                    "The Markdown and export images exceed 128 MiB.",
                                ));
                            }
                            let name = format!("image-{}.{}", checked.len(), extension);
                            assets.insert(name.clone(), bytes);
                            Some(name)
                        }
                        _ => None,
                    };
                    checked.insert(path, saved.clone());
                    saved
                };
                if let Some(saved) = saved {
                    image_urls.insert(dest_url.into_string(), saved);
                    substitutions.insert(
                        "Workspace PNG and JPEG images are embedded and fitted to the export page.",
                    );
                } else {
                    substitutions.insert("Unavailable, excluded, invalid, or oversized images are exported as their alternative text.");
                }
            }
            _ => {}
        }
    }
    assets.insert("images.json".into(), serde_json::to_vec(&image_urls)?);
    assets.insert(
        "filter.lua".into(),
        include_bytes!("export/filter.lua").to_vec(),
    );
    Ok(Snapshot {
        markdown,
        assets,
        substitutions,
    })
}

fn portable_link(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    !target.contains(['\\', '\0', '\n', '\r'])
        && ["https://", "http://", "mailto:", "#"]
            .into_iter()
            .any(|prefix| lower.starts_with(prefix))
}

fn image_path(document: &str, target: &str) -> Option<String> {
    let target = decode_image_path(target)?;
    if target.is_empty() || target.starts_with('/') || target.contains([':', '?', '#', '\\', '\0'])
    {
        return None;
    }
    let mut path = Path::new(document).parent()?.to_path_buf();
    for piece in Path::new(&target).components() {
        match piece {
            Component::Normal(name) => path.push(name),
            Component::CurDir => (),
            Component::ParentDir if path.pop() => (),
            _ => return None,
        }
    }
    Some(path.to_str()?.replace('\\', "/"))
}

fn decode_image_path(target: &str) -> Option<String> {
    let mut bytes = target.bytes();
    let mut decoded = Vec::with_capacity(target.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

fn raster_extension(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("png") {
        Some("png")
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        Some("jpg")
    } else {
        None
    }
}

fn valid_raster(extension: &str, bytes: &[u8]) -> bool {
    match extension {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        _ => false,
    }
}

#[cfg(not(target_os = "linux"))]
pub fn render(
    snapshot: Snapshot,
    _format: Format,
    _control: &converter::ImportControl,
) -> io::Result<Rendered> {
    let Snapshot {
        markdown: _,
        assets: _,
        substitutions: _,
    } = snapshot;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Document export is currently available on Linux with the qualified converters.",
    ))
}

#[cfg(target_os = "linux")]
pub fn render(
    mut snapshot: Snapshot,
    format: Format,
    control: &converter::ImportControl,
) -> io::Result<Rendered> {
    use converter::tool_on_path;
    control.check()?;
    let bwrap = tool_on_path("bwrap", "bubblewrap", LABEL)?;
    let mut binaries = vec![
        (tool_on_path("bash", "bash", LABEL)?, "/usr/bin/bash".into()),
        (
            tool_on_path("pandoc", "pandoc-cli 3.11", LABEL)?,
            "/usr/bin/pandoc".into(),
        ),
        (tool_on_path("tar", "tar", LABEL)?, "/usr/bin/tar".into()),
    ];
    let lua_re = Path::new("/usr/share/lua/5.4/re.lua");
    if lua_re.is_file() {
        binaries.push((lua_re.to_path_buf(), lua_re.to_string_lossy().into_owned()));
    }
    let mut directories = vec![(
        "/usr/share/haskell-pandoc".into(),
        "/usr/share/haskell-pandoc".into(),
    )];
    let mut environment = Vec::new();
    let (script, style) = match format {
        Format::Docx => (
            include_str!("export/docx.sh"),
            "Pandoc 3.11 reference document",
        ),
        Format::Pdf => {
            if !Path::new("/usr/bin/weasyprint").is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    converter::missing_prerequisite(LABEL, "WeasyPrint 70.0", "python-weasyprint"),
                ));
            }
            binaries.push(("/usr/bin/python3".into(), "/usr/bin/python3".into()));
            let fonts = "/usr/share/fonts/liberation";
            if ["Sans", "Serif", "Mono"].into_iter().any(|family| {
                !Path::new(fonts)
                    .join(format!("Liberation{family}-Regular.ttf"))
                    .is_file()
            }) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    converter::missing_prerequisite(LABEL, "Liberation fonts", "ttf-liberation"),
                ));
            }
            directories.push((fonts.into(), fonts.into()));
            environment.push(("FONTCONFIG_FILE", "/input/assets/fonts.conf"));
            environment.push(("PYTHONDONTWRITEBYTECODE", "1"));
            snapshot.substitutions.insert("The PDF uses the fixed Liberation fonts. Characters absent from those fonts may appear as missing glyphs.");
            snapshot.assets.insert(
                "template.html".into(),
                include_bytes!("export/template.html").to_vec(),
            );
            snapshot.assets.insert(
                "export.css".into(),
                include_bytes!("export/export.css").to_vec(),
            );
            snapshot.assets.insert(
                "fonts.conf".into(),
                include_bytes!("export/fonts.conf").to_vec(),
            );
            (
                include_str!("export/pdf.sh"),
                "Offish print template v1 with Liberation fonts",
            )
        }
    };
    let job = converter::IsolatedJob {
        label: LABEL,
        unit_prefix: "offish-export",
        input_name: "document.md",
        guest_input: "/input/document.md",
        budget: converter::CONVERSION_BUDGET,
        script: script.into(),
        binaries,
        symlinks: Vec::new(),
        optional_dirs: directories,
        extra_env: environment,
    };
    let total_bytes = snapshot
        .assets
        .values()
        .try_fold(snapshot.markdown.len(), |sum, value| {
            sum.checked_add(value.len())
        });
    if total_bytes.is_none_or(|total| total as u64 > converter::SOURCE_LIMIT) {
        return Err(converter::invalid(
            "The staged export input exceeds 128 MiB.",
        ));
    }
    let (status, stdout, stderr) = converter::run_isolated_with_assets(
        snapshot.markdown.as_bytes(),
        Some(&snapshot.assets),
        control,
        &bwrap,
        &job,
        converter::RESULT_LIMIT,
    )?;
    control.check()?;
    if !status.success() {
        let diagnostics = converter::diagnostic_text(&stderr, &[]);
        return Err(io::Error::other(format!(
            "The isolated {} export failed. {diagnostics}",
            format.extension().to_uppercase()
        )));
    }
    let mut files = converter::read_result_tar(&stdout)?;
    let output_name = format!("document.{}", format.extension());
    let expected_entries = if format == Format::Pdf { 3 } else { 2 };
    if files.len() != expected_entries {
        return Err(converter::invalid(
            "The converter returned an unexpected export result.",
        ));
    }
    let pandoc = recorded_version(files.remove("pandoc-version.txt"), PANDOC_VERSION)?;
    let version = if format == Format::Pdf {
        let engine = recorded_version(files.remove("pdf-version.txt"), PDF_ENGINE_VERSION)?;
        format!("{pandoc}, {engine}")
    } else {
        pandoc
    };
    let bytes = files
        .remove(&output_name)
        .ok_or_else(|| converter::invalid("The converter did not return the exported document."))?;
    validate_output(format, &bytes)?;
    if snapshot.substitutions.is_empty() {
        snapshot
            .substitutions
            .insert("Paragraphs use the export template's font and spacing.");
    }
    Ok(Rendered {
        bytes,
        report: Report {
            converter: version,
            style: style.into(),
            substitutions: snapshot
                .substitutions
                .into_iter()
                .map(str::to_owned)
                .collect(),
        },
    })
}

#[cfg(target_os = "linux")]
fn recorded_version(contents: Option<Vec<u8>>, expected: &str) -> io::Result<String> {
    let contents =
        contents.ok_or_else(|| converter::invalid("The converter did not report its version."))?;
    let actual = String::from_utf8_lossy(&contents)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    if actual != expected {
        return Err(converter::invalid(&format!(
            "Export requires {expected}. The converter reported {actual}."
        )));
    }
    Ok(actual)
}

#[cfg(target_os = "linux")]
fn validate_output(format: Format, bytes: &[u8]) -> io::Result<()> {
    let invalid = || converter::invalid("The converter returned a malformed export document.");
    match format {
        Format::Pdf
            if bytes.starts_with(b"%PDF-") && bytes.trim_ascii_end().ends_with(b"%%EOF") =>
        {
            Ok(())
        }
        Format::Pdf => Err(invalid()),
        Format::Docx => {
            let mut archive =
                zip::ZipArchive::new(io::Cursor::new(bytes)).map_err(|_| invalid())?;
            if archive.is_empty() || archive.len() > converter::RESULT_ENTRIES {
                return Err(invalid());
            }
            let mut names = BTreeSet::new();
            let mut inflated = 0u64;
            for index in 0..archive.len() {
                let entry = archive.by_index(index).map_err(|_| invalid())?;
                if entry.enclosed_name().is_none()
                    || entry.is_symlink()
                    || !names.insert(entry.name().to_owned())
                {
                    return Err(invalid());
                }
                inflated = inflated.checked_add(entry.size()).ok_or_else(invalid)?;
                if inflated > 512 * 1024 * 1024 {
                    return Err(invalid());
                }
            }
            if !["[Content_Types].xml", "_rels/.rels", "word/document.xml"]
                .iter()
                .all(|name| names.contains(*name))
            {
                return Err(invalid());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::ActiveWorkspace;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR/YAAAAASUVORK5CYII=";
    const SOURCE: &str = "\u{feff}---\ntitle: Secret metadata\n---\n# Export heading\n\n1. Export ordered item\n\n[Export hyperlink](https://example.com)\n\n| Export table | Value |\n|---|---:|\n| Cell content<br>Continuation | 10 |\n\n![Export image](pixel%20image.png)\n\n![Unfetched image](https://example.com/hidden.png)\n\n[Missing local link](../private.txt)\n\n<img src=\"https://example.com/raw.png\" onerror=\"alert(1)\">\n";

    struct Fixture {
        location: std::path::PathBuf,
        workspace: ActiveWorkspace,
    }

    impl Fixture {
        fn new() -> Self {
            use base64::Engine;
            use std::{
                fs,
                time::{SystemTime, UNIX_EPOCH},
            };
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let location =
                std::env::temp_dir().join(format!("offish-p308-{}-{nonce}", std::process::id()));
            let root = location.join("root");
            fs::create_dir_all(root.join("notes")).unwrap();
            fs::write(root.join("notes/document.md"), SOURCE).unwrap();
            fs::write(
                root.join("notes/pixel image.png"),
                base64::engine::general_purpose::STANDARD
                    .decode(PNG)
                    .unwrap(),
            )
            .unwrap();
            let workspace = ActiveWorkspace::open(
                crate::workspaces::SavedWorkspace {
                    id: 1,
                    roots: vec![root],
                    custom_name: None,
                    retired_root_ids: Default::default(),
                    open_documents: Vec::new(),
                    active_document: None,
                },
                &location.join("recovery"),
            );
            Self {
                location,
                workspace,
            }
        }

        fn snapshot(&self) -> Snapshot {
            let (_, root, path) = self.workspace.route("root-0/notes/document.md").unwrap();
            let revision = root.read(path).unwrap().revision;
            snapshot_in_root(root, &[], path, &revision).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.location);
        }
    }

    #[test]
    fn captures_only_approved_assets_and_reports_substitutions() {
        let fixture = Fixture::new();
        let captured = fixture.snapshot();
        assert_eq!(
            captured
                .assets
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["filter.lua", "image-0.png", "images.json"]
        );
        assert!(!captured.markdown.contains("Secret metadata"));
        assert!(
            captured
                .substitutions
                .iter()
                .any(|entry| entry.starts_with("Remote"))
        );
        assert!(
            captured
                .substitutions
                .iter()
                .any(|entry| entry.starts_with("Local-file"))
        );
        let (_, root, path) = fixture.workspace.route("root-0/notes/document.md").unwrap();
        assert!(snapshot_in_root(root, &[], path, "stale").is_err());
        assert_eq!(
            image_path("notes/document.md", "../pixel.png").as_deref(),
            Some("pixel.png")
        );
        assert_eq!(
            image_path("notes/document.md", "%2e%2e/%2e%2e/secret.png"),
            None
        );
        assert_eq!(
            image_path("notes/document.md", "file:%2F%2Fetc%2Ffoo.png"),
            None
        );
        assert_eq!(
            std::fs::read(fixture.location.join("root/notes/document.md")).unwrap(),
            SOURCE.as_bytes()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires the qualified Pandoc/WeasyPrint packages and systemd user manager"]
    fn p3_t06_native_renders_docx_and_pdf_with_styles_links_and_image() {
        use std::{fs, io::Read, process::Command};
        let fixture = Fixture::new();
        let control = converter::ImportControl::labelled("Document export");
        let docx = render(fixture.snapshot(), Format::Docx, &control).unwrap();
        let pdf = render(fixture.snapshot(), Format::Pdf, &control).unwrap();
        assert!(
            docx.report
                .substitutions
                .iter()
                .any(|entry| entry.starts_with("Pipe tables"))
        );
        assert!(
            pdf.report
                .substitutions
                .iter()
                .any(|entry| entry.starts_with("Front matter"))
        );
        assert!(pdf.report.converter.contains(PDF_ENGINE_VERSION));
        let mut archive = zip::ZipArchive::new(io::Cursor::new(docx.bytes)).unwrap();
        assert!(
            archive
                .file_names()
                .any(|name| name.starts_with("word/media/") && name.ends_with(".png"))
        );
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        for expected in [
            "Heading1",
            "w:numPr",
            "w:tbl",
            "w:br",
            "w:drawing",
            "w:hyperlink",
            "Cell content",
            "Unfetched image",
        ] {
            assert!(xml.contains(expected), "DOCX missing {expected}");
        }
        assert!(!xml.contains("Secret metadata"));
        let mut relationships = String::new();
        archive
            .by_name("word/_rels/document.xml.rels")
            .unwrap()
            .read_to_string(&mut relationships)
            .unwrap();
        assert!(relationships.contains("https://example.com"));
        assert!(!relationships.contains("hidden.png"));
        assert!(!relationships.contains("raw.png"));
        let output = fixture.location.join("rendered.pdf");
        fs::write(&output, pdf.bytes).unwrap();
        let result = Command::new("pdftotext")
            .arg(&output)
            .arg("-")
            .output()
            .unwrap();
        assert!(result.status.success());
        let extracted = String::from_utf8_lossy(&result.stdout);
        for expected in [
            "Export heading",
            "Export ordered item",
            "Export hyperlink",
            "Export table",
            "Cell content",
            "Continuation",
            "Unfetched image",
        ] {
            assert!(
                extracted.contains(expected),
                "PDF missing {expected}: {extracted}"
            );
        }
        assert!(!extracted.contains("Secret metadata"));
        let links = Command::new("pdfinfo")
            .arg("-url")
            .arg(&output)
            .output()
            .unwrap();
        assert!(links.status.success());
        let urls = String::from_utf8_lossy(&links.stdout);
        assert!(urls.contains("https://example.com"));
        assert!(!urls.contains("raw.png"));
        let fonts = Command::new("pdffonts").arg(&output).output().unwrap();
        assert!(fonts.status.success());
        assert!(String::from_utf8_lossy(&fonts.stdout).contains("Liberation-Sans"));
        let images = Command::new("pdfimages")
            .arg("-list")
            .arg(&output)
            .output()
            .unwrap();
        assert!(images.status.success());
        assert!(
            String::from_utf8_lossy(&images.stdout)
                .lines()
                .skip(2)
                .any(|line| line.contains("image"))
        );
        assert_eq!(
            fs::read(fixture.location.join("root/notes/document.md")).unwrap(),
            SOURCE.as_bytes()
        );
    }
}
