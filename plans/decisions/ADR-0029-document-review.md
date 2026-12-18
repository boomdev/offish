# ADR-0029 · Opt-in whole-document review

Accepted 18 December 2026 for DC-16 through DC-22. Extends ADR-0028.

Review is a separate, read-only action for one saved Markdown revision. Show provider, scope and maximum requests before sending. The host checks authorization, account and revision for each batch. No workspace tools, prior conversation or edit targets enter a review request. Use a fresh provider session per batch to bound reconstruction and avoid compaction or uncertain resume. Review never writes the document.

Partition all source bytes including front matter into at most 128 disjoint cores of up to 16 KiB, preferring heading boundaries and preserving UTF-8 and CRLF. Include at most 512 preceding bytes for context only. Reject empty sources and oversized plans before dispatch. One request at a time, at most two attempts per core including interruptions, up to 256 requests. Provider billing depends on the selected service.

Persist a single checkpoint per private chat with account and document identity, attempts, states and bounded findings. Keep quotes, omit full batch text. Reserve an attempt before dispatch. Stop scheduling on cancellation or failure. Resume only on explicit request with matching identity. Starting over replaces the checkpoint. Reset and deletion discard it with chat history. Local retention does not control provider retention.

Only structurally valid replies with exact core evidence earn processing credit. Aggregate locally. Flag unresolved references and inconsistencies, keep omissions visible, and never describe processing as proof of accurate or exhaustive findings.
