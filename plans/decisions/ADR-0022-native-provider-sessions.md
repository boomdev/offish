# ADR-0022 — Use native provider sessions for Offish chats

Status: Architecture approved. The private host ledger is committed with the chat catalog. It records binding identity, the turn that owns a handle, and rollback. A live turn is leased on its canonical lease path until its provider worker exits, including cancellation. The lease is a record lock, so a forked child does not keep it after this process closes the descriptor. Rollback excludes other sends and new chats through the catalog commit, including a chat creation that already passed its availability check, and waits for every drain before releasing that exclusion. Review decisions stay on the originating chat at hunk granularity and can be reconciled after restart without applying the edit again. Cancelling a native turn retires that uncertain session instead of resuming it or replaying the cancelled prompt. Cancelling a Cursor turn seals the resume handle and writes the uncertain marker before the worker exits. A failed marker write, a process exit before that marker is synced, and a failed ledger update still do not resume the cancelled prompt. Review recovery is one file per workspace. The intent is synced before a file or group commit, and an accept is projected only from a committed checkpoint or a completed group journal, including an earlier hunk after a later one is head. The maintainer chose native Codex sessions by default on Linux and Windows. Desktop restart, automatic compaction and Windows runtime validation remain open.\
Date: 2026-12-05\
Requirements: AI-01, AI-02, WS-03, CHG-01, NFR-04, NFR-05, NFR-06 · Phase 3

The [workspace AI access plan](../phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md) supersedes granular production access and retention prompts. Ordinary signed-in Codex chats use native sessions by default. Set `OFFISH_DISABLE_CODEX_NATIVE_SESSIONS=1` before launch to return to bounded transcript replay for troubleshooting. The real account, relay, workspace mediation and review flow are separate from the synthetic fixture. Cursor uses native sessions for verified accounts and has a turn-only rollout switch. The [session plan](../phases/03-versioning-and-interoperability/AI_PROVIDER_SESSIONS.md#slice-4-rollout-controls-and-native-codex) records the qualification gates and evidence.

## Context and decision

Bounded transcript replay drops early context during long editing sessions.
The offline App Server benchmark demonstrated restart continuity, including
retention of both current and obsolete source snapshots.

Use one active native session per Offish chat by default for qualified
providers. Providers manage conversational context and compaction. Offish
owns the transcript, current revisions, review decisions, permissions,
retention policy and document integrity. Project relevant working state
from deterministic application records on each applicable turn. Keep a
provider-neutral contract and approved reconstruction fallback. Defer a
custom conversation memory system.

Support turn, session and workspace read grants independently of provider
retention and change acceptance. Enforce access, provenance eligibility,
write validation and operation budgets in the host. A native session
conveys no filesystem or review authority.

## Adoption

The [implementation plan](../phases/03-versioning-and-interoperability/AI_PROVIDER_SESSIONS.md)
owns the proposed defaults, benchmark, security gates and delivery sequence.
Start with a contained synthetic-workspace prototype. Live editing quality,
authorization friction, retention and measured performance gate rollout.
[ADR-0019](ADR-0019-workspace-agent-research.md),
[ADR-0020](ADR-0020-bounded-codex-research-relay.md) and
[ADR-0021](ADR-0021-private-chat-tabs-and-follow-up.md) describe the
implemented behavior. Record the qualified changes to their affected
policies at rollout. Workspace containment and independent diff review continue.
