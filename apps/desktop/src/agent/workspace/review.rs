//! Host-only review. Consume the settled diff as a unit, retain preimages
//! privately and recheck all authorized inputs at each decision.
use super::{Mode, ResultSet};
#[cfg(test)]
use crate::workspace::review::Acceptance;
use crate::{
    agent::{creation, trim_edit},
    markdown::{PROFILE_VERSION, SourceEdit, SourceEdits},
    workspace::research::{Grant, projection::Manifest},
    workspace::review::{Hunk, Proposal, changesets},
    workspaces::ActiveWorkspace,
};
#[cfg(test)]
use std::{fs, path::Path};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

pub(in crate::agent) enum Preview {
    Create(creation::Pending),
    Edit(String, Proposal),
    Group(changesets::Group),
}

#[cfg(test)]
pub(in crate::agent) struct Pending<'a> {
    grant: &'a Grant,
    manifest: Manifest,
    workspace: &'a ActiveWorkspace,
    private: &'a [PathBuf],
    preview: Preview,
}

fn invalid() -> io::Error {
    io::Error::other(
        "This change cannot be reviewed safely. Offish discarded the complete private edit.",
    )
}

pub(in crate::agent) struct ReviewGuard {
    grant: Arc<Mutex<Grant>>,
    baseline: crate::workspace::research::projection::Baseline,
    target: Option<(String, Vec<u8>)>,
}

impl ReviewGuard {
    pub(in crate::agent) fn verify(
        &self,
        workspace: &ActiveWorkspace,
        proposal: Option<(&str, &Proposal)>,
    ) -> io::Result<()> {
        match (&self.target, proposal) {
            (Some((path, bytes)), Some((selected, p)))
                if path == selected && serde_json::to_vec(p)? == *bytes => {}
            (None, None) => {}
            _ => return Err(invalid()),
        }
        let grant = self.grant.lock().map_err(|_| invalid())?;
        grant.revalidate(workspace)?;
        let current = grant.snapshot(
            &AtomicBool::new(false),
            Instant::now() + crate::agent::WORKSPACE_TIMEOUT,
        )?;
        if current.into_baseline() != self.baseline {
            return Err(io::Error::other(
                "A workspace input changed. Reject this proposal and request an updated one.",
            ));
        }
        Ok(())
    }
}

pub(in crate::agent) fn stage(
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    turn: &mut crate::agent::Running,
    result: ResultSet,
) -> io::Result<Option<(Preview, ReviewGuard)>> {
    let shared = turn.research.as_ref().ok_or_else(invalid)?.clone();
    let mut grant = shared.lock().map_err(|_| invalid())?;
    let ResultSet {
        manifest,
        changes,
        citations,
        answer,
    } = result;
    grant.revalidate(workspace)?;
    manifest.verify(
        &grant,
        &AtomicBool::new(false),
        Instant::now() + crate::agent::WORKSPACE_TIMEOUT,
    )?;
    grant.sources = citations;
    turn.message.answer = answer;
    if changes.is_empty() {
        return Ok(None);
    }
    if turn.mode != Mode::Edit {
        return Err(invalid());
    }
    let id = turn.message.id.clone();
    let preview = preview(
        workspace,
        private,
        &grant,
        &manifest,
        changes,
        &id,
        turn.selection.as_ref(),
    )?;
    let target = match &preview {
        Preview::Edit(path, p) => Some((path.clone(), serde_json::to_vec(p)?)),
        _ => None,
    };
    drop(grant);
    Ok(Some((
        preview,
        ReviewGuard {
            grant: shared,
            baseline: manifest.into_baseline(),
            target,
        },
    )))
}

// Anchor both sides before trimming. In repeated text the same deletion can
// otherwise slide past the end of the selected passage.
fn selected_edit(
    before: &str,
    after: &str,
    selection: Option<&crate::agent::Captured>,
) -> io::Result<SourceEdit> {
    let (from, to) = selection.map_or((0, before.len()), |s| (s.from, s.to));
    let expected = before.get(from..to).ok_or_else(invalid)?;
    let replacement = after.strip_prefix(&before[..from])
        .and_then(|s|s.strip_suffix(&before[to..]))
        .ok_or_else(||io::Error::other(
            "The provider changed text outside the selected passage. The private changes were discarded."
        ))?;
    Ok(trim_edit(SourceEdit {
        from,
        to,
        expected: expected.to_owned(),
        replacement: replacement.to_owned(),
    }))
}

#[test]
fn anchors_repeated_text_to_the_selected_passage() {
    let target = crate::agent::Captured {
        path: "root-0/test.md".into(),
        base: "saved".into(),
        from: 2,
        to: 3,
        text: "a".into(),
        whole: false,
        crlf: true,
    };
    let edit = selected_edit("éaaa\r\n", "éaa\r\n", Some(&target)).unwrap();
    assert_eq!((edit.from, edit.to), (2, 3));
    assert!(selected_edit("éaaa\r\n", "éaab\r\n", Some(&target)).is_err());
    assert!(selected_edit("éaaa\r\n", "eaaa\r\n", Some(&target)).is_err());
}

fn preview(
    workspace: &ActiveWorkspace,
    private: &[PathBuf],
    grant: &Grant,
    manifest: &Manifest,
    mut changes: std::collections::BTreeMap<String, String>,
    id: &str,
    selection: Option<&crate::agent::Captured>,
) -> io::Result<Preview> {
    if let Some(target) = selection
        && (changes.len() != 1
            || !changes.contains_key(&target.path)
            || manifest
                .files
                .get(&target.path)
                .is_none_or(|file| file.revision != target.base))
    {
        return Err(io::Error::other(
            "The provider changed a file outside the selected edit target. The private changes were discarded.",
        ));
    }
    let folder = creation::Folder::for_request(workspace, None).ok_or_else(invalid)?;
    let stage_creation = |path: String, text: String| {
        grant.check_routed_path(&path)?;
        creation::Pending::stage(
            workspace,
            private,
            &folder,
            id,
            creation::Candidate { path, text },
        )
    };
    let preview = match changes.len() {
        1 => {
            let (path, after) = changes.pop_first().unwrap();
            if let Some(before) = manifest.files.get(&path) {
                let (_, _, relative) = workspace.route(&path)?;
                let edit = selected_edit(&before.text, &after, selection)?;
                let batch = SourceEdits {
                    profile: PROFILE_VERSION,
                    edits: vec![edit.clone()],
                };
                if batch.apply(&before.text, 16 * 1024 * 1024)? != after {
                    return Err(invalid());
                }
                let proposal = Proposal {
                    operation_id: id.to_owned(),
                    path: relative.into(),
                    base_revision: before.revision.clone(),
                    profile: PROFILE_VERSION,
                    hunks: vec![Hunk {
                        id: "document".into(),
                        edit,
                    }],
                    source_reference: None,
                };
                Preview::Edit(path, proposal)
            } else {
                Preview::Create(stage_creation(path, after)?)
            }
        }
        2..=changesets::MAX_FILES => {
            let mut files = vec![];
            for (path, after) in changes {
                files.push(if let Some(before) = manifest.files.get(&path) {
                    if before.text.len() > changesets::MAX_TEXT
                        || after.len() > changesets::MAX_TEXT
                    {
                        return Err(invalid());
                    }
                    changesets::Change {
                        path,
                        before: Some(before.text.clone()),
                        after,
                        base: Some(before.revision.clone()),
                        parent: None,
                    }
                } else {
                    let new = stage_creation(path, after)?;
                    changesets::Change {
                        path: new.path,
                        before: None,
                        after: new.text,
                        base: None,
                        parent: Some(new.parent),
                    }
                });
            }
            Preview::Group(changesets::Group {
                id: id.to_owned(),
                files,
            })
        }
        _ => return Err(invalid()),
    };

    Ok(preview)
}

#[cfg(test)]
pub(in crate::agent) struct Fixture {
    pub(in crate::agent) root: PathBuf,
    pub(in crate::agent) workspace: ActiveWorkspace,
    pub(in crate::agent) grant: Grant,
}
#[cfg(test)]
impl Fixture {
    pub(in crate::agent) fn store(&self) -> crate::workspace::review::changesets::Store {
        crate::workspace::review::changesets::Store::open(
            &self.root.join("recovery"),
            &self.workspace,
        )
        .unwrap()
    }
    pub(in crate::agent) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "offish-workspace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::platform::create_private_dir(&root, false).unwrap();
        let roots = vec![root.join("primary"), root.join("other")];
        for path in &roots {
            fs::create_dir(path).unwrap();
        }
        fs::write(
            roots[0].join("contract.md"),
            format!(
                "# Contract\n{}\nNotice period is 41 days.\n",
                "ordinary paragraph.\n".repeat(53000)
            ),
        )
        .unwrap();
        fs::write(roots[1].join("contract.md"), "Imported terms.").unwrap();
        fs::write(roots[0].join(".hidden.md"), "hidden").unwrap();
        fs::write(roots[0].join(".offishignore"), "secret.md\n").unwrap();
        fs::write(roots[0].join("secret.md"), "ignored").unwrap();
        let workspace = ActiveWorkspace::open(
            crate::workspaces::SavedWorkspace {
                id: 1,
                roots,
                custom_name: None,
                retired_root_ids: Default::default(),
                open_documents: vec![],
                active_document: None,
            },
            &root.join("recovery"),
        );
        let grant = Grant::prepare(&workspace, &[], "workspace", None, true).unwrap();
        Self {
            root,
            workspace,
            grant,
        }
    }
}
#[cfg(test)]
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
impl<'a> Pending<'a> {
    pub(in crate::agent) fn stage(
        workspace: &'a ActiveWorkspace,
        private: &'a [PathBuf],
        grant: &'a Grant,
        manifest: Manifest,
        tree: &Path,
        stop: &AtomicBool,
    ) -> io::Result<Self> {
        let id = format!(
            "review-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let changes = manifest.changes(tree)?;
        let preview = preview(workspace, private, grant, &manifest, changes, &id, None)?;
        let pending = Self {
            grant,
            manifest,
            workspace,
            private,
            preview,
        };
        pending.verify(stop)?;
        Ok(pending)
    }
    fn verify(&self, stop: &AtomicBool) -> io::Result<()> {
        self.grant.revalidate(self.workspace)?;
        self.manifest.verify(
            self.grant,
            stop,
            Instant::now() + crate::agent::WORKSPACE_TIMEOUT,
        )?;
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::other("The workspace turn was cancelled."));
        }
        Ok(())
    }
    pub(in crate::agent) fn accept(
        self,
        stop: &AtomicBool,
        store: &changesets::Store,
        chat: u32,
    ) -> io::Result<Published> {
        self.verify(stop)?;
        match self.preview {
            Preview::Create(new) => {
                let (_, receipt) = new.accept(self.workspace, self.private)?;
                Ok(Published::Created(receipt))
            }
            Preview::Edit(path, proposal) => {
                let (_, root, _) = self.workspace.route(&path)?;
                match root.accept_proposal(&proposal, &["document".to_owned()])? {
                    Acceptance::Accepted {
                        checkpoint_id,
                        revision,
                        ..
                    } => Ok(Published::Edited(checkpoint_id, revision)),
                    Acceptance::Conflict { .. } => Err(invalid()),
                }
            }
            Preview::Group(group) => Ok(Published::Group(
                store.accept(self.workspace, self.private, &group, chat)?.id,
            )),
        }
    }
}

#[cfg(test)]
pub(in crate::agent) enum Published {
    Created(#[cfg_attr(windows, allow(dead_code))] creation::Receipt),
    Edited(u64, String),
    Group(String),
}

#[cfg(test)]
#[test]
fn rejects_stale_and_unexpected_private_changes() {
    use std::time::Duration;
    let f = Fixture::new();
    let stop = AtomicBool::new(false);
    let tree = f.root.join("view");
    let (manifest, _) = f
        .grant
        .project(&tree, &stop, Instant::now() + Duration::from_secs(10))
        .unwrap();
    let comments = tree.join("root-0/Comments.md");
    fs::write(&comments, "Review").unwrap();
    let link = tree.join("root-0/linked.md");
    if crate::platform::test_symlink(&f.root.join("primary/contract.md"), &link) {
        assert!(manifest.changes(&tree).is_err());
        fs::remove_file(&link).unwrap();
    }
    fs::hard_link(&comments, &link).unwrap();
    assert!(manifest.changes(&tree).is_err());
    fs::remove_file(&link).unwrap();
    fs::write(tree.join("root-0/extra.txt"), "unreviewed").unwrap();
    assert!(manifest.changes(&tree).is_err());
    fs::remove_file(tree.join("root-0/extra.txt")).unwrap();
    let pending = Pending::stage(&f.workspace, &[], &f.grant, manifest, &tree, &stop).unwrap();
    fs::write(f.root.join("other/contract.md"), "External edit").unwrap();
    assert!(pending.accept(&stop, &f.store(), 1).is_err());
    assert!(!f.root.join("primary/Comments.md").exists());
}

#[cfg(test)]
#[test]
fn local_large_hunk_and_dependent_group_round_trip() {
    use std::time::Duration;
    let f = Fixture::new();
    let stop = AtomicBool::new(false);
    for group in [false, true] {
        let tree = f.root.join(format!("view-{group}"));
        let (manifest, _) = f
            .grant
            .project(&tree, &stop, Instant::now() + Duration::from_secs(10))
            .unwrap();
        let file = if group {
            "root-1/contract.md"
        } else {
            "root-0/contract.md"
        };
        let (_, root, relative) = f.workspace.route(file).unwrap();
        let before = fs::read_to_string(tree.join(file)).unwrap();
        let after = if group {
            "Updated terms.".into()
        } else {
            before.replace("41 days", "42 days")
        };
        fs::write(tree.join(file), &after).unwrap();
        if group {
            fs::write(tree.join("root-0/Comments.md"), "Comments").unwrap();
        }
        let pending = Pending::stage(&f.workspace, &[], &f.grant, manifest, &tree, &stop).unwrap();
        if let Preview::Edit(_, proposal) = &pending.preview {
            assert_eq!(proposal.hunks[0].edit.expected, "1");
            assert_eq!(proposal.hunks[0].edit.replacement, "2");
        }
        assert_eq!(root.read(relative).unwrap().text.unwrap(), before);
        let store = f.store();
        let result = pending.accept(&stop, &store, 1).unwrap();
        assert_eq!(root.read(relative).unwrap().text.unwrap(), after);
        match result {
            Published::Edited(id, revision) => {
                root.restore_checkpoint(relative, &revision, id).unwrap();
            }
            Published::Group(id) => {
                assert!(f.root.join("primary/Comments.md").exists());
                store.undo(&f.workspace, &[], &id).unwrap();
            }
            _ => panic!(),
        }
        assert_eq!(root.read(relative).unwrap().text.unwrap(), before);
        assert!(!f.root.join("primary/Comments.md").exists());
    }
}
