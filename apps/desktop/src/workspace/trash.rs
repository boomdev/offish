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
    fn trash_directories(&self) -> io::Result<(File, File)> {
        let private = self
            .recovery_directory()?
            .ok_or_else(|| invalid("Private recovery storage is required for Trash."))?;
        let (device, inode) = identity(&platform::stat(&self.root)?);
        let name = format!("trash-{device}-{inode}");
        let path = descriptor(&private).join(name);
        match platform::create_private_dir(&path, false) {
            Ok(()) => platform::sync_dir(&private)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        Ok((open(&path, true)?, private))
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
        let _source_lock = platform::lock(&source)?;
        let target = descriptor(&source).join(name);
        let metadata = ordinary_entry(&target)?;
        if let Some((parent, _)) = created {
            let expected_parent =
                Path::new(&self.name).join(Path::new(path).parent().unwrap_or(Path::new("")));
            if identity(&platform::stat(&source)?) != parent
                || !metadata.is_file()
                || platform::real_path(&source)? != expected_parent
            {
                return Err(created_changed());
            }
        }
        let (trash, private) = self.trash_directories()?;
        let stage = stage_directory(&trash)?;
        let slot_path = stage.0.clone();
        let slot = open(&slot_path, true)?;
        let _slot_lock = platform::lock(&slot)?;
        let mut origin = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(descriptor(&slot).join("origin.json"))?;
        serde_json::to_writer(&mut origin, &Origin { path: path.into() })?;
        origin.sync_all()?;
        // Publish the restore location before removing the workspace entry.
        platform::sync_dir(&slot)?;
        platform::sync_dir(&trash)?;
        if metadata.is_file() {
            self.clear_committed_journal(&source, name, &private)?;
        } else if permanent {
            self.check_folder_recovery(&open(&target, true)?, &private)?;
        }
        if let Some((_, expected)) = created {
            let (current, bytes) = snapshot(&target)?;
            if revision(&current, &bytes) != expected {
                return Err(created_changed());
            }
        }
        rename_noreplace(&source, name, &slot, Path::new("entry")).map_err(trash_move_error)?;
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
                self.remove_trashed_folder(&entry, &private)
            } else {
                fs::remove_file(&entry)
            };
            if let Err(error) = result {
                return Ok(Some(format!(
                    "Could not finish deleting. Any remaining contents are in Trash: {error}"
                )));
            }
            if let Err(error) = platform::sync_dir(&slot) {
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

    fn remove_trashed_folder(&self, payload: &Path, recovery: &File) -> io::Result<()> {
        // A save can start between the original check and the move. Once
        // moved, new saves reject the old path after locking the directory.
        // Check for in-flight saves and their journals before removing anything.
        self.check_folder_recovery(&open(payload, true)?, recovery)?;
        fs::remove_dir_all(payload)
    }

    fn check_folder_recovery(&self, directory: &File, recovery: &File) -> io::Result<()> {
        // The parent or Trash slot lock does not serialize saves inside the
        // folder. Never wait here while holding locks higher up the tree.
        let _lock = platform::try_lock(directory)?;
        for entry in fs::read_dir(descriptor(directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.check_folder_recovery(&open(&entry.path(), true)?, recovery)?;
            } else if kind.is_file() {
                self.clear_committed_journal(directory, Path::new(&entry.file_name()), recovery)?;
            }
        }
        Ok(())
    }

    pub fn list_trash(&self) -> io::Result<Vec<TrashEntry>> {
        let (trash, _) = self.trash_directories()?;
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
            if !platform::lstat_path(&descriptor(&slot).join("entry"))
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
        let (trash, private) = self.trash_directories()?;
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
            let _slot_lock = platform::lock(&slot)?;
            let payload = descriptor(&slot).join("entry");
            let metadata = match platform::lstat_path(&payload) {
                Ok(metadata) => metadata,
                // The slot can be staging a move, or a restore may have won the lock.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if metadata.is_file() {
                fs::remove_file(&payload)?;
            } else if metadata.is_dir() {
                if let Err(error) = self.remove_trashed_folder(&payload, &private) {
                    let folder = read_origin(&slot)
                        .map_or_else(|_| "this folder".into(), |origin| origin.path);
                    return Err(io::Error::other(format!(
                        "Could not finish deleting {folder}. Restore remaining files from Trash to check for interrupted saves. {error}"
                    )));
                }
            } else {
                return Err(invalid(
                    "Only ordinary files and folders can be emptied from Trash.",
                ));
            }
            // Until the payload is gone, its origin remains available for restore.
            platform::sync_dir(&slot)?;
            if let Err(error) = fs::remove_file(descriptor(&slot).join("origin.json"))
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
            fs::remove_dir(entry.path())?;
            platform::sync_dir(&trash)?;
        }
        Ok(())
    }

    pub fn restore_entry(&self, id: &str) -> io::Result<Option<String>> {
        if !id.starts_with(".offish-save-") || id.contains(['/', std::path::MAIN_SEPARATOR]) {
            return Err(invalid("Invalid Trash entry."));
        }
        let (trash, private) = self.trash_directories()?;
        let slot = open(&descriptor(&trash).join(id), true)?;
        let _slot_lock = platform::lock(&slot)?;
        let origin = read_origin(&slot)?;
        let (destination, name) = self.parent(&origin.path)?;
        let name = checked_leaf(&name)?;
        let destination = independent_directory(&destination)?;
        let _destination_lock = platform::lock(&destination)?;
        let entry = ordinary_entry(&descriptor(&slot).join("entry"))?;
        if entry.is_file() {
            let journal = descriptor(&private).join(self.journal_name(&destination, name)?);
            if read_pending(&journal)?.is_some() {
                return Err(invalid("The original path has a recovery draft."));
            }
        }
        rename_noreplace(&slot, Path::new("entry"), &destination, name)
            .map_err(trash_move_error)?;
        let destination_warning = entry_sync_warning(&destination);
        let slot_warning = entry_sync_warning(&slot);
        let warning = destination_warning.or(slot_warning);
        if warning.is_none() {
            // Preserve the origin record until the destination is synced.
            let _ = fs::remove_file(descriptor(&slot).join("origin.json"));
            let _ = fs::remove_dir(descriptor(&trash).join(id));
            let _ = platform::sync_dir(&trash);
        }
        Ok(warning)
    }
}

fn created_changed() -> io::Error {
    invalid("The created file or its folder changed. Offish kept it in the workspace.")
}

fn read_origin(directory: &File) -> io::Result<Origin> {
    read_private_record(&descriptor(directory).join("origin.json"), 1024 * 1024)?
        .ok_or_else(|| invalid("The Trash entry has no restore location."))
}

fn trash_move_error(error: io::Error) -> io::Error {
    if platform::crosses_devices(&error) {
        return io::Error::new(
            error.kind(),
            "Trash requires the workspace and recovery folder to share a filesystem that supports renaming between them.",
        );
    }
    error
}
