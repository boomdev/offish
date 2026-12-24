//! Host-only review. Consume the settled diff as a unit, retain preimages
//! privately and recheck all authorized inputs at each decision.
use super::*;
use crate::{
    agent::{creation, trim_edit},
    markdown::{PROFILE_VERSION, SourceEdits},
    workspace::review::{Acceptance, Hunk, Proposal, changesets},
};

pub(super) enum Preview {
    Create(creation::Pending),
    Edit(String, Proposal),
    Group(changesets::Group),
}

pub(super) struct Pending<'a> {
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

impl<'a> Pending<'a> {
    pub(super) fn stage(
        workspace: &'a ActiveWorkspace,
        private: &'a [PathBuf],
        grant: &'a Grant,
        manifest: Manifest,
        tree: &Path,
        stop: &AtomicBool,
    ) -> io::Result<Self> {
        let id = format!("review-{}", auth::random()?);
        let mut changes = manifest.changes(tree)?;
        let folder = creation::Folder::for_request(workspace, None).ok_or_else(invalid)?;
        let stage_creation = |path: String, text: String| {
            grant.check_routed_path(&path)?;
            creation::Pending::stage(
                workspace,
                private,
                &folder,
                &id,
                creation::Candidate { path, text },
            )
        };
        let preview = match changes.len() {
            1 => {
                let (path, after) = changes.pop_first().unwrap();
                if let Some(before) = manifest.files.get(&path) {
                    let (_, _, relative) = workspace.route(&path)?;
                    let edit = trim_edit(SourceEdit {
                        from: 0,
                        to: before.text.len(),
                        expected: before.text.clone(),
                        replacement: after.clone(),
                    });
                    let batch = SourceEdits {
                        profile: PROFILE_VERSION,
                        edits: vec![edit.clone()],
                    };
                    if batch.apply(&before.text, 16 * 1024 * 1024)? != after {
                        return Err(invalid());
                    }
                    let proposal = Proposal {
                        operation_id: id,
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
                Preview::Group(changesets::Group { id, files })
            }
            _ => return Err(invalid()),
        };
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
            Instant::now() + super::super::super::WORKSPACE_TIMEOUT,
        )?;
        check(stop)
    }
    pub(super) fn accept(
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

pub(super) enum Published {
    Created(creation::Receipt),
    Edited(u64, String),
    Group(String),
}

#[test]
fn rejects_stale_and_unexpected_private_changes() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let stop = AtomicBool::new(false);
    let tree = f.root.join("view");
    let manifest = f
        .grant
        .project(&tree, &stop, Instant::now() + Duration::from_secs(10))
        .unwrap();
    let comments = tree.join("root-0/Comments.md");
    fs::write(&comments, "Review").unwrap();
    let link = tree.join("root-0/linked.md");
    symlink(f.root.join("primary/contract.md"), &link).unwrap();
    assert!(manifest.changes(&tree).is_err());
    fs::remove_file(&link).unwrap();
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

#[test]
fn local_large_hunk_and_dependent_group_round_trip() {
    let f = Fixture::new();
    let stop = AtomicBool::new(false);
    for group in [false, true] {
        let tree = f.root.join(format!("view-{group}"));
        let manifest = f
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
