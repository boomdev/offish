//! DOCX import: inspect the package, convert with isolated Pandoc, and publish one new folder.

use crate::workspace::Workspace;
use pulldown_cmark::{Event, Options, Parser, Tag};
use quick_xml::{events::Event as XmlEvent, name::ResolveResult, reader::NsReader};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env, fs,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tar::Archive;
use zip::{CompressionMethod, ZipArchive};

const SOURCE_LIMIT: u64 = 128 * 1024 * 1024;
const ENTRY_LIMIT: usize = 10_000;
const INFLATED_LIMIT: u64 = 512 * 1024 * 1024;
const XML_DEPTH: usize = 128;
const RESULT_LIMIT: usize = 256 * 1024 * 1024;
const RESULT_ENTRIES: usize = 10_000;
const DIAGNOSTIC_LIMIT: usize = 64 * 1024;
const MARKDOWN_LIMIT: usize = 16 * 1024 * 1024;
const IMAGE_LIMIT: usize = 4 * 1024 * 1024;
const SCRATCH_BYTES: u64 = 64 * 1024 * 1024;
const RESULT_TMPFS: u64 = 256 * 1024 * 1024;
const CONVERSION_BUDGET: Duration = Duration::from_secs(60);
const MANAGEMENT_BUDGET: Duration = Duration::from_secs(2);
const CLEANUP_BUDGET: Duration = Duration::from_secs(5);

const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_WORD_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const RELATION_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const PANDOC_COMMAND: &str = "pandoc -f docx /input/source.docx -t gfm-raw_html --track-changes=reject --extract-media=assets -o document.md";
const PANDOC_SCRIPT: &str = "\
set -eu
pandoc --version > /output/converter-version.txt
cd /output
pandoc -f docx /input/source.docx -t gfm-raw_html --track-changes=reject --extract-media=assets -o document.md
exec tar -C /output -cf - .
";

static JOBS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
pub struct ImportControl(Arc<Mutex<ImportState>>);

#[derive(Default, PartialEq, Eq)]
enum ImportState {
    #[default]
    Running,
    Cancelled,
    Publishing,
}

impl ImportControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) -> io::Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if *state == ImportState::Publishing {
            return Err(io::Error::other("The import has started publishing."));
        }
        *state = ImportState::Cancelled;
        Ok(())
    }

    fn check(&self) -> io::Result<()> {
        if *self.0.lock().unwrap_or_else(|error| error.into_inner()) == ImportState::Cancelled {
            return Err(cancelled());
        }
        Ok(())
    }

    fn begin_publication(&self) -> io::Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if *state == ImportState::Cancelled {
            return Err(cancelled());
        }
        *state = ImportState::Publishing;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum LossKind {
    Comments,
    Insertions,
    Deletions,
    PropertyChanges,
    Formatting,
    Layout,
    ExternalMedia,
    EmbeddedObjects,
    UnsupportedPart,
}

impl LossKind {
    fn item(self) -> Loss {
        let (category, detail) = match self {
            Self::Comments => (
                "comments",
                "Comments were omitted from the Markdown. They remain in the original DOCX and its preserved copy.",
            ),
            Self::Insertions => (
                "revisions",
                "Pending insertions were excluded so the Markdown shows the text from before those edits.",
            ),
            Self::Deletions => (
                "revisions",
                "Pending deletions were kept so the Markdown shows the text from before those edits.",
            ),
            Self::PropertyChanges => (
                "revisions",
                "Tracked character-formatting history was omitted. The Markdown keeps the wording.",
            ),
            Self::Formatting => (
                "formatting",
                "Word-only styling such as fonts, sizes, or color was omitted from the Markdown.",
            ),
            Self::Layout => (
                "layout",
                "Page layout and drawing positions were not preserved. Table text is kept as a pipe table when the converter could read it.",
            ),
            Self::ExternalMedia => (
                "media",
                "External media was not fetched or embedded. Ordinary hyperlinks are kept as links.",
            ),
            Self::EmbeddedObjects => ("objects", "Embedded objects were not executed or imported."),
            Self::UnsupportedPart => (
                "unsupported",
                "An unsupported Word part was skipped during inspection.",
            ),
        };
        Loss { category, detail }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Loss {
    pub category: &'static str,
    pub detail: &'static str,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Imported {
    pub markdown_path: String,
    pub report_path: String,
    pub source_sha256: String,
    pub converter: String,
    pub command: &'static str,
    pub assets: Vec<String>,
    pub losses: Vec<Loss>,
    pub warning: Option<String>,
}

#[derive(Debug)]
struct Inspection {
    losses: BTreeSet<LossKind>,
}

struct Limits {
    entries: usize,
    inflated: u64,
    depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            entries: ENTRY_LIMIT,
            inflated: INFLATED_LIMIT,
            depth: XML_DEPTH,
        }
    }
}

struct Conversion {
    version: String,
    files: BTreeMap<String, Vec<u8>>,
}

pub fn import_docx(
    workspace: &Workspace,
    source: &str,
    parent: &str,
    name: &str,
    control: &ImportControl,
) -> io::Result<Imported> {
    import_docx_between(workspace, source, workspace, parent, name, control)
}

pub fn import_docx_between(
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
        |bytes, control| convert_isolated(bytes, control, CONVERSION_BUDGET, PANDOC_SCRIPT),
    )
}

pub(crate) fn prerequisites() -> io::Result<()> {
    tool_on_path("pandoc", "pandoc-cli")?;
    tool_on_path("bwrap", "bubblewrap")?;
    tool_on_path("systemd-run", "systemd")?;
    tool_on_path("systemctl", "systemd")?;
    tool_on_path("bash", "bash")?;
    tool_on_path("tar", "tar")?;
    Ok(())
}

#[cfg(test)]
fn import_with(
    workspace: &Workspace,
    source: &str,
    parent: &str,
    name: &str,
    control: &ImportControl,
    convert: impl FnOnce(&[u8], &ImportControl) -> io::Result<Conversion>,
) -> io::Result<Imported> {
    import_between_with(workspace, source, workspace, parent, name, control, convert)
}

fn import_between_with(
    source_workspace: &Workspace,
    source: &str,
    destination_workspace: &Workspace,
    parent: &str,
    name: &str,
    control: &ImportControl,
    convert: impl FnOnce(&[u8], &ImportControl) -> io::Result<Conversion>,
) -> io::Result<Imported> {
    let source_path = Path::new(source);
    if source.ends_with('/')
        || !source_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("docx"))
    {
        return Err(invalid(
            "Choose a DOCX file. Other formats are not imported here.",
        ));
    }
    let stem = source_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("Choose a DOCX with a valid file name."))?;
    let markdown_name = format!("{stem}.md");
    let source_copy = "source/source.docx";
    let report_path = "source/import-report.md";
    control.check()?;
    let destination = destination_workspace.prepare_import_destination(parent, name)?;
    let original = source_workspace.read_bounded(source, SOURCE_LIMIT)?;
    let hash = sha256(&original);
    let inspection = inspect_docx(&original, &Limits::default())?;
    control.check()?;
    let conversion = convert(&original, control)?;
    control.check()?;
    let again = source_workspace.read_bounded(source, SOURCE_LIMIT)?;
    if again != original {
        return Err(invalid(
            "The DOCX changed during import. Nothing was published, and the original file was left in place.",
        ));
    }
    let markdown = conversion
        .files
        .get("document.md")
        .ok_or_else(|| invalid("Pandoc did not return document.md. Nothing was published."))?;
    if markdown.len() > MARKDOWN_LIMIT {
        return Err(invalid(
            "The Markdown exceeds the 16 MiB editor limit. Nothing was published.",
        ));
    }
    let markdown_text = std::str::from_utf8(markdown).map_err(|_| {
        invalid("Pandoc returned Markdown that is not UTF-8. Nothing was published.")
    })?;
    let assets = validate_markdown(markdown_text, &conversion.files)?;
    let losses: Vec<Loss> = inspection
        .losses
        .iter()
        .copied()
        .map(LossKind::item)
        .collect();
    let report = render_report(&hash, &conversion.version, &assets, &losses);
    let mut bundle = BTreeMap::new();
    bundle.insert(markdown_name.clone(), markdown_text.as_bytes().to_vec());
    bundle.insert(source_copy.to_string(), original);
    bundle.insert(report_path.to_string(), report.into_bytes());
    for asset in &assets {
        let bytes = conversion
            .files
            .get(asset)
            .ok_or_else(|| invalid("An image link does not point at a file in the import folder."))?
            .clone();
        bundle.insert(asset.clone(), bytes);
    }
    let warning = destination_workspace.publish_new_directory(
        parent,
        &destination,
        name,
        |root| write_tree(root, &bundle),
        || control.begin_publication(),
    )?;
    Ok(Imported {
        markdown_path: child_path(parent, name, &markdown_name),
        report_path: child_path(parent, name, report_path),
        source_sha256: hash,
        converter: conversion.version,
        command: PANDOC_COMMAND,
        assets,
        losses,
        warning,
    })
}

fn child_path(parent: &str, name: &str, file: &str) -> String {
    match parent.is_empty() {
        true => format!("{name}/{file}"),
        false => format!("{parent}/{name}/{file}"),
    }
}

pub(crate) fn missing_prerequisite(tool: &str, package: &str) -> String {
    format!(
        "DOCX import needs {tool} from the {package} package. Install it and try again. The editor stays available."
    )
}

fn tool_on_path(name: &str, package: &str) -> io::Result<PathBuf> {
    resolve_tool(name, env::var_os("PATH").as_deref())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, missing_prerequisite(name, package)))
}

fn resolve_tool(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = path?;
    env::split_paths(path).find_map(|directory| {
        let candidate = directory.join(name);
        fs::metadata(&candidate)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|_| candidate)
    })
}

fn systemd_user_ready() -> io::Result<()> {
    let output = manager_command(&["is-system-running"], MANAGEMENT_BUDGET);
    if let Ok((_, stdout, _)) = &output {
        let state = String::from_utf8_lossy(stdout);
        if matches!(state.trim(), "running" | "degraded" | "starting") {
            return Ok(());
        }
    }
    let detail = match output {
        Ok((_, stdout, stderr)) => diagnostic_text(&stderr, &stdout),
        Err(error) => error.to_string(),
    };
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "DOCX import needs a systemd user manager to enforce its time and memory limits. {detail} Start the user manager and try again. The editor stays available."
        ),
    ))
}

#[cfg(test)]
fn isolation_environment_blocked(error: &io::Error) -> bool {
    if env::var_os("OFFISH_REQUIRE_DOCX_ISOLATION").is_some() {
        return false;
    }
    let text = error.to_string().to_ascii_lowercase();
    text.contains("failed to connect to bus")
        || text.contains("not been booted")
        || text.contains("interactive authentication")
        || text.contains("access denied")
        || text.contains("permission denied")
        || text.contains("systemd user manager")
}

fn inspect_docx(bytes: &[u8], limits: &Limits) -> io::Result<Inspection> {
    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        return Err(invalid("The file is not a DOCX package."));
    }
    precheck_archive_names(bytes, limits.entries)?;
    let mut archive = ZipArchive::new(io::Cursor::new(bytes))
        .map_err(|_| invalid("The DOCX package could not be read."))?;
    if archive.len() > limits.entries {
        return Err(invalid(
            "The DOCX exceeds the 10,000 entry archive limit. Nothing was published.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut parts = BTreeMap::new();
    let mut inflated = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| invalid("The DOCX package could not be read."))?;
        if entry.encrypted() {
            return Err(invalid(
                "The DOCX contains an encrypted entry. Nothing was published.",
            ));
        }
        match entry.compression() {
            CompressionMethod::Stored | CompressionMethod::Deflated => {}
            _ => {
                return Err(invalid(
                    "The DOCX contains an unsupported archive compression method. Nothing was published.",
                ));
            }
        }
        let name = entry.name().to_string();
        let normalized = normalize_zip_path(&name)?;
        if entry.is_symlink() {
            return Err(invalid(
                "The DOCX contains a link or special archive entry. Nothing was published.",
            ));
        }
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170000;
            if matches!(kind, 0o120000 | 0o020000 | 0o060000 | 0o010000 | 0o140000) {
                return Err(invalid(
                    "The DOCX contains a link or special archive entry. Nothing was published.",
                ));
            }
        }
        if !entry.is_file() && !entry.is_dir() {
            return Err(invalid(
                "The DOCX contains a special archive entry. Nothing was published.",
            ));
        }
        if !seen.insert(normalized.trim_end_matches('/').to_string()) {
            return Err(invalid(
                "The DOCX contains a duplicate archive path. Nothing was published.",
            ));
        }
        if entry.is_dir() {
            continue;
        }
        let declared = entry.size();
        if inflated.saturating_add(declared) > limits.inflated {
            return Err(invalid(
                "The DOCX exceeds the 512 MiB expanded-data limit. Nothing was published.",
            ));
        }
        let mut body = Vec::new();
        let remaining = limits.inflated - inflated;
        entry
            .by_ref()
            .take(remaining + 1)
            .read_to_end(&mut body)
            .map_err(|_| invalid("The DOCX package could not be read."))?;
        if body.len() as u64 > remaining {
            return Err(invalid(
                "The DOCX exceeds the 512 MiB expanded-data limit. Nothing was published.",
            ));
        }
        inflated += body.len() as u64;
        if normalized.ends_with(".xml") || normalized.ends_with(".rels") {
            reject_xml_entities(&body)?;
            parts.insert(normalized, body);
        }
    }
    let mut inspection = Inspection {
        losses: BTreeSet::new(),
    };
    let mut queue = VecDeque::new();
    let mut visited = BTreeSet::new();
    enqueue_relations(
        "",
        parts.get("_rels/.rels").map(Vec::as_slice).unwrap_or(&[]),
        limits,
        &mut inspection,
        &mut queue,
    )?;
    while let Some(part) = queue.pop_front() {
        if !visited.insert(part.clone()) {
            continue;
        }
        if let Some(body) = parts.get(&part) {
            scan_story(body, limits, &mut inspection)?;
        }
        if let Some(body) = parts.get(&rels_for(&part)) {
            enqueue_relations(
                part_directory(&part),
                body,
                limits,
                &mut inspection,
                &mut queue,
            )?;
        }
    }
    Ok(inspection)
}

fn part_directory(part: &str) -> &str {
    part.rsplit_once('/')
        .map(|(directory, _)| directory)
        .unwrap_or("")
}

fn enqueue_relations(
    directory: &str,
    bytes: &[u8],
    limits: &Limits,
    inspection: &mut Inspection,
    queue: &mut VecDeque<String>,
) -> io::Result<()> {
    for mut relation in read_relations(bytes, limits)? {
        if !relation.external {
            relation.target = resolve_target(directory, &relation.target).unwrap_or_default();
            if relation.target.is_empty() {
                return Err(invalid(
                    "The DOCX contains an unsafe internal relationship. Nothing was published.",
                ));
            }
        }
        classify_relation(&relation, inspection, queue);
    }
    Ok(())
}

fn resolve_target(directory: &str, target: &str) -> Option<String> {
    let combined = if directory.is_empty() {
        target.to_string()
    } else {
        format!("{directory}/{target}")
    };
    sanitize_internal_target(&combined)
}

struct Relation {
    kind: &'static str,
    target: String,
    external: bool,
}

fn classify_relation(
    relation: &Relation,
    inspection: &mut Inspection,
    queue: &mut VecDeque<String>,
) {
    match relation.kind {
        "document" | "header" | "footer" | "footnotes" | "endnotes" | "comments"
            if !relation.external =>
        {
            if relation.kind == "comments" {
                inspection.losses.insert(LossKind::Comments);
            }
            queue.push_back(relation.target.clone());
        }
        "image" if relation.external => {
            inspection.losses.insert(LossKind::ExternalMedia);
        }
        "embedded" => {
            inspection.losses.insert(LossKind::EmbeddedObjects);
        }
        "unsupported" if !relation.external => {
            inspection.losses.insert(LossKind::UnsupportedPart);
        }
        _ => {}
    }
}

fn rels_for(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn read_relations(bytes: &[u8], limits: &Limits) -> io::Result<Vec<Relation>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut reader = NsReader::from_reader(bytes);
    reader.config_mut().check_end_names = true;
    let mut depth = 0usize;
    let mut found = Vec::new();
    loop {
        let event = reader
            .read_resolved_event()
            .map_err(|_| invalid("A DOCX relationship part could not be parsed."))?;
        match &event.1 {
            XmlEvent::Start(_) | XmlEvent::Empty(_) => {
                depth += 1;
                if depth > limits.depth {
                    return Err(depth_error());
                }
                let empty = matches!(event.1, XmlEvent::Empty(_));
                if let Some(relation) = relation_from(&event) {
                    found.push(relation);
                }
                if empty {
                    depth -= 1;
                }
            }
            XmlEvent::End(_) => depth = depth.saturating_sub(1),
            XmlEvent::DocType(_) => {
                return Err(invalid(
                    "The DOCX contains an XML document type or entity declaration. Nothing was published.",
                ));
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(found)
}

fn relation_from(event: &(ResolveResult<'_>, XmlEvent<'_>)) -> Option<Relation> {
    let element = match &event.1 {
        XmlEvent::Start(element) | XmlEvent::Empty(element) => element,
        _ => return None,
    };
    if !matches!(&event.0, ResolveResult::Bound(namespace) if namespace.as_ref() == RELATION_NS)
        || element.local_name().as_ref() != "Relationship"
    {
        return None;
    }
    let typ = attribute(element, "Type")?;
    let target = attribute(element, "Target")?;
    let external = attribute(element, "TargetMode").is_some_and(|mode| mode == "External");
    let kind = relation_kind(&typ)?;
    Some(Relation {
        kind,
        target,
        external,
    })
}

fn relation_kind(typ: &str) -> Option<&'static str> {
    let name = typ.rsplit('/').next().unwrap_or("");
    Some(match name {
        "officeDocument" => "document",
        "header" => "header",
        "footer" => "footer",
        "footnotes" => "footnotes",
        "endnotes" => "endnotes",
        "comments" => "comments",
        "hyperlink" => "hyperlink",
        "image" => "image",
        "styles" | "numbering" | "fontTable" | "theme" | "settings" | "webSettings" | "people"
        | "commentsExtended" | "commentsIds" | "commentsExtensible" => "skip",
        "oleObject" | "chart" | "diagram" | "package" | "subDocument" | "attachedTemplate" => {
            "embedded"
        }
        _ if typ.to_ascii_lowercase().contains("activex")
            || typ.to_ascii_lowercase().contains("oleobject")
            || typ.to_ascii_lowercase().contains("embeddedobject") =>
        {
            "embedded"
        }
        _ => "unsupported",
    })
}

fn sanitize_internal_target(target: &str) -> Option<String> {
    if target.is_empty()
        || target.starts_with('/')
        || target.starts_with('\\')
        || target.contains('\\')
        || target.contains(':')
        || target.contains('%')
        || target.contains('\0')
    {
        return None;
    }
    let mut parts = Vec::new();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn scan_story(bytes: &[u8], limits: &Limits, inspection: &mut Inspection) -> io::Result<()> {
    let mut reader = NsReader::from_reader(bytes);
    reader.config_mut().check_end_names = true;
    let mut depth = 0usize;
    let mut ancestors: Vec<Option<String>> = Vec::new();
    let mut revision = false;
    loop {
        let event = reader
            .read_resolved_event()
            .map_err(|_| invalid("A Word story could not be parsed."))?;
        let empty = matches!(event.1, XmlEvent::Empty(_));
        match event {
            (namespace, XmlEvent::Start(element)) | (namespace, XmlEvent::Empty(element)) => {
                depth += 1;
                if depth > limits.depth {
                    return Err(depth_error());
                }
                let name = word_name(namespace, element.local_name().as_ref());
                if let Some(name) = name.as_deref() {
                    let parent = ancestors.last().and_then(Option::as_deref);
                    note_word_element(name, parent, revision, inspection)?;
                    if matches!(name, "ins" | "del") && !empty {
                        revision = true;
                    }
                }
                if empty {
                    depth -= 1;
                } else {
                    ancestors.push(name);
                }
            }
            (namespace, XmlEvent::End(element)) => {
                if let Some(name) = word_name(namespace, element.local_name().as_ref()) {
                    if matches!(name.as_str(), "ins" | "del") {
                        revision = false;
                    }
                }
                ancestors.pop();
                depth = depth.saturating_sub(1);
            }
            (_, XmlEvent::DocType(_)) => {
                return Err(invalid(
                    "The DOCX contains an XML document type or entity declaration. Nothing was published.",
                ));
            }
            (_, XmlEvent::Eof) => break,
            _ => {}
        }
    }
    Ok(())
}

fn word_name(namespace: ResolveResult<'_>, local: &str) -> Option<String> {
    match namespace {
        ResolveResult::Bound(namespace)
            if matches!(namespace.as_ref(), WORD_NS | STRICT_WORD_NS) =>
        {
            Some(local.to_owned())
        }
        _ => None,
    }
}

fn note_word_element(
    name: &str,
    parent: Option<&str>,
    inside_revision: bool,
    inspection: &mut Inspection,
) -> io::Result<()> {
    const MOVES: &[&str] = &[
        "moveFrom",
        "moveTo",
        "moveFromRangeStart",
        "moveFromRangeEnd",
        "moveToRangeStart",
        "moveToRangeEnd",
        "customXmlMoveFromRangeStart",
        "customXmlMoveFromRangeEnd",
        "customXmlMoveToRangeStart",
        "customXmlMoveToRangeEnd",
    ];
    const STRUCTURAL: &[&str] = &[
        "p",
        "pPr",
        "tbl",
        "tr",
        "tc",
        "sectPr",
        "sdt",
        "customXml",
        "drawing",
        "pict",
        "object",
        "smartTag",
    ];
    const FORMATTING: &[&str] = &[
        "u",
        "sz",
        "szCs",
        "color",
        "highlight",
        "rFonts",
        "shd",
        "spacing",
        "ind",
        "jc",
        "caps",
        "smallCaps",
        "vertAlign",
        "em",
        "position",
        "kern",
        "fitText",
        "effect",
        "w",
        "bdr",
    ];
    const LAYOUT: &[&str] = &[
        "tbl", "sectPr", "drawing", "pict", "pgSz", "pgMar", "cols", "framePr", "tblGrid",
    ];
    if MOVES.contains(&name) {
        return Err(invalid(
            "This DOCX contains tracked moves. Offish cannot establish the text before those edits, so nothing was imported. The original file was not changed.",
        ));
    }
    if matches!(name, "altChunk" | "subDoc") {
        return Err(invalid(
            "This DOCX includes content whose text before editing cannot be established. Nothing was imported. The original file was not changed.",
        ));
    }
    let inline_revision = matches!(name, "ins" | "del");
    if (inline_revision && (parent != Some("p") || inside_revision))
        || (inside_revision && STRUCTURAL.contains(&name))
        || (name.ends_with("Change") && name != "rPrChange")
        || matches!(
            name,
            "cellIns"
                | "cellDel"
                | "cellMerge"
                | "numberingChange"
                | "customXmlInsRangeStart"
                | "customXmlInsRangeEnd"
                | "customXmlDelRangeStart"
                | "customXmlDelRangeEnd"
        )
    {
        return Err(invalid(
            "This DOCX contains a structural insertion or deletion. Offish cannot establish the text before that edit, so nothing was imported. The original file was not changed.",
        ));
    }
    if matches!(
        name,
        "comment" | "commentRangeStart" | "commentRangeEnd" | "commentReference"
    ) {
        inspection.losses.insert(LossKind::Comments);
    } else if name == "ins" {
        inspection.losses.insert(LossKind::Insertions);
    } else if name == "del" {
        inspection.losses.insert(LossKind::Deletions);
    } else if name.ends_with("Change") {
        inspection.losses.insert(LossKind::PropertyChanges);
    }
    if FORMATTING.contains(&name) {
        inspection.losses.insert(LossKind::Formatting);
    }
    if LAYOUT.contains(&name) {
        inspection.losses.insert(LossKind::Layout);
    }
    Ok(())
}

fn attribute(element: &quick_xml::events::BytesStart<'_>, name: &str) -> Option<String> {
    element
        .try_get_attribute(name)
        .ok()
        .flatten()
        .map(|value| value.value.into_owned())
}

fn reject_xml_entities(bytes: &[u8]) -> io::Result<()> {
    let lower = bytes.to_ascii_lowercase();
    if lower.windows(9).any(|window| window == b"<!doctype")
        || lower.windows(8).any(|window| window == b"<!entity")
    {
        return Err(invalid(
            "The DOCX contains an XML document type or entity declaration. Nothing was published.",
        ));
    }
    Ok(())
}

fn precheck_archive_names(bytes: &[u8], entry_limit: usize) -> io::Result<()> {
    let eocd = find_eocd(bytes)?;
    if eocd + 22 > bytes.len() {
        return Err(invalid("The DOCX package could not be read."));
    }
    let count = u16::from_le_bytes(bytes[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
    if count > entry_limit {
        return Err(invalid(
            "The DOCX exceeds the 10,000 entry archive limit. Nothing was published.",
        ));
    }
    let size = u32::from_le_bytes(bytes[eocd + 12..eocd + 16].try_into().unwrap()) as usize;
    let offset = u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    let Some(end) = offset.checked_add(size) else {
        return Err(invalid("The DOCX package could not be read."));
    };
    if end > bytes.len() {
        return Err(invalid("The DOCX package could not be read."));
    }
    let mut cursor = offset;
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        if cursor + 46 > end || bytes[cursor..cursor + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(invalid("The DOCX package could not be read."));
        }
        let name_len =
            u16::from_le_bytes(bytes[cursor + 28..cursor + 30].try_into().unwrap()) as usize;
        let extra_len =
            u16::from_le_bytes(bytes[cursor + 30..cursor + 32].try_into().unwrap()) as usize;
        let comment_len =
            u16::from_le_bytes(bytes[cursor + 32..cursor + 34].try_into().unwrap()) as usize;
        let name_start = cursor + 46;
        let Some(name_end) = name_start.checked_add(name_len) else {
            return Err(invalid("The DOCX package could not be read."));
        };
        if name_end > end {
            return Err(invalid("The DOCX package could not be read."));
        }
        let name = std::str::from_utf8(&bytes[name_start..name_end]).map_err(|_| {
            invalid("The DOCX contains an unsafe archive path. Nothing was published.")
        })?;
        let normalized = normalize_zip_path(name)?;
        if !seen.insert(normalized.trim_end_matches('/').to_string()) {
            return Err(invalid(
                "The DOCX contains a duplicate archive path. Nothing was published.",
            ));
        }
        let Some(next) = name_end
            .checked_add(extra_len)
            .and_then(|value| value.checked_add(comment_len))
        else {
            return Err(invalid("The DOCX package could not be read."));
        };
        cursor = next;
    }
    Ok(())
}

fn find_eocd(bytes: &[u8]) -> io::Result<usize> {
    if bytes.len() < 22 {
        return Err(invalid("The DOCX package could not be read."));
    }
    let start = bytes.len().saturating_sub(22 + 65_535);
    let mut index = bytes.len() - 22;
    loop {
        if bytes[index..index + 4] == [0x50, 0x4b, 0x05, 0x06] {
            return Ok(index);
        }
        if index == start {
            break;
        }
        index -= 1;
    }
    Err(invalid("The DOCX package could not be read."))
}

fn normalize_zip_path(name: &str) -> io::Result<String> {
    if name.is_empty()
        || name.starts_with(['/', '\\'])
        || name.contains(['\\', '\0'])
        || name.contains(':')
    {
        return Err(invalid(
            "The DOCX contains an unsafe archive path. Nothing was published.",
        ));
    }
    let directory = name.ends_with('/');
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(invalid(
            "The DOCX contains an unsafe archive path. Nothing was published.",
        ));
    }
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid(
                "The DOCX contains an unsafe archive path. Nothing was published.",
            ));
        }
    }
    let mut normalized = trimmed.to_string();
    if directory {
        normalized.push('/');
    }
    Ok(normalized)
}

fn validate_markdown(markdown: &str, files: &BTreeMap<String, Vec<u8>>) -> io::Result<Vec<String>> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let mut assets = BTreeSet::new();
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::HtmlBlock) => {
                return Err(invalid(
                    "Pandoc produced unsupported HTML. Nothing was published.",
                ));
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let path = relative_asset(&dest_url).ok_or_else(|| {
                    invalid(
                        "The conversion included a remote or unsafe image. Offish does not fetch or publish it, so nothing was published.",
                    )
                })?;
                let bytes = files.get(&path).ok_or_else(|| {
                    invalid("An image link does not point at a file in the import folder.")
                })?;
                validate_image(&path, bytes)?;
                assets.insert(path);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if !allowed_link(&dest_url) {
                    return Err(invalid(
                        "The conversion included an unsupported link. Nothing was published.",
                    ));
                }
            }
            Event::FootnoteReference(_) | Event::Start(Tag::FootnoteDefinition(_)) => {
                return Err(invalid(
                    "Pandoc produced a footnote, which this Markdown profile does not accept. Nothing was published.",
                ));
            }
            _ => {}
        }
    }
    Ok(assets.into_iter().collect())
}

fn relative_asset(url: &str) -> Option<String> {
    if url.is_empty()
        || url != url.trim()
        || url.starts_with('/')
        || url.starts_with("//")
        || url.contains(['\\', ':', '?', '#', '\0'])
    {
        return None;
    }
    let mut parts = Vec::new();
    for part in url.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        parts.push(part);
    }
    let joined = parts.join("/");
    image_kind(&joined)?;
    Some(joined)
}

fn image_kind(path: &str) -> Option<&'static str> {
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpeg"),
        "gif" => Some("gif"),
        "webp" => Some("webp"),
        "svg" => Some("svg"),
        _ => None,
    }
}

fn validate_image(path: &str, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > IMAGE_LIMIT {
        return Err(invalid(
            "An extracted image exceeds the 4 MiB preview limit. Nothing was published.",
        ));
    }
    if image_kind(path) == Some("svg") {
        let lower = bytes.to_ascii_lowercase();
        if lower.windows(7).any(|window| window == b"<script")
            || lower.windows(11).any(|window| window == b"javascript:")
            || lower.windows(7).any(|window| window == b"onload=")
            || lower.windows(8).any(|window| window == b"onerror=")
            || lower.windows(14).any(|window| window == b"<foreignobject")
        {
            return Err(invalid(
                "An extracted SVG contains active content and was not published.",
            ));
        }
    }
    Ok(())
}

fn allowed_link(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() || url.starts_with("//") || url.contains(['\\', '\0']) {
        return false;
    }
    match url.split_once(':') {
        None => !url.starts_with('/'),
        Some((scheme, _)) => {
            matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto"
            )
        }
    }
}

fn render_report(hash: &str, version: &str, assets: &[String], losses: &[Loss]) -> String {
    let mut report = String::new();
    report.push_str("# Import report\n\n");
    report.push_str(&format!("Source SHA-256: `{hash}`\n\n"));
    report.push_str(&format!("Converter: {version}\n\n"));
    report.push_str(&format!("Command: `{PANDOC_COMMAND}`\n\n"));
    report.push_str("The original DOCX was left in place. This folder contains a byte copy at `source.docx`.\n\n");
    report.push_str("## Assets\n\n");
    if !assets.is_empty() {
        report.push_str("Paths are relative to the import folder.\n\n");
    }
    if assets.is_empty() {
        report.push_str("No images were extracted.\n\n");
    } else {
        for asset in assets {
            report.push_str(&format!("- `{asset}`\n"));
        }
        report.push('\n');
    }
    report.push_str("## Losses\n\n");
    if losses.is_empty() {
        report.push_str("No comments, tracked changes, direct formatting, or blocked media were detected. Word page layout is still not reproduced.\n");
    } else {
        for loss in losses {
            report.push_str(&format!("- {} ({})\n", loss.detail, loss.category));
        }
    }
    report
}

fn write_tree(root: &Path, files: &BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    for (relative, bytes) in files {
        let path = checked_child(root, relative)?;
        if let Some(parent) = path.parent() {
            ensure_dirs(root, parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    Ok(())
}

fn checked_child(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if relative.is_empty() || relative.starts_with('/') || relative.contains('\\') {
        return Err(invalid("The import result used an unsafe path."));
    }
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid("The import result used an unsafe path."));
        }
        path.push(part);
    }
    Ok(path)
}

fn ensure_dirs(root: &Path, directory: &Path) -> io::Result<()> {
    let relative = directory
        .strip_prefix(root)
        .map_err(|_| invalid("The import result escaped its folder."))?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(invalid("The import result escaped its folder."));
        };
        current.push(name);
        match open_dir(&current) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new().mode(0o755).create(&current)?;
                open_dir(&current)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn open_dir(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn convert_isolated(
    bytes: &[u8],
    control: &ImportControl,
    budget: Duration,
    script: &str,
) -> io::Result<Conversion> {
    control.check()?;
    systemd_user_ready()?;
    let pandoc = tool_on_path("pandoc", "pandoc-cli")?;
    let bwrap = tool_on_path("bwrap", "bubblewrap")?;
    let bash = tool_on_path("bash", "bash")?;
    let tar = tool_on_path("tar", "tar")?;
    let staging = PrivateInput::create(bytes)?;
    let args = sandbox_args(&bash, &tar, &pandoc, &staging.file, script)?;
    let unit = format!(
        "offish-docx-{}-{}.service",
        std::process::id(),
        JOBS.fetch_add(1, Ordering::Relaxed)
    );
    let mut command = Command::new(tool_on_path("systemd-run", "systemd")?);
    command
        .args([
            "--user",
            "--collect",
            "--wait",
            "--pipe",
            "--quiet",
            "--service-type=exec",
            &format!("--unit={unit}"),
            "-p",
            "MemoryMax=512M",
            "-p",
            "CPUQuota=100%",
            "-p",
            "TasksMax=64",
            "-p",
            &format!("RuntimeMaxSec={}", budget.as_secs().max(1)),
            "-p",
            "TimeoutStopSec=1s",
            "-p",
            "KillMode=control-group",
            "--",
        ])
        .arg(bwrap)
        .args(args);
    control.check()?;
    let deadline = Instant::now() + budget;
    let mut child = spawn_piped(&mut command).map_err(|error| {
        io::Error::other(format!(
            "DOCX import could not start the isolated converter: {error}"
        ))
    })?;
    let result = collect_output(&mut child, deadline, RESULT_LIMIT, Some(control));
    let cleanup = if result.is_err() {
        stop_unit(&unit, &mut child)
    } else {
        confirm_stopped(&unit, MANAGEMENT_BUDGET)
    };
    if let Err(error) = cleanup {
        let path = staging.directory.clone();
        std::mem::forget(staging);
        return Err(io::Error::other(format!(
            "{error} Private input remains at {}.",
            path.display()
        )));
    }
    let (status, stdout, stderr) = result?;
    control.check()?;
    if !status.success() {
        return Err(invalid(&format!(
            "Pandoc could not convert this DOCX. Nothing was published. {}",
            diagnostic_text(&stderr, &[])
        )));
    }
    unpack_conversion(&stdout)
}

struct PrivateInput {
    directory: PathBuf,
    file: PathBuf,
}

impl PrivateInput {
    fn create(bytes: &[u8]) -> io::Result<Self> {
        let directory = env::temp_dir().join(format!(
            "offish-docx-{}-{}",
            std::process::id(),
            JOBS.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let stage = Self {
            file: directory.join("source.docx"),
            directory,
        };
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&stage.file)?;
        output.write_all(bytes)?;
        output.sync_all()?;
        Ok(stage)
    }
}

impl Drop for PrivateInput {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn sandbox_args(
    bash: &Path,
    tar_bin: &Path,
    pandoc: &Path,
    input: &Path,
    script: &str,
) -> io::Result<Vec<String>> {
    let mut args = vec![
        "--unshare-all".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--clearenv".into(),
        "--setenv".into(),
        "HOME".into(),
        "/tmp/home".into(),
        "--setenv".into(),
        "LANG".into(),
        "C.UTF-8".into(),
        "--setenv".into(),
        "LC_ALL".into(),
        "C.UTF-8".into(),
        "--setenv".into(),
        "TMPDIR".into(),
        "/tmp/scratch".into(),
        "--setenv".into(),
        "PATH".into(),
        "/usr/bin".into(),
        "--ro-bind".into(),
        canonical(pandoc)?.display().to_string(),
        "/usr/bin/pandoc".into(),
        "--ro-bind".into(),
        canonical(bash)?.display().to_string(),
        "/usr/bin/bash".into(),
        "--ro-bind".into(),
        canonical(tar_bin)?.display().to_string(),
        "/usr/bin/tar".into(),
        "--symlink".into(),
        "bash".into(),
        "/usr/bin/sh".into(),
        "--ro-bind".into(),
        "/usr/lib".into(),
        "/usr/lib".into(),
        "--symlink".into(),
        "usr/lib".into(),
        "/lib64".into(),
        "--ro-bind".into(),
        canonical(input)?.display().to_string(),
        "/input/source.docx".into(),
        "--dev".into(),
        "/dev".into(),
        "--proc".into(),
        "/proc".into(),
        "--size".into(),
        SCRATCH_BYTES.to_string(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--size".into(),
        RESULT_TMPFS.to_string(),
        "--tmpfs".into(),
        "/output".into(),
        "--dir".into(),
        "/tmp/home".into(),
        "--dir".into(),
        "/tmp/scratch".into(),
        "--chdir".into(),
        "/output".into(),
    ];
    for (host, guest) in [
        ("/usr/share/haskell-pandoc", "/usr/share/haskell-pandoc"),
        ("/etc/fonts", "/etc/fonts"),
        ("/usr/share/fonts", "/usr/share/fonts"),
    ] {
        if fs::metadata(host)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
        {
            args.push("--ro-bind".into());
            args.push(host.into());
            args.push(guest.into());
        }
    }
    args.push("--".into());
    args.push("/usr/bin/bash".into());
    args.push("-c".into());
    args.push(script.into());
    Ok(args)
}

fn canonical(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("DOCX import could not resolve {}: {error}", path.display()),
        )
    })
}

fn spawn_piped(command: &mut Command) -> io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

type CommandOutput = (ExitStatus, Vec<u8>, Vec<u8>);

fn collect_output(
    child: &mut Child,
    deadline: Instant,
    output_limit: usize,
    control: Option<&ImportControl>,
) -> io::Result<CommandOutput> {
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let mut output = Vec::new();
    let mut diagnostics = Vec::new();
    loop {
        if let Some(control) = control {
            control.check()?;
        }
        if stdout.is_none() && stderr.is_none() {
            if let Some(status) = child.try_wait()? {
                return Ok((status, output, diagnostics));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(timed_out());
        }
        let mut pipes = [
            libc::pollfd {
                fd: stdout.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: stderr.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let wait = remaining.as_millis().clamp(1, 50) as i32;
        let ready = unsafe { libc::poll(pipes.as_mut_ptr(), pipes.len() as libc::nfds_t, wait) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if pipes[0].revents != 0 {
            consume_pipe(&mut stdout, &mut output, output_limit, "result")?;
        }
        if pipes[1].revents != 0 {
            consume_pipe(
                &mut stderr,
                &mut diagnostics,
                DIAGNOSTIC_LIMIT,
                "diagnostic",
            )?;
        }
    }
}

fn consume_pipe(
    pipe: &mut Option<impl Read>,
    output: &mut Vec<u8>,
    limit: usize,
    stream: &str,
) -> io::Result<()> {
    let Some(reader) = pipe else {
        return Ok(());
    };
    let mut buffer = [0; 32 * 1024];
    let count = reader.read(&mut buffer)?;
    if count == 0 {
        *pipe = None;
    } else if count > limit.saturating_sub(output.len()) {
        return Err(invalid(&format!(
            "The converter exceeded its {stream} limit. Nothing was published."
        )));
    } else {
        output.extend_from_slice(&buffer[..count]);
    }
    Ok(())
}

fn unpack_conversion(bytes: &[u8]) -> io::Result<Conversion> {
    let mut archive = Archive::new(io::Cursor::new(bytes));
    archive.set_preserve_permissions(false);
    archive.set_unpack_xattrs(false);
    let mut files = BTreeMap::new();
    let mut count = 0usize;
    let mut total = 0usize;
    for entry in archive
        .entries()
        .map_err(|_| invalid("The converter returned an unusable result."))?
    {
        let mut entry = entry.map_err(|_| invalid("The converter returned an unusable result."))?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            return Err(invalid(
                "The converter returned a link or special file. Nothing was published.",
            ));
        }
        let path = entry
            .path()
            .map_err(|_| invalid("The converter returned an unsafe path."))?
            .into_owned();
        let relative = normalize_result_path(&path)?;
        if files.contains_key(&relative) {
            return Err(invalid(
                "The converter returned a duplicate path. Nothing was published.",
            ));
        }
        let mut body = Vec::new();
        entry
            .by_ref()
            .take((RESULT_LIMIT + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| invalid("The converter returned an unusable result."))?;
        count += 1;
        total = total.saturating_add(body.len());
        if count > RESULT_ENTRIES || total > RESULT_LIMIT {
            return Err(invalid(
                "The converter exceeded the result entry or size limit. Nothing was published.",
            ));
        }
        if relative != "document.md"
            && relative != "converter-version.txt"
            && !relative.starts_with("assets/")
        {
            return Err(invalid(
                "The converter returned an unexpected file. Nothing was published.",
            ));
        }
        files.insert(relative, body);
    }
    let version_bytes = files
        .remove("converter-version.txt")
        .ok_or_else(|| invalid("The isolated converter did not report its version."))?;
    let version_text = String::from_utf8(version_bytes)
        .map_err(|_| invalid("The converter version was not readable."))?;
    let version = version_text.lines().next().unwrap_or("").trim().to_string();
    if !version.to_ascii_lowercase().starts_with("pandoc ") {
        return Err(invalid(
            "The isolated converter did not identify itself as Pandoc. Nothing was published.",
        ));
    }
    if !files.contains_key("document.md") {
        return Err(invalid(
            "Pandoc did not return document.md. Nothing was published.",
        ));
    }
    Ok(Conversion { version, files })
}

fn normalize_result_path(path: &Path) -> io::Result<String> {
    let mut text = path
        .to_str()
        .ok_or_else(|| invalid("The converter returned a path that is not UTF-8."))?
        .to_string();
    while text.starts_with("./") {
        text = text[2..].to_string();
    }
    if text.is_empty() || text.starts_with('/') || text.contains('\\') || text.contains('\0') {
        return Err(invalid("The converter returned an unsafe path."));
    }
    for part in text.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid("The converter returned an unsafe path."));
        }
    }
    Ok(text)
}

fn manager_command(args: &[&str], budget: Duration) -> io::Result<CommandOutput> {
    let mut command = Command::new(tool_on_path("systemctl", "systemd")?);
    command.arg("--user").args(args);
    let mut child = spawn_piped(&mut command)?;
    let result = collect_output(&mut child, Instant::now() + budget, DIAGNOSTIC_LIMIT, None);
    if result.is_err() {
        let _ = child.kill();
        child.wait()?;
    }
    result
}

fn stop_unit(unit: &str, launcher: &mut Child) -> io::Result<()> {
    let deadline = Instant::now() + CLEANUP_BUDGET;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let stopped = manager_command(&["stop", unit], remaining.min(MANAGEMENT_BUDGET));
        if launcher.try_wait()?.is_some() {
            // A successful manager query also handles a naturally completed, collected unit.
            return confirm_stopped(unit, MANAGEMENT_BUDGET);
        }
        // The launcher could still be submitting StartTransientUnit. If stop did
        // not find the unit yet, keep the launcher alive and retry.
        if stopped.is_ok_and(|(status, _, _)| status.success()) {
            while Instant::now() < deadline {
                if launcher.try_wait()?.is_some() {
                    return confirm_stopped(unit, MANAGEMENT_BUDGET);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = launcher.kill();
    launcher.wait()?;
    Err(io::Error::other(format!(
        "Could not confirm converter unit {unit} stopped before the cleanup deadline."
    )))
}

fn confirm_stopped(unit: &str, budget: Duration) -> io::Result<()> {
    let (status, stdout, stderr) = manager_command(
        &["show", "-p", "LoadState", "-p", "ActiveState", unit],
        budget,
    )?;
    let states = String::from_utf8_lossy(&stdout);
    if status.success()
        && states
            .lines()
            .any(|line| matches!(line, "ActiveState=inactive" | "ActiveState=failed"))
    {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Could not confirm converter unit {unit} stopped. {}",
        diagnostic_text(&stderr, &stdout)
    )))
}

fn diagnostic_text(stderr: &[u8], stdout: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stderr).trim().to_string();
    if text.is_empty() {
        text = String::from_utf8_lossy(stdout).trim().to_string();
    }
    let mut compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.len() > 2_000 {
        compact.truncate(compact.floor_char_boundary(2_000));
    }
    compact
}

fn sha256(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        write!(&mut text, "{byte:02x}").expect("hash text");
    }
    text
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "DOCX import was cancelled. Nothing was published.",
    )
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "DOCX import exceeded the 60 second limit and was stopped. Nothing was published.",
    )
}

fn depth_error() -> io::Error {
    invalid("The DOCX exceeds the 128-level XML nesting limit. Nothing was published.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "offish-docx-test-{}-{}",
                std::process::id(),
                JOBS.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(name: &str, bytes: &[u8], writer: &mut ZipWriter<io::Cursor<Vec<u8>>>) {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file(name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }

    fn minimal_docx(document: &str) -> Vec<u8> {
        let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
        store(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
            &mut writer,
        );
        store(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
            &mut writer,
        );
        store("word/document.xml", document.as_bytes(), &mut writer);
        writer.finish().unwrap().into_inner()
    }

    fn word_document(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>{body}</w:body></w:document>"#
        )
    }

    #[test]
    fn rejects_archive_traversal_duplicates_entities_and_special_entries() {
        let error = inspect_docx(b"not a zip", &Limits::default()).unwrap_err();
        assert!(error.to_string().contains("not a DOCX"));

        let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
        store("../outside.txt", b"no", &mut writer);
        let bytes = writer.finish().unwrap().into_inner();
        assert!(
            inspect_docx(&bytes, &Limits::default())
                .unwrap_err()
                .to_string()
                .contains("unsafe archive path")
        );

        let bytes = stored_zip(&[
            ("word/document.xml", b"<w:document/>"),
            ("word/document.xml", b"<w:document/>"),
        ]);
        assert!(
            inspect_docx(&bytes, &Limits::default())
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );

        let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
        writer
            .add_symlink(
                "word/link",
                "target",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert!(
            inspect_docx(&bytes, &Limits::default())
                .unwrap_err()
                .to_string()
                .contains("special")
        );

        let document = word_document(
            r#"<!DOCTYPE document [<!ENTITY example "text">]><w:p><w:r><w:t>Hi</w:t></w:r></w:p>"#,
        );
        let error = inspect_docx(&minimal_docx(&document), &Limits::default()).unwrap_err();
        assert!(error.to_string().contains("entity"));
    }

    #[test]
    fn rejects_moves_structural_revisions_and_enforces_the_expansion_budget() {
        let moved =
            word_document(r#"<w:moveFrom w:id="1"><w:r><w:t>moved</w:t></w:r></w:moveFrom>"#);
        assert!(
            inspect_docx(&minimal_docx(&moved), &Limits::default())
                .unwrap_err()
                .to_string()
                .contains("tracked moves")
        );

        let table = word_document(
            r#"<w:ins w:id="1"><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:ins>"#,
        );
        assert!(
            inspect_docx(&minimal_docx(&table), &Limits::default())
                .unwrap_err()
                .to_string()
                .contains("structural")
        );

        let plain = word_document(r#"<w:p><w:r><w:t>Hello</w:t></w:r></w:p>"#);
        let error = inspect_docx(
            &minimal_docx(&plain),
            &Limits {
                entries: 10,
                inflated: 8,
                depth: 128,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("512 MiB") || error.to_string().contains("expanded"));
    }

    #[test]
    fn records_comment_and_revision_categories_without_their_text() {
        let document = word_document(
            r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:rPr><w:b/><w:color w:val="336699"/></w:rPr><w:t>Visible</w:t></w:r><w:commentRangeEnd w:id="0"/></w:p><w:p><w:ins w:id="1"><w:r><w:t>PENDING INSERT</w:t></w:r></w:ins><w:del w:id="2"><w:r><w:delText>kept deletion</w:delText></w:r></w:del></w:p>"#,
        );
        let inspection = inspect_docx(&minimal_docx(&document), &Limits::default()).unwrap();
        assert!(inspection.losses.contains(&LossKind::Comments));
        assert!(inspection.losses.contains(&LossKind::Insertions));
        assert!(inspection.losses.contains(&LossKind::Deletions));
        assert!(inspection.losses.contains(&LossKind::Formatting));
        let report = render_report(
            "abc",
            "pandoc 3.11",
            &[],
            &inspection
                .losses
                .iter()
                .copied()
                .map(LossKind::item)
                .collect::<Vec<_>>(),
        );
        assert!(!report.contains("PENDING INSERT"));
        assert!(!report.contains("kept deletion"));
        assert!(report.contains("Comments were omitted"));
        assert!(report.contains("Pending insertions"));
        assert!(report.contains("Pending deletions"));
    }

    #[test]
    fn markdown_validation_rejects_html_and_remote_images() {
        let mut files = BTreeMap::new();
        files.insert("assets/pixel.png".to_string(), vec![1, 2, 3]);
        let assets = validate_markdown(
            "See [assumptions](https://example.org/assumptions)\n\n![](assets/pixel.png)\n",
            &files,
        )
        .unwrap();
        assert_eq!(assets, vec!["assets/pixel.png".to_string()]);
        assert!(validate_markdown("<div>no</div>\n", &files).is_err());
        assert!(validate_markdown("![](https://example.org/pixel.png)\n", &files).is_err());
        assert!(validate_markdown("[go](javascript:alert(1))\n", &files).is_err());
    }

    #[test]
    fn missing_prerequisite_names_the_package_and_keeps_the_editor_available() {
        let message = missing_prerequisite("pandoc", "pandoc-cli");
        assert!(message.contains("pandoc-cli"));
        assert!(message.contains("editor stays available"));
        assert!(resolve_tool("pandoc", Some(std::ffi::OsStr::new("/nowhere"))).is_none());
    }

    #[test]
    fn publication_preserves_source_bytes_and_refuses_collisions() {
        let root = TempDir::new();
        let source = minimal_docx(&word_document("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>"));
        fs::write(root.0.join("Annual report.v2.DOCX"), &source).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let control = ImportControl::new();
        let imported = import_with(
            &workspace,
            "Annual report.v2.DOCX",
            "",
            "brief",
            &control,
            |bytes, _| {
                assert_eq!(bytes, source);
                let mut files = BTreeMap::new();
                files.insert("document.md".to_string(), b"# Pilot brief\n".to_vec());
                Ok(Conversion {
                    version: "pandoc 3.11".to_string(),
                    files,
                })
            },
        )
        .unwrap();
        assert_eq!(imported.markdown_path, "brief/Annual report.v2.md");
        assert_eq!(imported.report_path, "brief/source/import-report.md");
        assert!(!root.0.join("brief/source.docx").exists());
        assert!(!root.0.join("brief/import-report.md").exists());
        assert_eq!(
            fs::read(root.0.join("Annual report.v2.DOCX")).unwrap(),
            source
        );
        assert_eq!(
            fs::read(root.0.join("brief/source/source.docx")).unwrap(),
            source
        );
        assert_eq!(
            fs::read(root.0.join("brief/Annual report.v2.md")).unwrap(),
            b"# Pilot brief\n"
        );
        assert!(
            fs::read_to_string(root.0.join("brief/source/import-report.md"))
                .unwrap()
                .contains(&imported.source_sha256)
        );
        let again = import_with(
            &workspace,
            "Annual report.v2.DOCX",
            "",
            "brief",
            &control,
            |_, _| {
                panic!("collision must be detected before conversion");
            },
        )
        .unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(root.0.join("brief/Annual report.v2.md")).unwrap(),
            b"# Pilot brief\n"
        );
    }

    #[test]
    fn cancellation_publishes_nothing() {
        let root = TempDir::new();
        fs::write(
            root.0.join("brief.docx"),
            minimal_docx(&word_document("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>")),
        )
        .unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let control = ImportControl::new();
        control.cancel().unwrap();
        let error = import_with(&workspace, "brief.docx", "", "brief", &control, |_, _| {
            panic!("cancelled import must not convert");
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(!root.0.join("brief").exists());
        assert!(
            fs::read(root.0.join("brief.docx"))
                .unwrap()
                .starts_with(b"PK")
        );
    }

    #[test]
    fn cancellation_after_conversion_and_during_staging_does_not_publish() {
        let root = TempDir::new();
        let source = minimal_docx(&word_document("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>"));
        fs::write(root.0.join("brief.docx"), &source).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let control = ImportControl::new();
        let error = import_with(
            &workspace,
            "brief.docx",
            "",
            "brief",
            &control,
            |_, control| {
                control.cancel()?;
                Ok(Conversion {
                    version: "pandoc 3.11".into(),
                    files: BTreeMap::from([("document.md".into(), b"# Hi".to_vec())]),
                })
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(!root.0.join("brief").exists());
        assert_eq!(fs::read(root.0.join("brief.docx")).unwrap(), source);

        let control = ImportControl::new();
        let destination = workspace.prepare_import_destination("", "brief").unwrap();
        let error = workspace
            .publish_new_directory(
                "",
                &destination,
                "brief",
                |stage| {
                    fs::write(stage.join("document.md"), b"# Hi")?;
                    control.cancel()
                },
                || control.begin_publication(),
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }

    #[test]
    fn refuses_a_destination_replaced_during_conversion() {
        let root = TempDir::new();
        let source = minimal_docx(&word_document("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>"));
        fs::write(root.0.join("brief.docx"), &source).unwrap();
        fs::create_dir(root.0.join("destination")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let error = import_with(
            &workspace,
            "brief.docx",
            "destination",
            "brief",
            &ImportControl::new(),
            |_, _| {
                fs::rename(root.0.join("destination"), root.0.join("moved"))?;
                fs::create_dir(root.0.join("destination"))?;
                Ok(Conversion {
                    version: "pandoc 3.11".into(),
                    files: BTreeMap::from([("document.md".into(), b"# Hi".to_vec())]),
                })
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("destination moved"), "{error}");
        assert_eq!(fs::read_dir(root.0.join("moved")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(root.0.join("destination")).unwrap().count(), 0);
        assert_eq!(fs::read(root.0.join("brief.docx")).unwrap(), source);
    }

    #[test]
    fn rejects_row_revision_markers_and_does_not_report_emphasis_as_lost() {
        let tracked_row = word_document(
            r#"<w:tbl><w:tr><w:trPr><w:ins w:id="1"/></w:trPr><w:tc><w:p><w:r><w:t>Pending row</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        );
        let error = inspect_docx(&minimal_docx(&tracked_row), &Limits::default()).unwrap_err();
        assert!(error.to_string().contains("structural"), "{error}");

        let emphasis =
            word_document("<w:p><w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>Styled</w:t></w:r></w:p>");
        let inspection = inspect_docx(&minimal_docx(&emphasis), &Limits::default()).unwrap();
        assert!(!inspection.losses.contains(&LossKind::Formatting));
    }

    #[test]
    fn docx_files_are_listed_without_becoming_markdown() {
        let root = TempDir::new();
        fs::write(root.0.join("brief.docx"), b"PK").unwrap();
        fs::write(root.0.join("notes.md"), b"# Notes\n").unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let entries = workspace.list("").unwrap();
        let docx = entries
            .iter()
            .find(|entry| entry.name == "brief.docx")
            .unwrap();
        let notes = entries
            .iter()
            .find(|entry| entry.name == "notes.md")
            .unwrap();
        assert_eq!(docx.kind, "docx");
        assert_eq!(notes.kind, "markdown");
        assert_eq!(
            workspace
                .contained_regular(&root.0.join("brief.docx"))
                .unwrap()
                .as_deref(),
            Some("brief.docx")
        );
        assert!(
            workspace
                .contained_regular(&root.0.join("missing.docx"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn symlink_destination_parent_is_not_published() {
        let root = TempDir::new();
        let outside = TempDir::new();
        fs::write(
            root.0.join("brief.docx"),
            minimal_docx(&word_document("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>")),
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside.0, root.0.join("linked")).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        let error = import_with(
            &workspace,
            "brief.docx",
            "linked",
            "brief",
            &ImportControl::new(),
            |_, _| panic!("a linked parent must fail before conversion"),
        )
        .unwrap_err();
        assert!(
            fs::read_dir(&outside.0).unwrap().next().is_none(),
            "publication crossed a symlink: {error}"
        );
        assert!(!outside.0.join("brief").exists(), "{error}");
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for byte in data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = body.len() as u32;
            append_local(&mut body, name, data, 20);
            append_central(&mut central, name, data, offset, 20, 0);
        }
        finish_zip(body, central, files.len())
    }

    fn append_local(out: &mut Vec<u8>, name: &str, data: &[u8], version: u16) {
        let crc = crc32(data);
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
    }

    fn append_central(
        out: &mut Vec<u8>,
        name: &str,
        data: &[u8],
        offset: u32,
        version_made: u16,
        external: u32,
    ) {
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&version_made.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&external.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }

    fn finish_zip(mut body: Vec<u8>, central: Vec<u8>, count: usize) -> Vec<u8> {
        let start = body.len() as u32;
        body.extend_from_slice(&central);
        body.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&(count as u16).to_le_bytes());
        body.extend_from_slice(&(count as u16).to_le_bytes());
        body.extend_from_slice(&(central.len() as u32).to_le_bytes());
        body.extend_from_slice(&start.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body
    }

    fn sample_docx() -> Vec<u8> {
        let png = hex_png();
        let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut add = |name: &str, bytes: &[u8]| {
            writer.start_file(name, options).unwrap();
            writer.write_all(bytes).unwrap();
        };
        add("[Content_Types].xml", include_fixture("content-types"));
        add("_rels/.rels", include_fixture("package-rels"));
        add(
            "word/_rels/document.xml.rels",
            include_fixture("document-rels"),
        );
        add("word/styles.xml", include_fixture("styles"));
        add("word/numbering.xml", include_fixture("numbering"));
        add("word/comments.xml", include_fixture("comments"));
        add("word/document.xml", include_fixture("document"));
        add("word/media/pixel.png", &png);
        writer.finish().unwrap().into_inner()
    }

    fn include_fixture(name: &str) -> &'static [u8] {
        match name {
            "content-types" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/comments.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/></Types>",
            "package-rels" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>",
            "document-rels" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdLink\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.org/assumptions\" TargetMode=\"External\"/><Relationship Id=\"rIdImage\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/pixel.png\"/><Relationship Id=\"rIdComments\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments\" Target=\"comments.xml\"/><Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/><Relationship Id=\"rIdNumbering\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/></Relationships>",
            "styles" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr></w:style><w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/></w:style></w:styles>",
            "numbering" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"&#x2022;\"/></w:lvl></w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>",
            "comments" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:comments xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:comment w:id=\"0\" w:author=\"SECRET AUTHOR\"><w:p><w:r><w:t>SECRET COMMENT BODY</w:t></w:r></w:p></w:comment></w:comments>",
            "document" => b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body><w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Pilot brief</w:t></w:r></w:p><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>The pilot date is 14 December.</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Confirm seats</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Review budget</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Target</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Seats</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:hyperlink r:id=\"rIdLink\"><w:r><w:t>See assumptions</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"9525\" cy=\"9525\"/><wp:docPr id=\"1\" name=\"pixel\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"0\" name=\"pixel.png\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rIdImage\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:p><w:commentRangeStart w:id=\"0\"/><w:r><w:t>Visible sentence.</w:t></w:r><w:commentRangeEnd w:id=\"0\"/><w:r><w:commentReference w:id=\"0\"/></w:r></w:p><w:p><w:ins w:id=\"1\" w:author=\"SECRET AUTHOR\"><w:r><w:t>PENDING INSERT</w:t></w:r></w:ins><w:del w:id=\"2\" w:author=\"SECRET AUTHOR\"><w:r><w:delText>kept deletion</w:delText></w:r></w:del></w:p><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/></w:sectPr></w:body></w:document>",
            _ => b"",
        }
    }

    fn hex_png() -> Vec<u8> {
        (0..69)
            .map(|index| {
                const PNG: &[u8] = &[
                    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49,
                    0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02,
                    0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44,
                    0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x00, 0x03, 0x00,
                    0x01, 0x00, 0x05, 0xfe, 0xd2, 0x4a, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
                    0x44, 0xae, 0x42, 0x60, 0x82,
                ];
                PNG[index]
            })
            .collect()
    }

    #[test]
    fn isolated_pandoc_3_11_imports_the_fixture_and_keeps_the_source() {
        let root = TempDir::new();
        let bytes = sample_docx();
        let hash = sha256(&bytes);
        fs::write(root.0.join("pilot.docx"), &bytes).unwrap();
        let workspace = Workspace::open(&root.0).unwrap();
        match import_docx(&workspace, "pilot.docx", "", "pilot", &ImportControl::new()) {
            Err(error) if isolation_environment_blocked(&error) => {
                eprintln!("DOCX_ISOLATION_BLOCKED: {error}");
            }
            Err(error) => panic!("{error}"),
            Ok(imported) => {
                assert!(
                    imported.converter.starts_with("pandoc 3.11"),
                    "{}",
                    imported.converter
                );
                assert_eq!(imported.command, PANDOC_COMMAND);
                assert_eq!(imported.source_sha256, hash);
                let markdown = fs::read_to_string(root.0.join("pilot/pilot.md")).unwrap();
                assert!(markdown.contains("# Pilot brief"), "{markdown}");
                assert!(markdown.contains("- Confirm seats"), "{markdown}");
                assert!(markdown.contains("- Review budget"), "{markdown}");
                assert!(
                    markdown.contains("https://example.org/assumptions"),
                    "{markdown}"
                );
                assert!(markdown.contains("| Item"), "{markdown}");
                assert!(markdown.contains("| Seats"), "{markdown}");
                assert!(markdown.contains("assets/"), "{markdown}");
                assert!(markdown.contains("kept deletion"), "{markdown}");
                assert!(
                    markdown.contains("**The pilot date is 14 December.**"),
                    "{markdown}"
                );
                assert!(!markdown.contains("PENDING INSERT"), "{markdown}");
                assert!(!markdown.contains("SECRET"), "{markdown}");
                let report =
                    fs::read_to_string(root.0.join("pilot/source/import-report.md")).unwrap();
                assert!(report.contains(&hash));
                assert!(report.contains("pandoc 3.11"));
                assert!(report.contains("Comments were omitted"));
                assert!(report.contains("Pending insertions"));
                assert!(report.contains("Pending deletions"));
                assert!(!report.contains("Word-only styling such as"));
                assert!(!report.contains("SECRET COMMENT BODY"));
                assert!(!report.contains("SECRET AUTHOR"));
                assert_eq!(fs::read(root.0.join("pilot.docx")).unwrap(), bytes);
                assert_eq!(
                    fs::read(root.0.join("pilot/source/source.docx")).unwrap(),
                    bytes
                );
                assert!(!imported.assets.is_empty());
                for asset in &imported.assets {
                    assert!(root.0.join("pilot").join(asset).is_file(), "{asset}");
                }
            }
        }
    }

    #[test]
    fn oversized_diagnostics_fail_the_converter_job() {
        // This is a fixed test command emitting a bounded amount of diagnostic text.
        let result = convert_isolated(
            b"PK\x03\x04",
            &ImportControl::new(),
            Duration::from_secs(10),
            "printf '%*s' 66000 'fixture' >&2",
        );
        match result {
            Err(error) if isolation_environment_blocked(&error) => {
                eprintln!("DOCX_ISOLATION_BLOCKED: {error}");
            }
            Err(error) => assert!(error.to_string().contains("diagnostic limit"), "{error}"),
            Ok(_) => panic!("oversized diagnostics must fail conversion"),
        }
    }

    #[test]
    fn isolated_runner_stops_on_timeout_and_cancellation() {
        let script = "(while true; do :; done) & wait\n";
        let control = ImportControl::new();
        let started = Instant::now();
        match convert_isolated(b"PK\x03\x04", &control, Duration::from_secs(1), script) {
            Err(error) if isolation_environment_blocked(&error) => {
                eprintln!("DOCX_ISOLATION_BLOCKED: {error}");
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "timeout took too long"
                );
            }
            Ok(_) => panic!("a looping converter must not succeed"),
        }

        let control = ImportControl::new();
        let cancel = control.clone();
        let cancel_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            cancel.cancel()
        });
        let started = Instant::now();
        let result = convert_isolated(b"PK\x03\x04", &control, Duration::from_secs(30), script);
        cancel_thread.join().unwrap().unwrap();
        match result {
            Err(error) if isolation_environment_blocked(&error) => {
                eprintln!("DOCX_ISOLATION_BLOCKED: {error}");
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::Interrupted, "{error}");
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "cancellation took too long"
                );
            }
            Ok(_) => panic!("a cancelled converter must not succeed"),
        }
    }
}
