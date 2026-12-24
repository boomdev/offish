# ADR-0027 — Allow an explicitly named file up to the document budget

Status: Implemented.\
Date: 2026-12-10\
Requirements and phase: AI-01, AI-02, NFR-04 · conversation context\
Related decisions: [ADR-0007](ADR-0007-pilot-conversation-retention.md), [ADR-0009](ADR-0009-conversation-modes-and-settings.md)

[ADR-0028](ADR-0028-document-context.md) records staged changes to Markdown context from DC-03 onward.

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

## Context

ADR-0007 limits every reference to 4 KiB, with at most eight files. ADR-0009 later allows the open document to be 48 KiB and says to revisit the context budget after measuring real documents. Mentioning one ordinary Markdown file still fails before approval. A 15.8 KB file is enough to hit the refusal, and the message describes both the file count and the 4 KiB size.

## Decision

An explicitly named file, and the saved source of an attached passage, may be UTF-8 text up to 48 KiB. That is the same budget as the approved document. A message still has at most eight such files. A file over 48 KiB is refused with that size, and a ninth file is refused with the count.

A folder mention still collects at most eight files of 4 KiB each and skips anything larger. The approval preview lists only the text that was included.

The limit is shared by Codex and Cursor. It is applied while preparing the snapshot, before either provider runs.

## Alternatives and consequences

Leaving the 4 KiB cap makes a normal note unusable as a mention. Raising folder collection to 48 KiB would let one folder mention attach up to 384 KiB without naming each file. Keeping the folder cap preserves that boundary.

The approval dialog now shows the full named file, up to 48 KiB, instead of refusing it.
