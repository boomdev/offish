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

#[path = "export/review.rs"]
pub(crate) mod review;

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

/// Bytes copied before conversion so later library changes cannot affect the job.
pub struct AppliedTemplate {
    pub label: String,
    pub bytes: Option<Vec<u8>>,
    pub notes: Vec<String>,
}

impl AppliedTemplate {
    pub fn builtin(format: Format) -> Self {
        Self {
            label: match format {
                Format::Docx => "Built-in reference document",
                Format::Pdf => "Built-in print stylesheet",
            }
            .into(),
            bytes: None,
            notes: Vec::new(),
        }
    }
}

pub struct Snapshot {
    // Windows library builds keep this captured snapshot opaque: render returns
    // Unsupported without inspecting it. Linux rendering and the shared tests
    // read every field.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    markdown: String,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    review: review::Review,
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    assets: BTreeMap<String, Vec<u8>>,
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    substitutions: BTreeSet<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub converter: String,
    pub style: String,
    pub template: String,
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
    let (markdown, review) = review::stage(&markdown);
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
    assets.insert("review.json".into(), serde_json::to_vec(&review)?);
    assets.insert(
        "review.lua".into(),
        include_bytes!("export/review.lua").to_vec(),
    );
    Ok(Snapshot {
        markdown,
        review,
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

#[cfg(any(test, target_os = "linux"))]
struct PreparedTemplate {
    script: &'static str,
    style: String,
}

#[cfg(any(test, target_os = "linux"))]
fn prepare_template(
    format: Format,
    template: &AppliedTemplate,
    assets: &mut BTreeMap<String, Vec<u8>>,
) -> io::Result<PreparedTemplate> {
    if template
        .bytes
        .as_ref()
        .is_some_and(|bytes| bytes.is_empty())
    {
        return Err(converter::invalid("The selected template is empty."));
    }
    let custom = template.bytes.as_ref();
    let (script, style) = match format {
        Format::Docx => {
            if let Some(bytes) = custom {
                assets.insert("reference.docx".into(), bytes.clone());
                (
                    include_str!("export/docx-reference.sh"),
                    "Imported reference document".into(),
                )
            } else {
                (
                    include_str!("export/docx.sh"),
                    "Pandoc 3.11 reference document".into(),
                )
            }
        }
        Format::Pdf => {
            assets.insert(
                "template.html".into(),
                include_bytes!("export/template.html").to_vec(),
            );
            assets.insert(
                "export.css".into(),
                custom
                    .cloned()
                    .unwrap_or_else(|| include_bytes!("export/export.css").to_vec()),
            );
            assets.insert(
                "fonts.conf".into(),
                include_bytes!("export/fonts.conf").to_vec(),
            );
            (
                include_str!("export/pdf.sh"),
                if custom.is_some() {
                    "Imported print stylesheet".into()
                } else {
                    "Offish print template v1 with Liberation fonts".into()
                },
            )
        }
    };
    Ok(PreparedTemplate { script, style })
}

#[cfg(not(target_os = "linux"))]
pub fn render(
    snapshot: Snapshot,
    _format: Format,
    _template: &AppliedTemplate,
    _control: &converter::ImportControl,
) -> io::Result<Rendered> {
    let _snapshot = snapshot;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Document export is currently available on Linux with the qualified converters.",
    ))
}

#[cfg(target_os = "linux")]
pub fn render(
    mut snapshot: Snapshot,
    format: Format,
    template: &AppliedTemplate,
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
    binaries.extend(converter::pandoc_lua_runtime());
    let mut directories = vec![(
        "/usr/share/haskell-pandoc".into(),
        "/usr/share/haskell-pandoc".into(),
    )];
    let mut environment = Vec::new();
    if format == Format::Pdf {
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
    }
    if snapshot.review.toc {
        snapshot.substitutions.insert(match format {
            Format::Docx => "The table of contents is a live Word field. Update the field in Word to calculate page numbers.",
            Format::Pdf => "The table of contents links to document headings.",
        });
    }
    if snapshot.review.comments {
        snapshot.substitutions.insert(match format {
            Format::Docx => "Anchored comments become native Word comments.",
            Format::Pdf => "Review comments are omitted from PDF.",
        });
    }
    if snapshot.review.revisions {
        snapshot.substitutions.insert(match format {
            Format::Docx => "Pending text insertions and deletions become native Word revisions.",
            Format::Pdf => "PDF shows the text as it would appear after accepting pending edits.",
        });
    }
    if snapshot.review.unmatched {
        snapshot.substitutions.insert(
            "Unmatched or overlapping review markers were omitted and their text was kept.",
        );
    }
    let prepared = prepare_template(format, template, &mut snapshot.assets)?;
    let job = converter::IsolatedJob {
        label: LABEL,
        unit_prefix: "offish-export",
        input_name: "document.md",
        guest_input: "/input/document.md",
        budget: converter::CONVERSION_BUDGET,
        script: prepared.script.into(),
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
    let mut substitutions: BTreeSet<String> = snapshot
        .substitutions
        .into_iter()
        .map(str::to_owned)
        .collect();
    substitutions.extend(template.notes.iter().cloned());
    Ok(Rendered {
        bytes,
        report: Report {
            converter: version,
            style: prepared.style,
            template: template.label.clone(),
            substitutions: substitutions.into_iter().collect(),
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
            fs::create_dir_all(location.join("root/notes")).unwrap();
            let location = crate::platform::canonicalize(&location).unwrap();
            let root = location.join("root");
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
            [
                "filter.lua",
                "image-0.png",
                "images.json",
                "review.json",
                "review.lua"
            ]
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

    #[test]
    fn template_bytes_are_staged_without_replacing_the_built_in_profiles() {
        let mut assets = BTreeMap::new();
        let builtin = prepare_template(
            Format::Docx,
            &AppliedTemplate::builtin(Format::Docx),
            &mut assets,
        )
        .unwrap();
        assert!(builtin.script.contains("print-default-data-file"));
        assert!(!assets.contains_key("reference.docx"));
        assert_eq!(builtin.style, "Pandoc 3.11 reference document");
        let reference = b"PK reference bytes".to_vec();
        let custom = AppliedTemplate {
            label: "Report.docx".into(),
            bytes: Some(reference.clone()),
            notes: vec!["The reference document supplies styles and page properties. Its body text is not copied into the export.".into()],
        };
        let mut assets = BTreeMap::new();
        let staged = prepare_template(Format::Docx, &custom, &mut assets).unwrap();
        assert_eq!(assets.get("reference.docx"), Some(&reference));
        assert!(
            staged
                .script
                .contains("--reference-doc=/input/assets/reference.docx")
        );
        assert!(!staged.script.contains("print-default-data-file"));
        assert_eq!(staged.style, "Imported reference document");
        reference_changed_after_snapshot(&reference, assets.get("reference.docx").unwrap());
        let mut assets = BTreeMap::new();
        let pdf = prepare_template(
            Format::Pdf,
            &AppliedTemplate::builtin(Format::Pdf),
            &mut assets,
        )
        .unwrap();
        assert_eq!(
            assets.get("export.css").map(Vec::as_slice),
            Some(include_bytes!("export/export.css").as_slice())
        );
        assert_eq!(pdf.style, "Offish print template v1 with Liberation fonts");
        let css = b"@page { size: 180mm 240mm; }\n".to_vec();
        let custom_pdf = AppliedTemplate {
            label: "Narrow.css".into(),
            bytes: Some(css.clone()),
            notes: Vec::new(),
        };
        let mut assets = BTreeMap::new();
        let staged = prepare_template(Format::Pdf, &custom_pdf, &mut assets).unwrap();
        assert_eq!(assets.get("export.css"), Some(&css));
        assert!(staged.script.contains("-s /input/assets/export.css"));
        assert_eq!(staged.style, "Imported print stylesheet");
        assert!(
            prepare_template(
                Format::Docx,
                &AppliedTemplate {
                    label: "Empty.docx".into(),
                    bytes: Some(Vec::new()),
                    notes: Vec::new(),
                },
                &mut BTreeMap::new(),
            )
            .is_err()
        );
    }

    fn reference_changed_after_snapshot(original: &[u8], staged: &[u8]) {
        let mut changed = original.to_vec();
        changed.push(b'x');
        assert_eq!(staged, original);
        assert_ne!(staged, changed.as_slice());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Pandoc 3.11 and the systemd user manager"]
    fn docx_round_trips_live_toc_anchored_comments_and_pending_edits() {
        use std::{fs, io::Read};

        let fixture = Fixture::new();
        let source = r#"# Summary

Start before the table of contents.

<!-- offish:toc -->

## Terms

<!-- offish:comment-start {"id":"anchor","author":"Reviewer","text":"Check <encoded> headings.","date":"2026-12-28T15:00:00Z"} -->The first line

and the next paragraph<!-- offish:comment-end {"id":"anchor"} -->.

Use the <!-- offish:insertion-start {"author":"Reviewer"} -->new and **bold** wording<!-- offish:insertion-end --><!-- offish:deletion-start {"author":"Reviewer"} -->old wording<!-- offish:deletion-end -->.
"#
        .replace("<encoded>", r"\u003cencoded\u003e");
        let document = fixture.location.join("root/notes/document.md");
        fs::write(&document, &source).unwrap();
        let control = converter::ImportControl::labelled("Document export");
        let rendered = render(
            fixture.snapshot(),
            Format::Docx,
            &AppliedTemplate::builtin(Format::Docx),
            &control,
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(io::Cursor::new(&rendered.bytes)).unwrap();
        let mut read = |name| {
            let mut xml = String::new();
            archive
                .by_name(name)
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            xml
        };
        let xml = read("word/document.xml");
        let toc = xml
            .find(r#"<w:instrText xml:space="preserve"> TOC \o "1-6""#)
            .unwrap();
        let intro = xml.find("Start before the table").unwrap();
        let terms = xml.find(">Terms<").unwrap();
        assert!(intro < toc && toc < terms, "{xml}");
        for required in [
            "w:commentRangeStart",
            "w:commentRangeEnd",
            "w:commentReference",
            "<w:ins ",
            "<w:del ",
            "w:delText",
            "Update this field in Word",
        ] {
            assert!(xml.contains(required), "{required}: {xml}");
        }
        assert!(!xml.contains("offish:"));
        assert!(read("word/comments.xml").contains("Check &lt;encoded&gt; headings."));
        assert!(read("word/_rels/document.xml.rels").contains("relationships/comments"));

        let (_, workspace, _) = fixture.workspace.route("root-0/notes/document.md").unwrap();
        let output = fixture.location.join("root/word.docx");
        fs::write(&output, &rendered.bytes).unwrap();
        let imported = crate::docx::import_docx(
            workspace,
            "word.docx",
            "",
            "round-trip",
            &crate::docx::ImportControl::new(),
        )
        .unwrap();
        let round_trip =
            fs::read_to_string(fixture.location.join("root").join(imported.markdown_path)).unwrap();
        assert!(round_trip.contains(review::TOC), "{round_trip}");
        assert!(
            round_trip.contains(r"Check \u003cencoded\u003e headings."),
            "{round_trip}"
        );
        for required in [
            "<!-- offish:comment-start ",
            "<!-- offish:comment-end ",
            "<!-- offish:insertion-start ",
            "<!-- offish:deletion-start ",
            "old wording",
            "bold",
        ] {
            assert!(round_trip.contains(required), "{required}: {round_trip}");
        }
        assert!(!round_trip.contains("Update this field"));
        assert_eq!(fs::read(&output).unwrap(), rendered.bytes);
        assert_eq!(fs::read_to_string(document).unwrap(), source);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires the qualified Pandoc/WeasyPrint packages and systemd user manager"]
    fn p3_t06_native_renders_docx_and_pdf_with_styles_links_and_image() {
        use std::{fs, io::Read, process::Command};
        let fixture = Fixture::new();
        let control = converter::ImportControl::labelled("Document export");
        let docx = render(
            fixture.snapshot(),
            Format::Docx,
            &AppliedTemplate::builtin(Format::Docx),
            &control,
        )
        .unwrap();
        let pdf = render(
            fixture.snapshot(),
            Format::Pdf,
            &AppliedTemplate::builtin(Format::Pdf),
            &control,
        )
        .unwrap();
        assert_eq!(docx.report.style, "Pandoc 3.11 reference document");
        assert_eq!(docx.report.template, "Built-in reference document");
        assert_eq!(
            pdf.report.style,
            "Offish print template v1 with Liberation fonts"
        );
        assert_eq!(pdf.report.template, "Built-in print stylesheet");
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

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires the qualified Pandoc/WeasyPrint packages and systemd user manager"]
    fn custom_templates_change_docx_styles_and_pdf_typography_without_touching_sources() {
        use std::{
            fs,
            io::{Read, Write},
            process::Command,
        };
        use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
        let fixture = Fixture::new();
        let control = converter::ImportControl::labelled("Document export");
        let default_reference = Command::new("pandoc")
            .args(["--print-default-data-file", "reference.docx"])
            .output()
            .unwrap();
        assert!(default_reference.status.success());
        let reference = marked_reference(&default_reference.stdout);
        let reference_path = fixture.location.join("Report.docx");
        fs::write(&reference_path, &reference).unwrap();
        let css = b"@page { size: 180mm 240mm; margin: 12mm; }\nhtml { color: #141414; font: 16pt/1.45 \"Liberation Serif\", serif; }\nbody { margin: 0; }\nh1 { font-size: 28pt; }\n";
        let css_path = fixture.location.join("Narrow.css");
        fs::write(&css_path, css).unwrap();
        let docx = render(
            fixture.snapshot(),
            Format::Docx,
            &AppliedTemplate {
                label: "Report.docx".into(),
                bytes: Some(reference.clone()),
                notes: vec!["The reference document supplies styles and page properties. Its body text is not copied into the export.".into()],
            },
            &control,
        )
        .unwrap();
        let pdf = render(
            fixture.snapshot(),
            Format::Pdf,
            &AppliedTemplate {
                label: "Narrow.css".into(),
                bytes: Some(css.to_vec()),
                notes: vec!["The print stylesheet controls typography, spacing, and page rules. External files and network content are not loaded.".into()],
            },
            &control,
        )
        .unwrap();
        assert_eq!(docx.report.template, "Report.docx");
        assert_eq!(docx.report.style, "Imported reference document");
        assert!(
            docx.report
                .substitutions
                .iter()
                .any(|note| note.contains("body text is not copied"))
        );
        assert_eq!(pdf.report.template, "Narrow.css");
        assert!(
            pdf.report
                .substitutions
                .iter()
                .any(|note| note.contains("External files"))
        );
        let mut archive = zip::ZipArchive::new(io::Cursor::new(docx.bytes)).unwrap();
        let mut document = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut document)
            .unwrap();
        assert!(document.contains("Export heading"));
        assert!(document.contains("w:w=\"10080\""));
        assert!(!document.contains("TEMPLATE BODY SECRET"));
        let mut styles = String::new();
        archive
            .by_name("word/styles.xml")
            .unwrap()
            .read_to_string(&mut styles)
            .unwrap();
        assert!(styles.contains("OffishTemplateSerif"));
        let output = fixture.location.join("custom.pdf");
        fs::write(&output, &pdf.bytes).unwrap();
        let info = Command::new("pdfinfo").arg(&output).output().unwrap();
        assert!(info.status.success());
        let info = String::from_utf8_lossy(&info.stdout);
        assert!(info.contains("510."), "{info}");
        assert!(!info.contains("A4"));
        let text = Command::new("pdftotext")
            .arg(&output)
            .arg("-")
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&text.stdout).contains("Export heading"));
        let fonts = Command::new("pdffonts").arg(&output).output().unwrap();
        assert!(String::from_utf8_lossy(&fonts.stdout).contains("Liberation-Serif"));
        assert_eq!(fs::read(&reference_path).unwrap(), reference);
        assert_eq!(fs::read(&css_path).unwrap(), css);
        assert_eq!(
            fs::read(fixture.location.join("root/notes/document.md")).unwrap(),
            SOURCE.as_bytes()
        );

        fn marked_reference(bytes: &[u8]) -> Vec<u8> {
            let mut input = zip::ZipArchive::new(io::Cursor::new(bytes.to_vec())).unwrap();
            let mut output = ZipWriter::new(io::Cursor::new(Vec::new()));
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for index in 0..input.len() {
                let mut entry = input.by_index(index).unwrap();
                if entry.is_dir() {
                    continue;
                }
                let name = entry.name().to_owned();
                let mut body = Vec::new();
                entry.read_to_end(&mut body).unwrap();
                if name == "word/document.xml" {
                    let mut text = String::from_utf8(body).unwrap();
                    text = text.replace(
                        "</w:body>",
                        "<w:p><w:r><w:t>TEMPLATE BODY SECRET</w:t></w:r></w:p></w:body>",
                    );
                    if let Some(start) = text.find("<w:pgSz") {
                        let end = start + text[start..].find('>').unwrap();
                        let close = if text[start..=end].contains("/>") {
                            "/>"
                        } else {
                            ">"
                        };
                        text = format!(
                            "{}<w:pgSz w:w=\"10080\" w:h=\"15840\"{close}{}",
                            &text[..start],
                            &text[end + 1..]
                        );
                    } else {
                        text = text.replace(
                            "</w:sectPr>",
                            "<w:pgSz w:w=\"10080\" w:h=\"15840\"/></w:sectPr>",
                        );
                    }
                    body = text.into_bytes();
                } else if name == "word/styles.xml" {
                    let text = String::from_utf8(body).unwrap();
                    let marker = "w:ascii=\"";
                    let start = text.find(marker).unwrap() + marker.len();
                    let end = start + text[start..].find('"').unwrap();
                    body = format!("{}OffishTemplateSerif{}", &text[..start], &text[end..])
                        .into_bytes();
                }
                output.start_file(&name, options).unwrap();
                output.write_all(&body).unwrap();
            }
            output.finish().unwrap().into_inner()
        }
    }
}
