# ADR-0033 — Let the provider choose how much workspace text to read

Accepted on 24 December 2026 for Phase 3 DC-33F, AI-01, AI-02, CHG-01 and NFR-04.

## Context

A request to review a contract against comments and propose a new report exhausted the 64 KiB tool reply allowance. Formatting alone could push a single 63,921-byte contract over the limit. The maintainer chose user-managed token use across the workspace, including files discovered during the turn. This replaces cumulative research and file mention limits in ADRs 0019, 0020, 0026, 0027, 0028 and 0032 for workspace Ask and Edit.

## Options and decision

Increasing a fixed allowance moves the failure to the next large document. A direct read-only mount prevents writes through that mount but exposes ignored and private files and cannot recheck revocation or bind reads to saved revisions. A filtered replica would introduce another copy of sensitive content and a synchronization problem. Keep the existing provider integrations and Offish read tools. This works across providers without adding dependencies or exposing a shell.

- An added workspace root authorizes research. The provider can list folders, search, read saved Markdown and plain text, and revisit earlier evidence. Explicit references guide the provider. Offish never automatically uploads a whole workspace.
- Remove cumulative limits on file mentions, visits, reads, disk bytes, repeated ranges, serialized results and sequential research requests. Each turn still checks the root, path, ignore rules, file identity, cancellation and call identity. Page continuations recheck their source. A changed excerpt requires a fresh read. Searches flag unreadable or oversized text.
- The Codex relay handles sequential research requests until shutdown, cancellation, failure or deadline. Ordinary single-request relay use stays separate. Cursor and OpenCode ask Offish for results in their current session. A resumed session receives the latest result without retransmitting earlier pages. Native session context management remains provider-specific.
- Only Offish can apply a proposed change, after user acceptance and current revision or destination checks. Reject, stale detection, recovery and undo remain unchanged.

## Consequences

More text can reach the selected provider and charges can increase. Display reported usage beside messages, preserving distinctions between session totals, the last request, current context and the model window. Do not infer price, complete coverage or available context from token totals. Users can stop the turn.

Individual operations retain technical limits. Search and ordinary excerpt pages use up to 8 KiB with continuation. The editor supports 16 MiB UTF-8 documents. Initial Codex attachments that do not fit remain available by reference. Research relay requests allow 16 MiB each, including replayed history. The 30-minute workspace deadline and transport timeouts protect stalled clients. These bounds, provider limits and finite context can still interrupt work. Whole-document Review, selected passages, history transfer, offline fixtures and proposal sizes have separate contracts.

## Validation and reconsideration

See [DC-33F evidence](../phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md#dc-33f-evidence--24-december-2026). Reconsider a provider filesystem interface only if it preserves exclusions, revocation, source checks and reviewed writes on each supported platform. Measure retrieval quality, cost and cancellation separately in DC-34 and DC-35.
