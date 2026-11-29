# ADR-0014 — Defer screen-reader verification to Phase 7

Status: Accepted\
Date: 2026-11-29\
Owner and reviewers: Project maintainer\
Requirements and phase: NFR-05 · Phase 2 (P2-T05), carried from P1-T07\
Related decisions / supersedes: Supersedes the screen-reader timing in [ADR-0003](ADR-0003-desktop-and-first-editor.md). Keyboard checks in that record stay in force.

## Context

The maintainer is the only user of the Omarchy MVP and wants that release to
be useful for personal work before the app grows an assistive-technology
audience. NFR-05 asked the Phase 2 release to verify screen-reader basics.
ADR-0003 asked for VoiceOver and NVDA before the Phase 2 release. An Orca
attempt on 29 November 2026 announced one file name and then stopped, and
Orca is not installed system-wide. Keyboard operation, focus, and the input
method are already part of the Phase 2 checks.

## Options

| Option | Result |
| --- | --- |
| Install Orca and speech-dispatcher now and finish the spoken check | Makes screen-reader evidence part of the personal release. Requires a system install and a harness that did not finish. |
| Manual Orca spot check without a system install | A one-off spoken pass, still blocking the release the maintainer wants to use first. |
| Defer screen-reader verification to Phase 7 | The personal MVP keeps keyboard operation, accessible names, and non-colour review. Spoken checks wait until the workflow is useful daily. |

## Decision

On 29 November 2026 the maintainer deferred screen-reader verification to
Phase 7. Orca on Omarchy, and VoiceOver and NVDA on the later ports, are
not Phase 2 release gates. Phase 2 still requires keyboard operation, focus,
accessible names, and review that is not conveyed by colour alone.

NFR-05 is narrowed for Phase 2 to those keyboard and semantics checks.
P1-T07 screen-reader speech moves from the Phase 2 handoff to Phase 7.
The Phase 1 AT-SPI focus observations remain Phase 1 evidence.

## Consequences

- P2-08 does not wait on a spoken Orca run.
- The Phase 7 roadmap holds Orca, VoiceOver, and NVDA.
- Shipping beyond the maintainer without those checks would miss the
  postponed part of NFR-05.
- ADR-0003's original validation paragraph stays in that record. This
  decision is the one to follow for screen-reader timing.

## Validation and reconsideration

Revisit this decision before any release to someone other than the
maintainer, and before calling a platform supported for assistive use.
A superseding ADR should name the screen reader, the version, and the
flows that were spoken.
