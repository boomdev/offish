use super::*;

#[derive(Serialize)]
pub struct TrashEntry {
    pub id: String,
    pub path: String,
}

#[derive(Serialize, Deserialize)]
struct Origin {
    path: String,
}

impl Workspace {
    fn trash_directory(&self) -> io::Result<File> {
        let private = self
            .recovery_directory()?
            .ok_or_else(|| invalid("Private recovery storage is required for Trash."))?;
        let (device, inode) = identity(&self.root.metadata()?);
        let name = format!("trash-{device}-{inode}");
        let path = descriptor(&private).join(name);
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => private.sync_all()?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        open(&path, true)
    }

    pub fn trash_entry(&self, path: &str) -> io::Result<Option<String>> {
        self.remove_entry(path, false, None)
    }

    pub fn delete_entry(&self, path: &str) -> io::Result<Option<String>> {
        self.remove_entry(path, true, None)
    }

    pub(crate) fn trash_created_markdown(
        &self,
        path: &str,
        parent: (u64, u64),
        revision: &str,
    ) -> io::Result<Option<String>> {
        self.remove_entry(path, false, Some((parent, revision)))
    }

    fn remove_entry(
        &self,
        path: &str,
        permanent: bool,
        created: Option<((u64, u64), &str)>,
    ) -> io::Result<Option<String>> {
        let (source, name) = self.parent(path)?;
        let name = checked_leaf(&name)?;
        let source = independent_directory(&source)?;
        source.lock()?;
        let target = descriptor(&source).join(name);
        let metadata = ordinary_entry(&target)?;
        if let Some((parent, _)) = created {
            let expected_parent =
                Path::new(&self.name).join(Path::new(path).parent().unwrap_or(Path::new("")));
            if identity(&source.metadata()?) != parent
                || !metadata.is_file()
                || fs::read_link(descriptor(&source))? != expected_parent
            {
                return Err(created_changed());
            }
        }
        let trash = self.trash_directory()?;
        let stage = stage_directory(&trash)?;
        let slot_path = stage.0.clone();
        let slot = open(&slot_path, true)?;
        slot.lock()?;
        let mut origin = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(descriptor(&slot).join("origin.json"))?;
        serde_json::to_writer(&mut origin, &Origin { path: path.into() })?;
        origin.sync_all()?;
        // Publish the restore location before removing the workspace entry.
        slot.sync_all()?;
        trash.sync_all()?;
        if let Some(private) = self.recovery_directory()? {
            if metadata.is_file() {
                self.clear_committed_journal(&source, name, &private)?;
            } else if permanent {
                self.check_folder_recovery(
                    &open(&descriptor(&source).join(name), true)?,
                    &private,
                )?;
            }
        }
        if let Some((_, expected)) = created {
            let (current, bytes) = snapshot(&target)?;
            if revision(&current, &bytes) != expected {
                return Err(created_changed());
            }
        }
        rename_exclusive(&source, name, &slot, Path::new("entry")).map_err(trash_move_error)?;
        // The slot now owns user data. The staging guard must never remove it.
        stage.retain();
        let source_warning = entry_sync_warning(&source);
        let slot_warning = entry_sync_warning(&slot);
        if let Some(warning) = source_warning.or(slot_warning) {
            return Ok(Some(if permanent {
                format!("The entry remains in Trash. {warning}")
            } else {
                warning
            }));
        }
        if permanent {
            let entry = descriptor(&slot).join("entry");
            let result = if metadata.is_dir() {
                fs::remove_dir_all(&entry)
            } else {
                fs::remove_file(&entry)
            };
            if let Err(error) = result {
                return Ok(Some(format!(
                    "Could not finish deleting. Any remaining contents are in Trash: {error}"
                )));
            }
            if let Err(error) = slot.sync_all() {
                return Ok(Some(format!(
                    "The entry was deleted, but Trash could not be synced: {error}"
                )));
            }
            let _ = fs::remove_file(descriptor(&slot).join("origin.json"));
            let _ = fs::remove_dir(slot_path);
            return Ok(entry_sync_warning(&trash));
        }
        Ok(None)
    }

    fn check_folder_recovery(&self, directory: &File, recovery: &File) -> io::Result<()> {
        for entry in fs::read_dir(descriptor(directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.check_folder_recovery(&open(&entry.path(), true)?, recovery)?;
            } else if kind.is_file() {
                let name = self.journal_name(directory, Path::new(&entry.file_name()))?;
                if read_pending(&descriptor(recovery).join(name))?.is_some() {
                    return Err(invalid(
                        "Resolve recovery records inside this folder before deleting it permanently.",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn list_trash(&self) -> io::Result<Vec<TrashEntry>> {
        let trash = self.trash_directory()?;
        let mut items = Vec::new();
        for entry in fs::read_dir(descriptor(&trash))? {
            let entry = entry?;
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            if !id.starts_with(".offish-save-") || !entry.file_type()?.is_dir() {
                continue;
            }
            let slot = open(&entry.path(), true)?;
            if !descriptor(&slot)
                .join("entry")
                .symlink_metadata()
                .is_ok_and(|entry| entry.is_file() || entry.is_dir())
            {
                continue;
            }
            let origin = read_origin(&slot)?;
            items.push(TrashEntry {
                id,
                path: origin.path,
            });
        }
        items.sort_by(|a, b| (&a.path, &a.id).cmp(&(&b.path, &b.id)));
        Ok(items)
    }

    pub fn empty_trash(&self) -> io::Result<()> {
        let trash = self.trash_directory()?;
        for entry in fs::read_dir(descriptor(&trash))? {
            let entry = entry?;
            if !entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b".offish-save-")
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let slot = match open(&entry.path(), true) {
                Ok(slot) => slot,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            slot.lock()?;
            let payload = descriptor(&slot).join("entry");
            let metadata = match fs::symlink_metadata(&payload) {
                Ok(metadata) => metadata,
                // The slot can be staging a move, or a restore may have won the lock.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if metadata.is_file() {
                fs::remove_file(&payload)?;
            } else if metadata.is_dir() {
                fs::remove_dir_all(&payload)?;
            } else {
                return Err(invalid(
                    "Only ordinary files and folders can be emptied from Trash.",
                ));
            }
            // Until the payload is gone, its origin remains available for restore.
            slot.sync_all()?;
            if let Err(error) = fs::remove_file(descriptor(&slot).join("origin.json"))
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
            fs::remove_dir(entry.path())?;
            trash.sync_all()?;
        }
        Ok(())
    }

    pub fn restore_entry(&self, id: &str) -> io::Result<Option<String>> {
        if !id.starts_with(".offish-save-") || id.contains('/') {
            return Err(invalid("Invalid Trash entry."));
        }
        let trash = self.trash_directory()?;
        let slot = open(&descriptor(&trash).join(id), true)?;
        slot.lock()?;
        let origin = read_origin(&slot)?;
        let (destination, name) = self.parent(&origin.path)?;
        let name = checked_leaf(&name)?;
        let destination = independent_directory(&destination)?;
        destination.lock()?;
        let entry = ordinary_entry(&descriptor(&slot).join("entry"))?;
        if entry.is_file() {
            let private = self
                .recovery_directory()?
                .ok_or_else(|| invalid("Missing private recovery storage."))?;
            let journal = descriptor(&private).join(self.journal_name(&destination, name)?);
            if read_pending(&journal)?.is_some() {
                return Err(invalid("The original path has a recovery draft."));
            }
        }
        rename_exclusive(&slot, Path::new("entry"), &destination, name)
            .map_err(trash_move_error)?;
        let destination_warning = entry_sync_warning(&destination);
        let slot_warning = entry_sync_warning(&slot);
        let warning = destination_warning.or(slot_warning);
        if warning.is_none() {
            // Preserve the origin record until the destination is synced.
            let _ = fs::remove_file(descriptor(&slot).join("origin.json"));
            let _ = fs::remove_dir(descriptor(&trash).join(id));
            let _ = trash.sync_all();
        }
        Ok(warning)
    }
}

fn created_changed() -> io::Error {
    invalid("The created file or its folder changed. Offish kept it in the workspace.")
}

fn read_origin(directory: &File) -> io::Result<Origin> {
    let file = open(&descriptor(directory).join("origin.json"), false)?;
    serde_json::from_reader(file).map_err(io::Error::from)
}

fn trash_move_error(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::EXDEV) {
        return io::Error::new(
            error.kind(),
            "Trash requires the workspace and recovery folder to share a filesystem that supports renaming between them.",
        );
    }
    error
}
