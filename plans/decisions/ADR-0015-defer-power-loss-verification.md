# ADR-0015 — Defer power-loss verification to Phase 7

Status: Accepted\
Date: 2026-11-29\
Owner and reviewers: Project maintainer\
Requirements and phase: WS-02, NFR-03 · Phase 2 (P2-04, P2-08), carried from P1-T04\
Related decisions / supersedes: Supersedes the power-loss readiness gate in [ADR-0002](ADR-0002-proposals-and-recovery.md) and the power-loss clause of [ADR-0012](ADR-0012-omarchy-mvp-first.md) for the Omarchy MVP. Process-exit and injected-failure evidence in those records stays in force.

## Context

Phase 2 proposal review already has Linux tests for interrupted replacement, process exit, metadata, and checkpoint restore. What remains is an abrupt power cut on a disposable machine. ADR-0002 makes that run a condition for calling review ready. The Phase 1 handoff had scheduled it for Phase 3. The maintainer wants the personal Omarchy release closed without waiting for a VM, and does not want the test run on the real computer.

## Options

| Option | Result |
| --- | --- |
| Keep the power-loss run as a Phase 2 gate | P2-08 stays open until a disposable VM exists. |
| Keep the Phase 3 schedule | The test moves out of Phase 2, but it is the next phase rather than a much later one. |
| Defer the power-cut test to Phase 7 | The Omarchy MVP can close on the evidence already recorded. Durability across a real power cut waits with the other deferred release work. |

## Decision

On 29 November 2026 the maintainer deferred abrupt power-loss verification to Phase 7. Phase 2 review, restore, and P2-08 do not wait for it. Do not power off the development machine to produce this evidence.

The recorded process-exit, injected disk-full, and permission-failure results remain the Phase 2 durability evidence. P2-04's implemented acceptance, restore, and checkpoint relocation stay accepted on Omarchy. P2-08 is closed on that basis.

## Consequences

- P1-T04's abrupt power-loss test moves from Phase 3 to Phase 7.
- A release beyond the maintainer, or a claim that Offish survives a power cut, is not supported by this decision.
- macOS and Windows still need their own recovery checks before those ports are claimed. This record does not move those port checks.

## Validation and reconsideration

Revisit this decision before any release to someone other than the maintainer, and before describing save or restore as durable across power loss. The rerun needs a disposable VM or equivalent storage, not the daily machine. A superseding ADR should name the filesystem, the cut point, and the recovered bytes.
