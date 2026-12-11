# ADR-0021 — Keep chat tabs local and approve follow-up text per turn

Status: Implemented for P3-16. Supersedes [ADR-0007](ADR-0007-pilot-conversation-retention.md).\
Date: 2026-12-03\
Requirements: AI-01, WS-03, NFR-04.

The [workspace AI access plan](../phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md) supersedes per-turn follow-up approval for ordinary chat. Offish binds replay to the chat, workspace roots, provider, and applicable account. The private chat storage and deletion rules below still apply.

## Decision

Store up to 32 chats per saved workspace and up to 20 visible turns per
chat in the existing private chat directory. Use a versioned workspace
file with locked atomic replacement. Import the old transcript as one
chat. Preserve its visible text. Exclude legacy turns with source
references from reuse because old records do not distinguish typed text
from expanded attachments. A closed tab keeps its transcript and can be
reopened. Restore the open tabs and active chat after restart. Keep unsent
drafts, editor offsets, captured source, and approval grants in memory for
the current workspace visit.

Use a new contained ephemeral Codex thread per approved turn. For follow-up
context, the host may include up to four recent completed turns from the
same chat within an 8 KiB text budget. Show the exact earlier messages and
answers in approval. Preserve file paths and line citations in saved user
messages while omitting raw inline selection copies. Store visible answers
as transcript text. A new turn still needs independent approval for any
file, selected text or research scope. Prior dialogue provides context
and conveys no workspace permissions.

Closing a tab allows its active turn to finish in the background. The
result belongs to that chat. A proposal that finishes in the background
can be reviewed from that chat. Deletion removes the local transcript,
draft and active turn for that chat. It does not roll back workspace edits
or delete data the provider already received. Chat IDs are never reused
within a workspace. Clearing an existing chat also invalidates an
outstanding approval made against its old history.

## Consequences

The existing sandbox and relay isolation continue to apply. Follow-up
continuity is independent of provider cache reuse. The desktop does not
claim persistent provider threads, cache hits or provider-side deletion.

[ADR-0022](ADR-0022-native-provider-sessions.md) approves prototyping
native sessions with provenance-aware fallback. This ADR describes shipped
chat behavior pending qualified rollout.
