//! Private write-ahead journal for a dependent group of Markdown changes.

use super::*;
use crate::workspaces::ActiveWorkspace;

pub(crate) const MAX_FILES: usize = 4;
pub(crate) const MAX_TEXT: usize = 64 * 1024;
const MAX_JOURNAL: u64 = 4 * 1024 * 1024;
const VERSION: u8 = 2;

#[derive(Clone, Serialize)]
pub struct Group {
    pub id: String,
    pub files: Vec<Change>,
}

#[derive(Clone, Serialize)]
pub struct Change {
    pub path: String,
    pub before: Option<String>,
    pub after: String,
    #[serde(skip)]
    pub(crate) base: Option<String>,
    #[serde(skip)]
    pub(crate) parent: Option<(u64, u64)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    id: String,
    #[serde(default)]
    chat: u32,
    complete: bool,
    undo: bool,
    files: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    parent: (u64, u64),
    before: Option<String>,
    // Version 1 recorded identity and content only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before_change: Option<(i64, i64)>,
    after: Option<String>,
    previous_text: Option<String>,
    stage: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct Status {
    pub id: String,
    pub paths: Vec<String>,
    pub created_paths: Vec<String>,
    pub can_undo: bool,
    pub conflict: Option<String>,
}

pub struct Store {
    directory: File,
    target: PathBuf,
    _lock: platform::Lock,
}

impl Store {
    pub fn open(recovery: &Path, workspace: &ActiveWorkspace) -> io::Result<Self> {
        let path = recovery.join("changesets");
        let path = private_storage::resolved_location(&path).ok_or_else(store_error)?;
        for (_, root) in workspace.available_roots() {
            let root = platform::real_path(&root.root)?;
            if path.starts_with(&root) || root.starts_with(&path) {
                return Err(invalid(
                    "Changeset recovery storage must be outside workspace folders.",
                ));
            }
        }
        platform::create_private_dir(&path, true)?;
        let directory = open(&path, true)?;
        if !platform::private(&directory)? {
            return Err(store_error());
        }
        let lock = platform::lock(&directory)?;
        let target = descriptor(&directory).join(format!("{}.json", workspace.record.id));
        Ok(Self {
            directory,
            target,
            _lock: lock,
        })
    }

    fn load(&self) -> io::Result<Option<Journal>> {
        let Some(journal) = read_private_record::<Journal>(&self.target, MAX_JOURNAL)? else {
            return Ok(None);
        };
        journal.validate()?;
        Ok(Some(journal))
    }

    fn persist(&self, journal: &Journal) -> io::Result<()> {
        self.write_journal(&self.target, journal, || {})
    }

    fn write_journal(
        &self,
        target: &Path,
        journal: &Journal,
        published: impl FnOnce(),
    ) -> io::Result<()> {
        let bytes = serde_json::to_vec(journal)?;
        if bytes.len() as u64 > MAX_JOURNAL {
            return Err(store_error());
        }
        let (mut file, stage) = stage_file(&self.directory)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        stage.replace(target)?;
        published();
        platform::sync_dir(&self.directory)
    }

    pub fn accept(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        group: &Group,
        chat: u32,
    ) -> io::Result<Status> {
        self.accept_with_hook(workspace, private, group, chat, |_| Ok(()))
    }

    pub(crate) fn committed_chat(&self, id: &str) -> io::Result<Option<u32>> {
        let Some(journal) = self.load()? else {
            return Ok(None);
        };
        if journal.id == id && journal.complete && !journal.undo && journal.chat != 0 {
            return Ok(Some(journal.chat));
        }
        Ok(None)
    }

    fn accept_with_hook(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        group: &Group,
        chat: u32,
        hook: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<Status> {
        if !(2..=MAX_FILES).contains(&group.files.len()) || group.id.is_empty() {
            return Err(invalid("A changeset needs two to four reviewed files."));
        }
        if let Some(journal) = self.load()? {
            if journal.id == group.id && journal.complete && !journal.undo {
                return Ok(journal.status(None));
            }
            if !journal.complete {
                return Err(invalid(
                    "Resolve the interrupted changeset before accepting another.",
                ));
            }
        }
        let paths = group.files.iter().map(|change| change.path.as_str());
        let targets = Targets::lock(workspace, private, paths)?;
        for (target, change) in targets.files.iter().zip(&group.files) {
            if change.parent.is_some_and(|parent| parent != target.parent) {
                return Err(changed(&change.path));
            }
        }
        let operations = group.files.iter().map(|change| Operation {
            path: &change.path,
            base: change.base.as_deref(),
            output: Some(&change.after),
        });
        let mut journal = self.prepare(group.id.clone(), &targets, operations, false)?;
        journal.chat = chat;
        self.apply(workspace, private, journal, &targets, hook)
    }

    pub fn recover(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
    ) -> io::Result<Option<Status>> {
        let Some(journal) = self.load()? else {
            return Ok(None);
        };
        if journal.complete {
            return Ok((!journal.undo).then(|| journal.status(None)));
        }
        let paths = journal.files.iter().map(|entry| entry.path.as_str());
        let targets = match Targets::lock(workspace, private, paths) {
            Ok(targets) => targets,
            Err(error) => return Ok(Some(journal.status(Some(error.to_string())))),
        };
        let status = journal.status(None);
        match self.apply(workspace, private, journal, &targets, |_| Ok(())) {
            Ok(result) => Ok((result.can_undo).then_some(result)),
            Err(error) => Ok(Some(Status {
                conflict: Some(error.to_string()),
                ..status
            })),
        }
    }

    pub fn status(&self) -> io::Result<Option<Status>> {
        Ok(self.load()?.and_then(|journal| {
            if journal.complete && journal.undo {
                None
            } else {
                let interruption = (!journal.complete).then(|| {
                    "This changeset was interrupted. Retry recovery to check the files.".into()
                });
                Some(journal.status(interruption))
            }
        }))
    }

    pub fn keep_current(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        id: &str,
    ) -> io::Result<()> {
        let mut journal = self
            .load()?
            .filter(|entry| !entry.complete && entry.id == id)
            .ok_or_else(|| invalid("This interrupted changeset is no longer available."))?;
        let archive =
            descriptor(&self.directory).join(format!("{}.interrupted.json", workspace.record.id));
        self.write_journal(&archive, &journal, || {})?;
        journal.complete = true;
        journal.undo = true;
        self.persist(&journal)?;
        for entry in &journal.files {
            let Some(name) = &entry.stage else { continue };
            if let Ok(target) = Target::open(workspace, private, &entry.path)
                && target.parent == entry.parent
                && valid_stage_name(name)
            {
                let _lock = platform::lock(&target.directory)?;
                let stage = descriptor(&target.directory).join(name);
                if let Ok((metadata, bytes)) = snapshot(&stage)
                    && metadata.nlink() == 1
                    && Some(revision(&metadata, &bytes)) == entry.after
                {
                    fs::remove_file(stage)?;
                    platform::sync_dir(&target.directory)?;
                }
            }
        }
        Ok(())
    }

    pub fn undo(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        id: &str,
    ) -> io::Result<()> {
        let journal = self
            .load()?
            .filter(|entry| entry.complete && !entry.undo && entry.id == id)
            .ok_or_else(|| invalid("This changeset can no longer be undone."))?;
        let targets = Targets::lock(
            workspace,
            private,
            journal.files.iter().map(|entry| entry.path.as_str()),
        )?;
        let operations = journal.files.iter().map(|entry| Operation {
            path: &entry.path,
            base: entry.after.as_deref(),
            output: entry.previous_text.as_deref(),
        });
        let reverse = self.prepare(journal.id.clone(), &targets, operations, true)?;
        self.apply(workspace, private, reverse, &targets, |_| Ok(()))
            .map(|_| ())
    }

    fn prepare<'a>(
        &self,
        id: String,
        targets: &Targets,
        operations: impl Iterator<Item = Operation<'a>>,
        undo: bool,
    ) -> io::Result<Journal> {
        let mut files = Vec::new();
        let mut staged = Vec::new();
        for (target, operation) in targets.files.iter().zip(operations) {
            let current = target.snapshot()?;
            target.require_revision(&current, operation.base, operation.path)?;
            let previous_text = current
                .as_ref()
                .map(|(_, bytes)| std::str::from_utf8(bytes))
                .transpose()
                .map_err(|_| invalid("A changeset requires UTF-8 Markdown."))?;
            if previous_text.is_some_and(|text| !valid_text(text))
                || operation.output.is_some_and(|text| !valid_text(text))
            {
                return Err(invalid(
                    "Each changeset file must contain at most 64 KiB of UTF-8 Markdown.",
                ));
            }
            if operation.output == previous_text {
                return Err(invalid("Every file in a changeset needs a change."));
            }
            if current.is_none() {
                target
                    .root
                    .vacant_markdown(&target.directory, &target.name)?;
            } else if let Some(base) = operation.base
                && let Some(private) = target.root.recovery_directory()?
            {
                let name = PathBuf::from(&target.name);
                let journal = target.root.journal_name(&target.directory, &name)?;
                if read_pending(&descriptor(&private).join(journal))?.is_some() {
                    return Err(invalid(
                        "Resolve the interrupted save before accepting this changeset.",
                    ));
                }
                let locked = LockedTarget {
                    directory: target.directory.try_clone()?,
                    name,
                    _lock: None,
                };
                target.root.check_review_pending(&locked, &private, base)?;
            }
            let (after, stage) = if let Some(text) = operation.output {
                let (mut file, stage) = stage_file(&target.directory)?;
                file.write_all(text.as_bytes())?;
                if let Some((metadata, _)) = &current {
                    platform::check_replaceable(metadata)?;
                    let source = open(&target.path(), false)?;
                    let live = platform::stat(&source)?;
                    if identity(&live) != identity(metadata)
                        || change_time(&live) != change_time(metadata)
                    {
                        return Err(changed(operation.path));
                    }
                    preserve_metadata(&source, &file, metadata)?;
                }
                file.sync_all()?;
                platform::sync_dir(&target.directory)?;
                let after = revision(&platform::stat(&file)?, text.as_bytes());
                let stage_name = stage
                    .0
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .ok_or_else(store_error)?
                    .into();
                staged.push(stage);
                (Some(after), Some(stage_name))
            } else {
                (None, None)
            };
            files.push(Entry {
                path: operation.path.into(),
                parent: target.parent,
                before: operation.base.map(str::to_owned),
                before_change: current.as_ref().map(|(stat, _)| change_time(stat)),
                after,
                previous_text: previous_text.map(str::to_owned),
                stage,
            });
        }
        let journal = Journal {
            version: VERSION,
            id,
            chat: 0,
            complete: false,
            undo,
            files,
        };
        self.write_journal(&self.target, &journal, || {
            // Once the journal is visible, retain its stages even if the
            // directory sync fails. Recovery can now inspect them.
            for stage in &mut staged {
                stage.0.take();
            }
        })?;
        Ok(journal)
    }

    fn apply(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        mut journal: Journal,
        targets: &Targets,
        mut hook: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<Status> {
        let entries = targets.files.iter().zip(&journal.files);
        for (target, entry) in entries.clone() {
            target.check(workspace, private, entry)?;
        }
        for (index, (target, entry)) in entries.enumerate() {
            if target.check(workspace, private, entry)? {
                target.publish(entry)?;
            }
            // A previous attempt may have stopped between rename and sync.
            // A matching postimage alone cannot establish durability.
            hook(index)?;
            platform::sync_dir(&target.directory)?;
        }
        journal.complete = true;
        self.persist(&journal)?;
        Ok(journal.status(None))
    }
}

impl Journal {
    fn validate(&self) -> io::Result<()> {
        if !matches!(self.version, 1 | VERSION)
            || self.id.is_empty()
            || !(2..=MAX_FILES).contains(&self.files.len())
        {
            return Err(store_error());
        }
        for entry in &self.files {
            // Missing preimages must never turn a replacement into a deletion on undo.
            if entry.before.is_some() != entry.previous_text.is_some()
                || (self.version == VERSION
                    && entry.before.is_some() != entry.before_change.is_some())
                || entry.after.is_some() != entry.stage.is_some()
                || entry
                    .stage
                    .as_deref()
                    .is_some_and(|name| !valid_stage_name(name))
                || (entry.after.is_none() && (!self.undo || entry.before.is_none()))
            {
                return Err(store_error());
            }
            if let (Some(before), Some(text)) = (&entry.before, &entry.previous_text)
                && (!valid_text(text) || !matches_preimage(before, text.as_bytes()))
            {
                return Err(store_error());
            }
        }
        Ok(())
    }

    fn status(&self, conflict: Option<String>) -> Status {
        Status {
            id: self.id.clone(),
            paths: self.files.iter().map(|entry| entry.path.clone()).collect(),
            created_paths: self
                .files
                .iter()
                .filter(|entry| entry.before.is_none())
                .map(|entry| entry.path.clone())
                .collect(),
            can_undo: self.complete && !self.undo,
            conflict,
        }
    }
}

struct Operation<'a> {
    path: &'a str,
    base: Option<&'a str>,
    output: Option<&'a str>,
}

struct Target<'a> {
    root: &'a Workspace,
    directory: File,
    name: String,
    parent: (u64, u64),
}

impl<'a> Target<'a> {
    fn open(workspace: &'a ActiveWorkspace, private: &[PathBuf], path: &str) -> io::Result<Self> {
        let (_, root, relative) = workspace.route(path)?;
        let (directory, name) =
            context::ContextReader::new(private).creation_parent(root, relative)?;
        let directory = independent_directory(&directory)?;
        let parent = identity(&platform::stat(&directory)?);
        Ok(Self {
            root,
            directory,
            name,
            parent,
        })
    }

    fn path(&self) -> PathBuf {
        descriptor(&self.directory).join(&self.name)
    }

    fn publish(&self, entry: &Entry) -> io::Result<()> {
        match &entry.stage {
            Some(stage) if entry.before.is_some() => {
                fs::rename(descriptor(&self.directory).join(stage), self.path())
            }
            Some(stage) => rename_noreplace(
                &self.directory,
                stage,
                &self.directory,
                Path::new(&self.name),
            ),
            None => fs::remove_file(self.path()),
        }
    }

    fn snapshot(&self) -> io::Result<Option<(Stat, Vec<u8>)>> {
        match snapshot(&self.path()) {
            Ok(current) if current.0.nlink() == 1 => Ok(Some(current)),
            Ok(_) => Err(invalid(
                "A changeset cannot replace a file with multiple hard links.",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn require_revision(
        &self,
        current: &Option<(Stat, Vec<u8>)>,
        expected: Option<&str>,
        path: &str,
    ) -> io::Result<()> {
        let revision = current
            .as_ref()
            .map(|(metadata, bytes)| revision(metadata, bytes));
        if revision.as_deref() == expected {
            Ok(())
        } else {
            Err(changed(path))
        }
    }

    fn check(
        &self,
        workspace: &ActiveWorkspace,
        private: &[PathBuf],
        entry: &Entry,
    ) -> io::Result<bool> {
        let live = Target::open(workspace, private, &entry.path)?;
        if self.parent != entry.parent || live.parent != entry.parent || self.name != live.name {
            return Err(changed(&entry.path));
        }
        let current = self.snapshot()?;
        if self
            .require_revision(&current, entry.after.as_deref(), &entry.path)
            .is_ok()
        {
            return Ok(false);
        }
        self.require_revision(&current, entry.before.as_deref(), &entry.path)?;
        if let (Some(expected), Some((stat, _))) = (entry.before_change, &current)
            && expected != change_time(stat)
        {
            return Err(changed(&entry.path));
        }
        if let Some(stage) = &entry.stage {
            if !valid_stage_name(stage) {
                return Err(store_error());
            }
            let (metadata, bytes) = snapshot(&descriptor(&self.directory).join(stage))?;
            if metadata.nlink() != 1 || Some(revision(&metadata, &bytes)) != entry.after {
                return Err(changed(&entry.path));
            }
        } else if entry.after.is_some() {
            return Err(store_error());
        }
        Ok(true)
    }
}

struct Targets<'a> {
    files: Vec<Target<'a>>,
    _locks: Vec<platform::Lock>,
}

impl<'a> Targets<'a> {
    fn lock<'paths>(
        workspace: &'a ActiveWorkspace,
        private: &[PathBuf],
        paths: impl Iterator<Item = &'paths str>,
    ) -> io::Result<Self> {
        let mut files = Vec::new();
        let mut names = BTreeSet::new();
        for path in paths {
            let target = Target::open(workspace, private, path)?;
            #[cfg(windows)]
            let name = target.name.to_lowercase();
            #[cfg(not(windows))]
            let name = target.name.clone();
            if !names.insert((target.parent, name)) {
                return Err(invalid("A changeset cannot target the same file twice."));
            }
            files.push(target);
        }
        let mut directories = BTreeMap::new();
        for file in &files {
            directories.entry(file.parent).or_insert(&file.directory);
        }
        let locks = directories
            .into_values()
            .map(platform::lock)
            .collect::<io::Result<_>>()?;
        Ok(Self {
            files,
            _locks: locks,
        })
    }
}

fn valid_stage_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        path.as_os_str() == name && name.as_encoded_bytes().starts_with(b".offish-save-")
    })
}

fn valid_text(text: &str) -> bool {
    text.len() <= MAX_TEXT && !text.contains('\0')
}

fn changed(path: &str) -> io::Error {
    io::Error::other(format!("{path} changed. Offish kept the current file."))
}

fn store_error() -> io::Error {
    io::Error::other("Changeset recovery storage is unavailable or invalid.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::SavedWorkspace;

    const FIRST: &str = "root-0/first.md";
    const SECOND: &str = "root-1/new.md";

    struct Fixture {
        location: PathBuf,
        workspace: ActiveWorkspace,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let temp = std::env::temp_dir();
            let location = (0..)
                .find_map(|index| {
                    let path = temp.join(format!(
                        "offish-group-{}-{name}-{index}",
                        std::process::id()
                    ));
                    match fs::create_dir(&path) {
                        Ok(()) => Some(path),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                        Err(error) => panic!("could not create changeset fixture: {error}"),
                    }
                })
                .unwrap();
            fs::create_dir_all(location.join("first")).unwrap();
            fs::create_dir_all(location.join("second")).unwrap();
            fs::write(location.join("first/first.md"), "# Original\n").unwrap();
            Self::open(crate::platform::canonicalize(&location).unwrap())
        }

        fn open(location: PathBuf) -> Self {
            let workspace = ActiveWorkspace::open(
                SavedWorkspace {
                    id: 1,
                    roots: vec![location.join("first"), location.join("second")],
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

        fn store(&self) -> Store {
            Store::open(&self.location.join("recovery"), &self.workspace).unwrap()
        }

        fn group(&self) -> Group {
            let (_, root, path) = self.workspace.route(FIRST).unwrap();
            let original = root.read(path).unwrap();
            Group {
                id: "changeset-1".into(),
                files: vec![
                    Change {
                        path: FIRST.into(),
                        before: original.text,
                        after: "# Updated\n".into(),
                        base: Some(original.revision),
                        parent: None,
                    },
                    Change {
                        path: SECOND.into(),
                        before: None,
                        after: "# Created\n".into(),
                        base: None,
                        parent: Some(Target::open(&self.workspace, &[], SECOND).unwrap().parent),
                    },
                ],
            }
        }
    }

    #[test]
    fn stale_target_prevents_the_entire_group_and_undo_checks_every_revision() {
        let fixture = Fixture::new("stale");
        let first = fixture.location.join("first/first.md");
        let second = fixture.location.join("second/new.md");
        let group = fixture.group();
        let store = fixture.store();
        fs::write(&second, "Other writer").unwrap();
        assert!(store.accept(&fixture.workspace, &[], &group, 1).is_err());
        assert_eq!(fs::read_to_string(&first).unwrap(), "# Original\n");
        assert_eq!(fs::read_to_string(&second).unwrap(), "Other writer");
        fs::remove_file(&second).unwrap();
        assert!(
            store
                .accept(&fixture.workspace, &[], &group, 1)
                .unwrap()
                .can_undo
        );
        assert_eq!(fs::read_to_string(&first).unwrap(), "# Updated\n");
        assert_eq!(fs::read_to_string(&second).unwrap(), "# Created\n");
        fs::write(&first, "Updated externally").unwrap();
        assert!(store.undo(&fixture.workspace, &[], &group.id).is_err());
        assert_eq!(fs::read_to_string(&first).unwrap(), "Updated externally");
        assert_eq!(fs::read_to_string(&second).unwrap(), "# Created\n");
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[test]
    fn crash_after_first_publication_recovers_across_roots_and_can_undo() {
        let fixture = Fixture::new("exit");
        crash_child(&fixture);
        let first = fixture.location.join("first/first.md");
        let second = fixture.location.join("second/new.md");
        assert_eq!(fs::read_to_string(&first).unwrap(), "# Updated\n");
        assert!(!second.exists());
        let store = fixture.store();
        let status = store.recover(&fixture.workspace, &[]).unwrap().unwrap();
        assert!(status.can_undo);
        assert_eq!(fs::read_to_string(&second).unwrap(), "# Created\n");
        store.undo(&fixture.workspace, &[], &status.id).unwrap();
        assert_eq!(fs::read_to_string(first).unwrap(), "# Original\n");
        assert!(!second.exists());
        assert!(store.recover(&fixture.workspace, &[]).unwrap().is_none());
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[test]
    fn interrupted_version_one_group_can_finish_after_upgrade() {
        let fixture = Fixture::new("legacy");
        crash_child(&fixture);
        let store = fixture.store();
        let mut journal = store.load().unwrap().unwrap();
        journal.version = 1;
        journal.files[0].before_change = None;
        store.persist(&journal).unwrap();
        let status = store.recover(&fixture.workspace, &[]).unwrap().unwrap();
        assert!(status.can_undo);
        assert_eq!(
            fs::read_to_string(fixture.location.join("second/new.md")).unwrap(),
            "# Created\n"
        );
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[test]
    fn retry_must_sync_the_first_directory_even_when_the_rename_already_succeeded() {
        let fixture = Fixture::new("resync");
        crash_child(&fixture);
        let store = fixture.store();
        let journal = store.load().unwrap().unwrap();
        {
            let targets =
                Targets::lock(&fixture.workspace, &[], [FIRST, SECOND].into_iter()).unwrap();
            let result = store.apply(&fixture.workspace, &[], journal, &targets, |index| {
                assert_eq!(index, 0);
                Err(io::Error::other("sync unavailable"))
            });
            assert!(result.is_err());
        }
        assert!(!store.load().unwrap().unwrap().complete);
        assert!(!fixture.location.join("second/new.md").exists());
        assert!(
            store
                .recover(&fixture.workspace, &[])
                .unwrap()
                .unwrap()
                .can_undo
        );
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[test]
    fn undo_verifies_preimages_and_reads_legacy_journals() {
        let fixture = Fixture::new("preimages");
        let store = fixture.store();
        let group = fixture.group();
        store.accept(&fixture.workspace, &[], &group, 1).unwrap();
        let mut journal = store.load().unwrap().unwrap();
        let original = journal.files[0].previous_text.take();
        for bad in [None, Some("Someone else's text".to_owned())] {
            journal.files[0].previous_text = bad;
            store.persist(&journal).unwrap();
            assert!(store.undo(&fixture.workspace, &[], &group.id).is_err());
            assert_eq!(
                fs::read_to_string(fixture.location.join("first/first.md")).unwrap(),
                "# Updated\n"
            );
            assert!(fixture.location.join("second/new.md").exists());
        }
        journal.files[0].previous_text = original;
        journal.files[0].before_change = None;
        assert!(journal.validate().is_err());
        journal.version = 1;
        store.persist(&journal).unwrap();
        store.undo(&fixture.workspace, &[], &group.id).unwrap();
        assert_eq!(
            fs::read_to_string(fixture.location.join("first/first.md")).unwrap(),
            "# Original\n"
        );
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn recovery_preserves_permissions_changed_after_staging() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = Fixture::new("mode");
        let second = fixture.location.join("second/new.md");
        fs::write(&second, "original").unwrap();
        fs::set_permissions(&second, fs::Permissions::from_mode(0o644)).unwrap();
        let mut group = fixture.group();
        let (_, root, path) = fixture.workspace.route(SECOND).unwrap();
        let original = root.read(path).unwrap();
        group.files[1].base = Some(original.revision);
        group.files[1].before = original.text;
        let store = fixture.store();
        assert!(
            store
                .accept_with_hook(&fixture.workspace, &[], &group, 1, |_| {
                    Err(io::Error::other("interrupted"))
                })
                .is_err()
        );
        // Wait for the next filesystem timestamp tick before the metadata-only edit.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::set_permissions(&second, fs::Permissions::from_mode(0o600)).unwrap();
        let result = store.recover(&fixture.workspace, &[]).unwrap().unwrap();
        assert!(result.conflict.is_some());
        assert_eq!(fs::read_to_string(&second).unwrap(), "original");
        assert_eq!(fs::metadata(&second).unwrap().mode() & 0o777, 0o600);
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    #[test]
    fn crash_recovery_preserves_conflicting_external_files() {
        let fixture = Fixture::new("conflict");
        crash_child(&fixture);
        let first = fixture.location.join("first/first.md");
        let second = fixture.location.join("second/new.md");
        fs::write(&second, "Another writer").unwrap();
        let store = fixture.store();
        let status = store.recover(&fixture.workspace, &[]).unwrap().unwrap();
        assert!(!status.can_undo);
        assert!(status.conflict.is_some());
        assert_eq!(fs::read_to_string(first).unwrap(), "# Updated\n");
        assert_eq!(fs::read_to_string(second).unwrap(), "Another writer");
        drop(store);
        fs::remove_dir_all(fixture.location).unwrap();
    }

    fn crash_child(fixture: &Fixture) {
        let exit = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workspace::review::changesets::tests::crash_fixture",
            ])
            .env("OFFISH_CHANGESET_CRASH_FIXTURE", &fixture.location)
            .output()
            .unwrap();
        assert_eq!(
            exit.status.code(),
            Some(73),
            "{}",
            String::from_utf8_lossy(&exit.stdout)
        );
    }

    #[test]
    fn crash_fixture() {
        let Some(location) = std::env::var_os("OFFISH_CHANGESET_CRASH_FIXTURE") else {
            return;
        };
        let fixture = Fixture::open(location.into());
        fixture
            .store()
            .accept_with_hook(&fixture.workspace, &[], &fixture.group(), 1, |index| {
                assert_eq!(index, 0);
                std::process::exit(73);
            })
            .unwrap();
    }
}
