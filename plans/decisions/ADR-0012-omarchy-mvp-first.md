# ADR-0012 — Complete the Omarchy MVP before porting to macOS and Windows

Accepted by the maintainer on 29 November 2026. Applies to NFR-01 and Phase 2.

The original roadmap tied the first release to all three platforms. Omarchy
already has native evidence for Markdown editing, live Codex sign-in and
cancellation, inline review, file creation and the isolated Responses relay.
Linux recovery, accessibility, performance and distribution still need release
evidence. The maintainer chose to finish and verify the complete workflow on
Omarchy before starting either port.

Phase 2 delivers the Linux/Omarchy MVP. The maintainer accepts it against
P2-T01–T07, including the existing power-loss durability gate for proposal
acceptance and restore. P2-07 has met its Omarchy criteria. P2-08 owns the
remaining native release acceptance.

After Linux MVP acceptance, revisit the order, owners and native environments
for macOS and Windows. Keep the shared Rust and document interfaces portable.
Each port must verify filesystem and recovery behaviour, credential storage,
provider isolation, WebView interaction, accessibility and distribution before
claiming support on that platform.

This decision supersedes the platform schedule in the records for
[proposal recovery](ADR-0002-proposals-and-recovery.md),
[the desktop and editor](ADR-0003-desktop-and-first-editor.md) and
[agent integration](ADR-0005-mediated-agent-integration.md).
The [Phase 2 plan](../phases/02-ai-document-editor/PLAN.md) tracks the Linux
acceptance criteria and their evidence.

On 29 November 2026 [ADR-0015](ADR-0015-defer-power-loss-verification.md)
supersedes the power-loss durability gate in the acceptance sentence above.
P2-08 closed without that run.

On 8 December 2026 the maintainer asked for Windows parity ahead of this
order. [ADR-0025](ADR-0025-windows-port.md) proposes that port. The macOS
port remains deferred.
