# ADR-0019 — Mediate workspace research and require explicit document context

Status: Implemented and verified on Omarchy with a synthetic upstream
under P3-T11b.\
Date: 2026-11-30  
Requirements: AI-01, AI-02, CHG-01, NFR-04 · P3-13

The [workspace AI access plan](../phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md) supersedes per-turn research and target authorization. Added folders supply the default scope. The path, operation, and review boundaries below still apply.

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

## Decision

Ask and Edit work with an open workspace and no active file. Open documents
and highlighted text do not implicitly supply context. Explicit attachments
remain visible in the exact-text approval preview. Edit can propose a new
Markdown file or a change to one saved document under the existing review
rules. Selection attachments only narrow an edit when explicitly chosen.

For workspace research, let the agent choose what to search and read.
Offish authorizes a named workspace or folder for one turn and tells the
user the provider may receive excerpts selected by the agent within that
scope. The user can deny or cancel. Offish alone executes typed, read-only
search and excerpt requests against that grant. Require bounded visits,
tool calls, elapsed time and returned bytes. Enforce existing no-follow,
ignore, private-path and document-type checks at read time. Scope gives no
write permission. Record consulted sources for the answer without putting
raw tool replies in the durable transcript or diagnostic logs. Reject late
requests and results after cancellation or workspace change.

The first research turn allows five tool calls, up to 2,000 visited
entries and 8 MiB read from disk across the turn. Limit ordinary tool
responses to 8 KiB each and all tool responses to 64 KiB combined. An
explicitly requested existing-file Edit may capture one eligible saved
Markdown body up to the existing document limit within that combined
budget. Use a host-issued identifier to bind the candidate to those
captured bytes and revision. Keep creating a file, editing an explicitly
chosen file, and finding one existing edit target distinct in approval.
Revisit these initial limits with measured tasks.

## Alternatives and evidence

Preselecting excerpts from the initial prompt preserves a fully static
preview but cannot follow leads found in a file. Giving Codex direct
filesystem access removes Offish's ability to enforce and explain scope.
Keep the existing isolated provider and expose only approved host
operations. The [App Server documentation](https://learn.chatgpt.com/docs/app-server#dynamic-tool-calls-experimental)
describes dynamic tools. The [pinned transport proof](../phases/03-versioning-and-interoperability/CHAT_FOLLOW_UP.md#p3-13b--agent-directed-workspace-research)
verified two tool calls across three local synthetic Responses requests.
The current one-request limit prevented continuation at either layer.
[ADR-0020](ADR-0020-bounded-codex-research-relay.md) defines the bounded
production continuation and its containment checks.

## Consequences

This supersedes the active-document defaults of
[ADR-0009](ADR-0009-conversation-modes-and-settings.md) for P3-13 when that
behavior ships. Keep [ADR-0005](ADR-0005-mediated-agent-integration.md),
[ADR-0002](ADR-0002-proposals-and-recovery.md) and
[ADR-0010](ADR-0010-generated-markdown-files.md) as the containment and
single-file review baseline. Multi-file Edit requires the existing CHG-02
recovery gate. Revisit the grant and budgets if new file types, persistent
tool access or multi-file writes are introduced.

[ADR-0022](ADR-0022-native-provider-sessions.md) approves prototyping
session and workspace read grants alongside turn grants. The implemented
grant remains turn-scoped until that policy qualifies for rollout.
