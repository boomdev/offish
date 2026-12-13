//! Application-wide DOCX reference documents and PDF print stylesheets.

use crate::{
    docx,
    export::{AppliedTemplate, Format},
    platform::{self, OpenOptionsExt},
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub const BUILTIN_ID: &str = "builtin";
pub const TEMPLATE_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct TemplateInfo {
    pub id: String,
    pub label: String,
    pub builtin: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Catalog {
    templates: Vec<StoredTemplate>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredTemplate {
    id: String,
    format: Format,
    label: String,
}

#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
    #[cfg(test)]
    faults: Faults,
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
struct Faults {
    catalog_sync: bool,
    unlink: bool,
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            #[cfg(test)]
            faults: Faults::default(),
        }
    }

    pub fn list(&self, format: Format) -> io::Result<Vec<TemplateInfo>> {
        let catalog = self.read_catalog()?;
        let mut entries = vec![TemplateInfo {
            id: BUILTIN_ID.into(),
            label: AppliedTemplate::builtin(format).label,
            builtin: true,
        }];
        for template in catalog
            .templates
            .iter()
            .filter(|template| template.format == format)
        {
            entries.push(TemplateInfo {
                id: template.id.clone(),
                label: template.label.clone(),
                builtin: false,
            });
        }
        Ok(entries)
    }

    pub fn import_file(&self, format: Format, path: &Path) -> io::Result<TemplateInfo> {
        let label = filename_label(path)?;
        accepted_extension(format, path)?;
        let bytes = read_bounded(path)?;
        validate(format, &bytes)?;
        self.insert(format, &label, &bytes)
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        if id == BUILTIN_ID {
            return Err(io::Error::other(
                "The built-in template stays available and cannot be removed.",
            ));
        }
        if !valid_id(id) {
            return Err(unavailable());
        }
        let _lock = self.lock()?;
        let mut catalog = self.load_catalog()?;
        let before = catalog.templates.len();
        catalog.templates.retain(|template| template.id != id);
        if catalog.templates.len() != before {
            self.publish_catalog(&catalog)?;
        } else if !self.blob(id).is_file() {
            return Err(unavailable());
        }
        // A catalog that might revert after a crash must still have its data.
        self.sync_catalog()?;
        self.unlink_blob(id).map_err(|error| {
            io::Error::other(format!(
                "The template is no longer listed, but Offish could not delete its stored copy. Cleanup will retry: {error}"
            ))
        })
    }

    pub fn resolve(&self, format: Format, id: &str) -> io::Result<AppliedTemplate> {
        if id == BUILTIN_ID {
            return Ok(AppliedTemplate::builtin(format));
        }
        if !valid_id(id) {
            return Err(unavailable());
        }
        let _lock = self.lock()?;
        let catalog = self.load_catalog()?;
        let template = catalog
            .templates
            .iter()
            .find(|template| template.id == id && template.format == format)
            .ok_or_else(unavailable)?;
        let bytes = self.read_blob(&template.id)?;
        let notes = validate(format, &bytes)?;
        Ok(AppliedTemplate {
            label: template.label.clone(),
            bytes: Some(bytes),
            notes,
        })
    }

    fn insert(&self, format: Format, filename: &str, bytes: &[u8]) -> io::Result<TemplateInfo> {
        let _lock = self.lock()?;
        let mut catalog = self.load_catalog()?;
        let label = unique_label(&catalog, format, filename)?;
        let id = fresh_id(&catalog)?;
        self.write_blob(&id, bytes)?;
        catalog.templates.push(StoredTemplate {
            id: id.clone(),
            format,
            label: label.clone(),
        });
        if let Err(error) = self.publish_catalog(&catalog) {
            let _ = self.unlink_blob(&id);
            return Err(error);
        }
        self.sync_catalog()?;
        Ok(TemplateInfo {
            id,
            label,
            builtin: false,
        })
    }

    fn read_catalog(&self) -> io::Result<Catalog> {
        if !self.root.is_dir() {
            return Ok(Catalog::default());
        }
        let _lock = self.lock()?;
        let catalog = self.load_catalog()?;
        self.reclaim_unlisted(&catalog);
        Ok(catalog)
    }

    fn reclaim_unlisted(&self, catalog: &Catalog) {
        let Ok(files) = fs::read_dir(self.root.join("files")) else {
            return;
        };
        let listed = catalog
            .templates
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut unlisted = files
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let filename = entry.file_name().into_string().ok()?;
                let pending = filename.strip_suffix(".pending");
                let id = pending.unwrap_or(&filename);
                (valid_id(id) && (pending.is_some() || !listed.contains(id))).then_some(filename)
            })
            .peekable();
        if unlisted.peek().is_some() && self.sync_catalog().is_ok() {
            for id in unlisted {
                let _ = self.unlink_blob(&id);
            }
        }
    }

    fn unlink_blob(&self, id: &str) -> io::Result<()> {
        #[cfg(test)]
        if self.faults.unlink {
            return Err(io::Error::other("simulated stored-copy deletion failure"));
        }
        match fs::remove_file(self.blob(id)) {
            Ok(()) => platform::sync_dir_path(&self.root.join("files")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn lock(&self) -> io::Result<File> {
        platform::create_private_dir(&self.root, true)?;
        platform::create_private_dir(&self.root.join("files"), true)?;
        let directory =
            platform::open_with(OpenOptions::new().read(true), &self.root, true, false)?;
        if !platform::private(&directory)? {
            return Err(io::Error::other(
                "The template library directory must be private to this user.",
            ));
        }
        let file = platform::open_with(
            OpenOptions::new().write(true).create(true).mode(0o600),
            &self.root.join("catalog.lock"),
            false,
            false,
        )?;
        // The advisory lock lasts until this file is closed.
        platform::lock(&file)?;
        Ok(file)
    }

    fn load_catalog(&self) -> io::Result<Catalog> {
        let path = self.root.join("catalog.json");
        let file = match platform::open_with(OpenOptions::new().read(true), &path, false, false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Catalog::default()),
            Err(error) => return Err(error),
        };
        serde_json::from_reader(file).map_err(|_| {
            io::Error::other("The template library could not be read. Nothing was changed.")
        })
    }

    fn publish_catalog(&self, catalog: &Catalog) -> io::Result<()> {
        let pending = self.root.join("catalog.json.pending");
        let mut file = platform::open_with(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600),
            &pending,
            false,
            false,
        )?;
        serde_json::to_writer_pretty(&mut file, catalog)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&pending, self.root.join("catalog.json"))
    }

    fn sync_catalog(&self) -> io::Result<()> {
        #[cfg(test)]
        if self.faults.catalog_sync {
            return Err(io::Error::other("simulated catalog directory sync failure"));
        }
        platform::sync_dir_path(&self.root).map_err(|error| {
            io::Error::other(format!(
                "The template list changed, but Offish could not confirm the change was saved: {error}"
            ))
        })
    }

    fn write_blob(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
        let pending = self.root.join("files").join(format!("{id}.pending"));
        let mut file = platform::open_with(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600),
            &pending,
            false,
            false,
        )?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&pending, self.blob(id))?;
        platform::sync_dir_path(&self.root.join("files"))?;
        Ok(())
    }

    fn read_blob(&self, id: &str) -> io::Result<Vec<u8>> {
        let file = platform::open_nofollow(&self.blob(id), false).map_err(|_| unavailable())?;
        let mut bytes = Vec::new();
        file.take(TEMPLATE_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable())?;
        if bytes.len() as u64 > TEMPLATE_LIMIT {
            return Err(io::Error::other(
                "The stored template exceeds the 8 MiB import limit.",
            ));
        }
        Ok(bytes)
    }

    fn blob(&self, id: &str) -> PathBuf {
        self.root.join("files").join(id)
    }
}

fn validate(format: Format, bytes: &[u8]) -> io::Result<Vec<String>> {
    if bytes.len() as u64 > TEMPLATE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The template exceeds the 8 MiB import limit.",
        ));
    }
    match format {
        Format::Docx => docx::validate_reference_docx(bytes),
        Format::Pdf => crate::export_css::validate(bytes),
    }
}

fn accepted_extension(format: Format, path: &Path) -> io::Result<()> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match (format, extension.as_str()) {
        (Format::Docx, "docx") | (Format::Pdf, "css") => Ok(()),
        (Format::Pdf, "pdf") => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A PDF is a rendered file and cannot be used as a template. Choose a .css print stylesheet.",
        )),
        (Format::Docx, _) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a .docx reference document.",
        )),
        (Format::Pdf, _) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a .css print stylesheet.",
        )),
    }
}

fn filename_label(path: &Path) -> io::Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if name.is_empty()
        || name.len() > 180
        || name.chars().any(char::is_control)
        || name.contains(['/', '\\'])
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The template filename cannot be used as a label.",
        ));
    }
    Ok(name.to_string())
}

fn unique_label(catalog: &Catalog, format: Format, filename: &str) -> io::Result<String> {
    let taken = |label: &str| {
        catalog
            .templates
            .iter()
            .any(|template| template.format == format && template.label == label)
    };
    if !taken(filename) {
        return Ok(filename.to_string());
    }
    for suffix in 2..10_000 {
        let candidate = format!("{filename} ({suffix})");
        if !taken(&candidate) {
            return Ok(candidate);
        }
    }
    Err(io::Error::other("Too many templates share that filename."))
}

fn fresh_id(catalog: &Catalog) -> io::Result<String> {
    for _ in 0..8 {
        let id = random_id()?;
        if valid_id(&id) && catalog.templates.iter().all(|template| template.id != id) {
            return Ok(id);
        }
    }
    Err(io::Error::other("Could not generate a template identity."))
}

fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("Could not generate a template identity."))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    let file = platform::open_nofollow(path, false).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a regular template file.",
        )
    })?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a regular template file.",
        ));
    }
    let mut bytes = Vec::new();
    file.take(TEMPLATE_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > TEMPLATE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The template exceeds the 8 MiB import limit.",
        ));
    }
    Ok(bytes)
}

fn unavailable() -> io::Error {
    io::Error::other("That template is no longer available.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    fn library() -> (tempfile_dir::Dir, Library) {
        let dir = tempfile_dir::Dir::new();
        let library = Library::new(dir.path().join("export-templates"));
        (dir, library)
    }

    fn store(name: &str, bytes: &[u8], writer: &mut ZipWriter<io::Cursor<Vec<u8>>>) {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file(name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }

    fn reference(extra: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
        store(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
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
        store(
            "word/document.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Template body</w:t></w:r></w:p></w:body></w:document>"#,
            &mut writer,
        );
        store(
            "word/styles.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#,
            &mut writer,
        );
        for (name, bytes) in extra {
            store(name, bytes, &mut writer);
        }
        writer.finish().unwrap().into_inner()
    }

    fn stored_duplicate(name: &str, data: &[u8]) -> Vec<u8> {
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
        let mut body = Vec::new();
        let mut central = Vec::new();
        for offset_index in 0..2 {
            let offset = body.len() as u32;
            let crc = crc32(data);
            body.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            body.extend_from_slice(&20u16.to_le_bytes());
            body.extend_from_slice(&[0u8; 8]);
            body.extend_from_slice(&crc.to_le_bytes());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(&(name.len() as u16).to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&[0u8; 8]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0u8; 8]);
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
            let _ = offset_index;
        }
        let start = body.len() as u32;
        body.extend_from_slice(&central);
        body.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&2u16.to_le_bytes());
        body.extend_from_slice(&2u16.to_le_bytes());
        body.extend_from_slice(&(central.len() as u32).to_le_bytes());
        body.extend_from_slice(&start.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body
    }

    fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn imports_distinct_labels_persists_and_removes_without_touching_the_source() {
        let (dir, library) = library();
        let source = write_source(dir.path(), "Report.docx", &reference(&[]));
        let before = fs::read(&source).unwrap();
        let first = library.import_file(Format::Docx, &source).unwrap();
        let second = library.import_file(Format::Docx, &source).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(first.label, "Report.docx");
        assert_eq!(second.label, "Report.docx (2)");
        assert!(!first.builtin);
        assert_eq!(fs::read(&source).unwrap(), before);
        let listed = library.list(Format::Docx).unwrap();
        assert_eq!(listed[0].id, BUILTIN_ID);
        assert!(listed.iter().any(|entry| entry.id == first.id));
        assert!(listed.iter().any(|entry| entry.label == "Report.docx (2)"));
        assert!(
            library
                .list(Format::Pdf)
                .unwrap()
                .iter()
                .all(|entry| entry.builtin)
        );
        let reopened = Library::new(dir.path().join("export-templates"));
        assert_eq!(reopened.list(Format::Docx).unwrap().len(), 3);
        let snap = reopened.resolve(Format::Docx, &first.id).unwrap();
        assert_eq!(snap.bytes.as_deref(), Some(before.as_slice()));
        fs::write(reopened.blob(&first.id), b"tampered").unwrap();
        assert_eq!(snap.bytes.as_deref(), Some(before.as_slice()));
        assert!(reopened.resolve(Format::Docx, &first.id).is_err());
        reopened.remove(&second.id).unwrap();
        let after = reopened.list(Format::Docx).unwrap();
        assert!(after.iter().all(|entry| entry.id != second.id));
        assert!(after.iter().any(|entry| entry.id == first.id));
        assert!(reopened.remove(BUILTIN_ID).is_err());
        assert_eq!(
            reopened.resolve(Format::Pdf, BUILTIN_ID).unwrap().bytes,
            None
        );
        assert!(reopened.remove("builtin").is_err());
        assert!(reopened.remove("../catalog.json").is_err());
    }

    #[test]
    fn catalog_publication_failure_keeps_the_previous_library() {
        let (dir, library) = library();
        let stylesheet = write_source(dir.path(), "Print.css", b"body { color: black; }");
        let existing = library.import_file(Format::Pdf, &stylesheet).unwrap();
        fs::create_dir(library.root.join("catalog.json.pending")).unwrap();
        assert!(library.import_file(Format::Pdf, &stylesheet).is_err());
        let reopened = Library::new(library.root.clone());
        assert_eq!(reopened.list(Format::Pdf).unwrap().len(), 2);
        assert!(reopened.resolve(Format::Pdf, &existing.id).is_ok());
        assert_eq!(fs::read_dir(library.root.join("files")).unwrap().count(), 1);
    }

    #[test]
    fn catalog_sync_failure_keeps_the_published_template_resolvable() {
        let (dir, mut library) = library();
        let stylesheet = write_source(dir.path(), "Print.css", b"@page { size: Letter; }");
        library.faults.catalog_sync = true;
        assert!(library.import_file(Format::Pdf, &stylesheet).is_err());

        let reopened = Library::new(library.root.clone());
        let entries = reopened.list(Format::Pdf).unwrap();
        let custom = entries.iter().find(|entry| !entry.builtin).unwrap();
        assert_eq!(
            reopened
                .resolve(Format::Pdf, &custom.id)
                .unwrap()
                .bytes
                .as_deref(),
            Some(b"@page { size: Letter; }".as_slice())
        );
        assert!(library.remove(&custom.id).is_err());
        assert!(library.blob(&custom.id).is_file());
        assert_eq!(reopened.list(Format::Pdf).unwrap().len(), 1);
        assert!(!library.blob(&custom.id).exists());
    }

    #[test]
    fn stored_copy_deletion_failure_is_reported_and_retried_after_reopen() {
        let (dir, mut library) = library();
        let stylesheet = write_source(dir.path(), "Print.css", b"body { color: black; }");
        let entry = library.import_file(Format::Pdf, &stylesheet).unwrap();
        library.faults.unlink = true;
        let error = library.remove(&entry.id).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("could not delete its stored copy")
        );
        assert!(library.blob(&entry.id).is_file());
        let reopened = Library::new(library.root.clone());
        assert_eq!(reopened.list(Format::Pdf).unwrap().len(), 1);
        assert!(!library.blob(&entry.id).exists());
        assert!(stylesheet.is_file());
    }

    #[test]
    fn rejects_malformed_missing_oversized_and_wrong_format_inputs() {
        let (dir, library) = library();
        let bad = write_source(dir.path(), "notes.docx", b"not a docx");
        assert!(library.import_file(Format::Docx, &bad).is_err());
        assert_eq!(library.list(Format::Docx).unwrap().len(), 1);
        let missing_styles = {
            let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
            store("[Content_Types].xml", b"<Types></Types>", &mut writer);
            store("word/document.xml", b"<w:document/>", &mut writer);
            writer.finish().unwrap().into_inner()
        };
        let incomplete = write_source(dir.path(), "incomplete.docx", &missing_styles);
        assert!(
            library
                .import_file(Format::Docx, &incomplete)
                .unwrap_err()
                .to_string()
                .contains("styles")
        );
        let huge = vec![b'a'; TEMPLATE_LIMIT as usize + 1];
        let oversized = write_source(dir.path(), "big.css", &huge);
        assert!(
            library
                .import_file(Format::Pdf, &oversized)
                .unwrap_err()
                .to_string()
                .contains("8 MiB")
        );
        let pdf = write_source(dir.path(), "sample.pdf", b"%PDF-1.7\n");
        assert!(
            library
                .import_file(Format::Pdf, &pdf)
                .unwrap_err()
                .to_string()
                .contains("rendered file")
        );
        let css_named_pdf = write_source(dir.path(), "sample.css", b"%PDF-1.7\n");
        assert!(library.import_file(Format::Pdf, &css_named_pdf).is_err());
        let docx_as_css = write_source(dir.path(), "sheet.css", &reference(&[]));
        assert!(library.import_file(Format::Pdf, &docx_as_css).is_err());
        assert!(
            library
                .list(Format::Docx)
                .unwrap()
                .iter()
                .all(|entry| entry.builtin)
        );
        assert!(
            library
                .list(Format::Pdf)
                .unwrap()
                .iter()
                .all(|entry| entry.builtin)
        );
        assert_eq!(fs::read(&bad).unwrap(), b"not a docx");
    }

    #[test]
    fn rejects_docx_archive_macros_and_external_relationships() {
        let (dir, library) = library();
        let traversal = {
            let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
            store("../outside.xml", b"<a/>", &mut writer);
            writer.finish().unwrap().into_inner()
        };
        assert!(
            library
                .import_file(
                    Format::Docx,
                    &write_source(dir.path(), "traversal.docx", &traversal)
                )
                .unwrap_err()
                .to_string()
                .contains("unsafe archive path")
        );
        let duplicate = stored_duplicate("word/document.xml", b"<w:document/>");
        assert!(
            library
                .import_file(
                    Format::Docx,
                    &write_source(dir.path(), "duplicate.docx", &duplicate)
                )
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        let entity = {
            let mut writer = ZipWriter::new(io::Cursor::new(Vec::new()));
            store("[Content_Types].xml", b"<Types></Types>", &mut writer);
            store(
                "_rels/.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
                &mut writer,
            );
            store(
                "word/document.xml",
                br#"<?xml version="1.0"?><!DOCTYPE w:document [<!ENTITY x "secret">]><w:document/>"#,
                &mut writer,
            );
            store("word/styles.xml", b"<w:styles/>", &mut writer);
            writer.finish().unwrap().into_inner()
        };
        assert!(
            library
                .import_file(
                    Format::Docx,
                    &write_source(dir.path(), "entity.docx", &entity)
                )
                .unwrap_err()
                .to_string()
                .to_ascii_lowercase()
                .contains("entity")
        );
        let macros = reference(&[("word/vbaProject.bin", b"macro")]);
        assert!(
            library
                .import_file(
                    Format::Docx,
                    &write_source(dir.path(), "macro.docx", &macros)
                )
                .unwrap_err()
                .to_string()
                .contains("macros")
        );
        let external = reference(&[(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://example.test/pixel.png" TargetMode="External"/>
</Relationships>"#,
        )]);
        assert!(
            library
                .import_file(
                    Format::Docx,
                    &write_source(dir.path(), "external.docx", &external)
                )
                .unwrap_err()
                .to_string()
                .contains("external resource")
        );
        let styles = library
            .import_file(
                Format::Docx,
                &write_source(dir.path(), "styles.docx", &reference(&[])),
            )
            .unwrap();
        let resolved = library.resolve(Format::Docx, &styles.id).unwrap();
        assert!(
            resolved
                .notes
                .iter()
                .any(|note| note.contains("body text is not copied"))
        );
    }

    #[test]
    fn rejects_external_css_and_keeps_a_self_contained_stylesheet() {
        let (dir, library) = library();
        for (name, body) in [
            (
                "import.css",
                b"@import \"other.css\";\nbody { color: black; }\n".as_slice(),
            ),
            (
                "url.css",
                b"body { background: url(https://example.test/a.png); }\n",
            ),
            (
                "file.css",
                b"body { background: url(\"file:///etc/passwd\"); }\n",
            ),
            (
                "escaped.css",
                br"body { background: \75 rl(https://example.test/a.png); }",
            ),
            (
                "font.css",
                b"@font-face { font-family: X; src: local(\"Arial\"); }\n",
            ),
        ] {
            let path = write_source(dir.path(), name, body);
            let error = library.import_file(Format::Pdf, &path).unwrap_err();
            assert!(
                error.to_string().contains("external dependency"),
                "{name}: {error}"
            );
            assert_eq!(fs::read(&path).unwrap(), body);
        }
        let commented = write_source(
            dir.path(),
            "comment.css",
            b"/* @import \"hidden.css\"; url(https://example.test/a.png) */\n@page { size: 180mm 240mm; margin: 12mm; }\nhtml { font: 16pt/1.4 \"Liberation Serif\", serif; }\n",
        );
        let imported = library.import_file(Format::Pdf, &commented).unwrap();
        let resolved = library.resolve(Format::Pdf, &imported.id).unwrap();
        assert!(resolved.bytes.unwrap().starts_with(b"/* @import"));
        assert!(
            resolved
                .notes
                .iter()
                .any(|note| note.contains("External files"))
        );
        assert_eq!(library.list(Format::Pdf).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_import_leaves_the_library_unchanged() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, library) = library();
        let first = library
            .import_file(
                Format::Docx,
                &write_source(dir.path(), "kept.docx", &reference(&[])),
            )
            .unwrap();
        let files = library.root.join("files");
        fs::set_permissions(&files, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = library.import_file(
            Format::Docx,
            &write_source(dir.path(), "second.docx", &reference(&[])),
        );
        fs::set_permissions(&files, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(failed.is_err());
        let listed = library.list(Format::Docx).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].id, first.id);
        let stored: Vec<_> = fs::read_dir(&files)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.ends_with(".pending"))
            .collect();
        assert_eq!(stored, vec![first.id]);
    }
}

#[cfg(test)]
mod tempfile_dir {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    pub struct Dir(PathBuf);

    impl Dir {
        pub fn new() -> Self {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "offish-templates-{}-{}-{nonce}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(
                    self.0.join("export-templates/files"),
                    fs::Permissions::from_mode(0o700),
                );
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
