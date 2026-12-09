//! Permission and review metadata for a single provisioned synthetic document.
use super::{Captured, Fixture, Turn, invalid_binding, unverified_fixture};
use crate::{
    workspace::review::{CheckpointInfo, Proposal},
    workspaces::ActiveWorkspace,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;

const PROPOSALS: usize = 32;
const PROJECTED_PROPOSALS: usize = 8;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Reuse,
    Turn,
    Session,
    Workspace,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub scope: Scope,
    pub retain: bool,
}

#[derive(Clone, Copy, Serialize)]
pub struct AccessStatus {
    scope: Scope,
    retained: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(in crate::agent) struct Projection {
    revision: String,
    proposals: Vec<Outcome>,
    events: Vec<Outcome>,
    pub retained: bool,
    #[serde(skip)]
    pub(super) epoch: u64,
}

#[derive(Clone, Debug, Serialize)]
struct Outcome {
    id: String,
    base_revision: String,
    state: &'static str,
    sequence: u64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    #[serde(default)]
    fixture: Option<String>,
    epoch: u64,
    #[serde(default)]
    sequence: u64,
    grants: Vec<Grant>,
    denied: Vec<u32>,
    proposals: Vec<RecordedProposal>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    // None grants access across this one verified workspace.
    chat: Option<u32>,
    retain: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecordedProposal {
    chat: u32,
    id: String,
    base: String,
    digest: [u8; 32],
    rejected: bool,
    #[serde(default)]
    accepted: bool,
    #[serde(default)]
    sequence: u64,
}

pub(super) fn document(
    fixture: &Fixture,
    workspace: &ActiveWorkspace,
    selected: &Captured,
) -> io::Result<String> {
    let (index, _, relative) = workspace.route(&selected.path)?;
    if index != 0
        || fixture.descriptor.editing_document.as_deref() != Some(relative)
        || selected.path != format!("root-0/{relative}")
        || !selected.whole
    {
        return Err(unverified_fixture());
    }
    Ok(relative.into())
}

pub(super) fn valid_document(path: &str) -> bool {
    path.ends_with(".md")
        && !path.starts_with('.')
        && !path.contains(['/', '\\'])
        && path
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'-' | b'_'))
        && path.len() <= 64
}

impl State {
    pub(super) fn is_empty(&self) -> bool {
        self.fixture.is_none()
            && self.epoch == 0
            && self.grants.is_empty()
            && self.denied.is_empty()
            && self.proposals.is_empty()
    }

    pub(super) fn bind(&mut self, fixture: &str) -> io::Result<()> {
        self.verify(fixture)?;
        if self.fixture.is_none() {
            self.fixture = Some(fixture.into());
        }
        Ok(())
    }

    pub(super) fn verify(&self, fixture: &str) -> io::Result<()> {
        if self.fixture.as_deref().is_none_or(|key| key == fixture) {
            Ok(())
        } else {
            Err(unverified_fixture())
        }
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        if self.grants.len() > super::BINDING_LIMIT + 1
            || self.denied.len() > super::BINDING_LIMIT
            || self.proposals.len() > PROPOSALS
        {
            return Err(invalid_binding());
        }
        let mut scopes = std::collections::BTreeSet::new();
        if self.grants.iter().any(|grant| !scopes.insert(grant.chat)) {
            return Err(invalid_binding());
        }
        Ok(())
    }

    pub(super) fn scope(&self, chat: u32) -> AccessStatus {
        match self.resolve(chat) {
            Some(grant) => AccessStatus {
                scope: if grant.chat.is_some() {
                    Scope::Session
                } else {
                    Scope::Workspace
                },
                retained: grant.retain,
            },
            None => AccessStatus {
                scope: Scope::Turn,
                retained: false,
            },
        }
    }

    pub(super) fn downgrades(&self, chat: u32, scope: Scope) -> bool {
        match scope {
            Scope::Session => self.resolve(chat).is_some_and(|grant| grant.retain),
            Scope::Workspace => self
                .grants
                .iter()
                .any(|grant| grant.chat.is_none() && grant.retain),
            _ => false,
        }
    }

    fn resolve(&self, chat: u32) -> Option<&Grant> {
        if self.denied.contains(&chat) {
            return None;
        }
        self.grants
            .iter()
            .find(|grant| grant.chat == Some(chat))
            .or_else(|| self.grants.iter().find(|grant| grant.chat.is_none()))
    }

    pub(super) fn project(
        &mut self,
        chat: u32,
        selected: &Captured,
        access: Access,
        checkpoints: &[CheckpointInfo],
        after: u64,
    ) -> io::Result<Projection> {
        let retained = match access.scope {
            Scope::Reuse => {
                if access.retain {
                    return Err(io::Error::other(
                        "Choose a scope explicitly to change retention.",
                    ));
                }
                self.resolve(chat)
                    .ok_or_else(|| {
                        io::Error::other("The document access grant expired. Choose a scope.")
                    })?
                    .retain
            }
            Scope::Turn => access.retain,
            Scope::Session | Scope::Workspace => {
                let owner = (access.scope == Scope::Session).then_some(chat);
                self.grants.retain(|grant| grant.chat != owner);
                self.grants.push(Grant {
                    chat: owner,
                    retain: access.retain,
                });
                self.denied.retain(|denied| *denied != chat);
                self.validate()?;
                access.retain
            }
        };
        let mut proposals = self
            .proposals
            .iter()
            .rev()
            .filter(|proposal| proposal.chat == chat)
            .map(|proposal| {
                let state = if proposal.accepted || applied(checkpoints, &proposal.id) {
                    "accepted"
                } else if proposal.rejected {
                    "rejected"
                } else if proposal.base != selected.base {
                    "superseded"
                } else {
                    "pending"
                };
                Outcome {
                    id: proposal.id.clone(),
                    base_revision: proposal.base.clone(),
                    state,
                    sequence: proposal.sequence,
                }
            })
            .collect::<Vec<_>>();
        proposals.sort_by_key(|proposal| std::cmp::Reverse(proposal.sequence));
        proposals.truncate(PROJECTED_PROPOSALS);
        let mut events = proposals
            .iter()
            .filter(|proposal| proposal.sequence > after)
            .cloned()
            .collect::<Vec<_>>();
        events.sort_by_key(|event| event.sequence);
        Ok(Projection {
            revision: selected.base.clone(),
            proposals,
            events,
            retained,
            epoch: self.epoch,
        })
    }

    pub(super) fn revoke(&mut self, chat: u32, scope: Scope) -> io::Result<()> {
        match scope {
            Scope::Session => {
                self.grants.retain(|grant| grant.chat != Some(chat));
                if !self.denied.contains(&chat) {
                    self.denied.push(chat);
                }
            }
            Scope::Workspace => self.grants.retain(|grant| grant.chat.is_some()),
            _ => return Err(unverified_fixture()),
        }
        self.epoch = self.epoch.checked_add(1).ok_or_else(invalid_binding)?;
        self.validate()
    }

    pub(super) fn forget(&mut self, chat: u32) {
        self.proposals.retain(|proposal| proposal.chat != chat);
    }

    pub(super) fn check(&self, projection: &Projection) -> io::Result<()> {
        if self.epoch != projection.epoch {
            return Err(io::Error::other(
                "Document access changed. Prepare the turn again.",
            ));
        }
        Ok(())
    }

    pub(super) fn stage(&mut self, turn: &Turn, proposal: &Proposal) -> io::Result<()> {
        let projection = turn.working.as_ref().ok_or_else(invalid_binding)?;
        self.check(projection)?;
        if proposal.operation_id != turn.owner || proposal.base_revision != projection.revision {
            return Err(invalid_binding());
        }
        if self
            .proposals
            .iter()
            .any(|known| known.id == proposal.operation_id)
        {
            return Err(invalid_binding());
        }
        if self.proposals.len() == PROPOSALS {
            self.proposals.remove(0);
        }
        let sequence = self.next_event()?;
        self.proposals.push(RecordedProposal {
            chat: turn.chat_id,
            id: proposal.operation_id.clone(),
            base: proposal.base_revision.clone(),
            digest: digest(proposal)?,
            rejected: false,
            accepted: false,
            sequence,
        });
        Ok(())
    }

    pub(super) fn decision(
        &self,
        chat: u32,
        proposal: &Proposal,
        checkpoints: &[CheckpointInfo],
    ) -> io::Result<usize> {
        let Some((index, entry)) = self
            .proposals
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.id == proposal.operation_id)
        else {
            return Err(unverified_fixture());
        };
        if entry.chat != chat
            || entry.digest != digest(proposal)?
            || entry.rejected
            || entry.accepted
            || applied(checkpoints, &entry.id)
        {
            return Err(io::Error::other(
                "This fixture proposal is no longer available for review.",
            ));
        }
        Ok(index)
    }

    pub(super) fn next_event(&mut self) -> io::Result<u64> {
        self.sequence = self.sequence.checked_add(1).ok_or_else(invalid_binding)?;
        Ok(self.sequence)
    }

    pub(super) fn reject(&mut self, index: usize, sequence: u64) {
        self.proposals[index].rejected = true;
        self.proposals[index].sequence = sequence;
    }

    pub(super) fn accept(&mut self, index: usize, sequence: u64) {
        self.proposals[index].accepted = true;
        self.proposals[index].sequence = sequence;
    }
}

impl Projection {
    pub(super) fn delivered_through(&self) -> Option<u64> {
        self.events.last().map(|event| event.sequence)
    }
}

fn applied(checkpoints: &[CheckpointInfo], id: &str) -> bool {
    checkpoints
        .iter()
        .any(|checkpoint| checkpoint.operation_id == id)
}

fn digest(proposal: &Proposal) -> io::Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(proposal)?).into())
}
