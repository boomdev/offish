# ADR-0028 — Saved passages and revision-bound Markdown references

Status: Passage disclosure implemented in DC-03. Explicit oversized Markdown mentions enabled in DC-07 for workspace Codex and Cursor. Removable active Markdown context enabled in DC-08. Section navigation enabled in DC-12.
Date: 2026-12-17
Owner: Codex · [Phase 3 document collaboration](../phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md) · AI-01, AI-02, DOC-01, NFR-04

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

## Context and options

DC-01 found that a quoted sentence also sends its entire saved file at 48 KiB and fails locally one byte above it. Raising that ceiling still duplicates text and moves the failure to a larger document. Silently clipping content loses clauses. Giving provider processes filesystem access would bypass host controls. Use the existing Markdown source map, workspace reader and mediated research instead. No new dependency or protocol is required for this decision.

## Decision

| User action | Initial disclosure | When unavailable |
|---|---|---|
| Attach a passage (DC-03) | Exact saved range and a relative source citation. The attachment alone adds no file snapshot. | Reject invalid or stale ranges and over-budget messages with an actionable explanation. A short quote works without retrieval. |
| Explicitly name saved Markdown up to and including 49,152 UTF-8 bytes | Preserve the existing snapshot where eligible. | Reject inaccessible files before sending. |
| Explicitly name larger saved Markdown (DC-04–07, DC-09b) | A provider with qualified retrieval receives a label, size and opaque reference. Codex also receives the complete text when it fits the request as described below. | If the route cannot retrieve it, explain how to attach a passage or choose a capable route. Do not send the turn. |
| Ordinary Ask (DC-08) | Show the active saved Markdown file as a removable reference. Use the same small snapshot or large reference as an explicit mention. | No open file or deliberate removal leaves ordinary workspace Ask. A dirty or unavailable target requires saving or removing it before sending. |
| Edit | Preserve explicit intent, bounded selection or whole editable body, revision checks and review. | Oversized whole-body replacement stays unsupported. Offer a specific selection. A read reference never authorizes a write. |

A selected passage suppresses automatic inclusion of the same source. A separate explicit file mention requests independent context subject to existing captured-target deduplication. Repeated passages preserve order and citations. Validate each base, even for repeated paths. Preserve the 2 KiB typed prompt, 32 KiB JSON-encoded expanded prompt, six file or folder mentions, eight inline passages and eight collected files. A reference consumes a mention slot when explicitly named. A passage alone consumes no collected-file slot. Preserve independent file-open limits and validation for UTF-8, NUL, editor offsets, CRLF and nonempty ranges.

## DC-08 automatic context

In ordinary workspace Ask, show the active Markdown path and send its saved revision to the host. Compare it with the bytes actually collected and check again before dispatch. A highlight alone has no effect. Any explicit passage, file or folder suppresses automatic context for that message. A file mention of the dirty active path still requires resolving the draft or removing that mention. A retry with changed automatic context restores the draft for review.

Removal applies to that path in the current in-memory chat. Reloading the workspace clears the preference. An explicit mention can still include the file. Removal does not revoke workspace research or erase earlier provider inputs. Edit, offline and synthetic fixture controls retain their existing behavior.

## DC-09b · Explicit Codex attachments

On 24 December 2026 the maintainer approved sending complete explicitly attached Markdown to Codex when it fits. A synthetic Edit reading a 63,921-byte contract and a 7,853-byte comment file exhausted the 64 KiB research allowance before reaching the final clause. The contract alone can exceed that allowance once serialized as multiple tool results.

Use the revision-checked text at dispatch for explicit workspace Ask and Edit attachments. Count the escaped turn input against the 1 MiB relay request with 64 KiB reserved for protocol overhead. Keep the reference available for citations. If a body would overflow, leave that reference available for bounded retrieval without sending a partial snapshot. The estimate cannot guarantee space for resumed session history or model context. Automatic active documents, passages, folder searches, provider transfers and other providers keep their existing disclosure rules. No change to tool budgets, edit authority or approval.

## Authority and lifetime

The host binds a reference to the current workspace and root identity, routed relative path, saved revision and byte size within one chat turn and provider binding. The raw revision includes device and inode information and stays local. A label, path, size or provider-supplied ID alone proves nothing. Validate the root, permissions, exclusions, private paths, file identity, revision and size at preparation, before dispatch and on each reference read. Serve bytes from the validated snapshot. Reject unknown, expired and cross-turn handles. Invalidate on cancellation, root loss, account change or revision mismatch. Require a fresh attachment or preparation on stale input. Never substitute newer content under an old citation.

Authorized workspace research remains independent of initial attachment disclosure. Each later read is mediated, bounded, cancellable and attributed. Report continuation and incomplete coverage. Exhaustion, access loss or provider failure must not trigger broader disclosure, silent retries against a different source or a claim of full review. Store the existing citation in place of inline excerpts in Offish's transcript and replay. Reissue eligible references from current state only. Native providers may retain earlier inputs under [ADR-0022](ADR-0022-native-provider-sessions.md).

## DC-07 session compatibility

The Codex app-server registers dynamic tools at thread creation. New native workspace threads register read_document even if their first turn has no large attachment. Only the current turn’s grant can resolve IDs. Offish records tool support in a private, generation-specific sibling directory outside the provider mount. A resumed native session without this marker remains available for ordinary work. An oversized mention there requires a new chat or a passage. Keep the existing ledger and session contents intact.

Cursor receives structured research instructions with current reference metadata on each step. Both adapters share host validation, result limits and range correction. An invalid range permits a fresh budgeted request. Unknown IDs, access loss and budget failures stop the turn. No direct CLI tool permission is added.

## DC-12 section navigation

Both adapters use the same host request types. New Codex research threads register document_outline, lookup_reference and read_section alongside read_document. Older threads may continue to use their existing range reader. Cursor receives instructions for the new operations only when the current request has a document reference. A section start alone grants no access. Each operation validates the current document ID, workspace access, saved revision and byte size and consumes the existing shared research allowance.

Outline and lookup pages return up to 16 entries within 8 KiB. Each title is limited to 256 UTF-8 bytes with an explicit truncation flag. The page carries absolute section starts, exclusive ends, subtree ends, parent positions, levels, table counts and a continuation when needed. Heading line ranges enter the source list independently of body reads. Each section read uses the range reader and stops at the next heading. Use the same section start and the returned next offset for continuation.

Lookup resolves a single heading title or identifier within the referenced document. The provider can supply a trail of visited section starts to identify a cycle. The host checks those starts against the current outline and never follows links automatically. A repeated identifier stays ambiguous across pages. A missing heading is inconclusive about ordinary paragraphs. Use scoped search when needed. Outline data and matches confer no edit permission.

## DC-13 through DC-15 · Reuse and evidence

A grant with large document references permits twelve calls and one retained snapshot up to 8 MiB. Other grants keep five calls. The Codex document relay permits a final answer after those calls. The existing aggregate disk and reply caps remain. The first read verifies the revision. Reuse requires fresh workspace authorization, the same file identity, size, modification time and change time. Filesystems that hide same-size changes within timestamp granularity may serve the original snapshot until the turn ends.

Only exact nonempty document and section ranges issue citable evidence. Resolve provider citation markers against this turn’s grant. Persist the returned byte span and revision with the answer. Reject foreign markers and verify the saved file and open editor before highlighting. Discovery results remain informational. [Whole-document review](ADR-0029-document-review.md) has separate opt-in disclosure and retention.

## Compatibility and rollout

- [ADR-0009](ADR-0009-conversation-modes-and-settings.md) retains Ask and Edit semantics, model settings, metadata protection, 48 KiB captured-document and edit limits, and explicit change review. DC-08 extends saved Ask context to a removable reference. The 48 KiB capture limit does not constrain the size of the source behind a quote or reference.
- [ADR-0027](ADR-0027-explicit-file-mention-budget.md) loses its whole-source requirement for passages at DC-03. DC-07 replaces blanket refusal above 48 KiB only for qualified named Markdown retrieval. Other text, folder rules and existing count guards remain. Ordinary workspace folder routes follow the [workspace access plan](../phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md).
- Keep DC-01 baseline tests until each route changes. DC-02 tests the existing guards and a prospective routing table. DC-03 must verify actual inline payloads, duplicate passages and replay. DC-04–05 must verify issued handles, stale reads and budget handling. DC-06–07 must exercise both adapters before enabling retrieval. DC-08–09 verify removal, unsaved state and first Ask after import.
- Disable an unqualified reference route and return an explicit limitation. Never restore whole-source disclosure as a passage fallback. Reconsider size and call budgets after measured retrieval tests in DC-13.
