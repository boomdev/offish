# ADR-0010 — Review AI-generated Markdown files before creation

Status: Accepted for the Phase 2 pilot.
Requirements: WS-01, WS-02, AI-01, AI-02, CHG-01, NFR-03–05.
Related decisions: [ADR-0002](ADR-0002-proposals-and-recovery.md),
[ADR-0005](ADR-0005-mediated-agent-integration.md),
[ADR-0009](ADR-0009-conversation-modes-and-settings.md).

The existing proposal contract identifies a captured document revision.
A request for a new file instead identifies an existing folder and an
absent leaf. Direct agent writes would bypass Offish review. Creating an
empty placeholder before review would modify the workspace on rejection
and could leave a partial result after interruption.

Extend Edit with a typed candidate for one Markdown file. Keep Codex
isolated and let Offish validate the path, show the complete proposed
content, and publish only after explicit acceptance. Reuse the existing
no-follow workspace routing, exclusive rename and Trash. The destination
folder must still match its reviewed identity and the leaf must still
be absent. Sync the staged file before publishing. An interrupted write
cannot expose partial content at the requested filename.

Creation begins without a file preimage. For the pilot the latest
successful creation in the open workspace has an in-session undo action
that moves the matching revision to Trash. Existing-file checkpoint
history continues to use ADR-0002. The desktop hides the suggestion when
the user dismisses it, edits the file, or approves an Edit request that
targets it. After restart the created file is an
ordinary workspace document. Trash requires same-filesystem rename with
the current backend. Revision checks coordinate with Offish writers and
have the ordinary filesystem race described in ADR-0002.

P2-T07 exercises review, collisions, containment, and rollback. Revisit
durable creation checkpoints, other file types and multi-file acceptance
when extending the changeset contract.
