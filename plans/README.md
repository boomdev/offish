# Offish project plans

The [master plan](MASTER_PLAN.md) defines the product, requirements, architectural direction, and release sequence. Phase plans describe delivery and verification. Use the [phase plan template](templates/PHASE_PLAN_TEMPLATE.md) and [ADR template](templates/ADR_TEMPLATE.md).

**Feature work** · The [first spreadsheet draft](phases/04-spreadsheets/PLAN.md#11-progress-tracking) covers P4-01 through P4-04. The [spreadsheet follow-up](phases/04-spreadsheets/PLAN.md#12-spreadsheet-editing-and-interoperability) covers P4-05 through P4-08. Native Windows and signed-in spreadsheet checks remain open. [P3-09](phases/03-versioning-and-interoperability/PLAN.md#p3-09--markdown-commands-and-word-review-round-trips) covers Markdown commands and Word review round trips. Run the [DC-34 through DC-36 release checks](phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md#verification-and-release-rules) after feature work and before the first release.

| Location | Purpose |
| --- | --- |
| [research/](research/) | Source-backed findings, fixtures, benchmarks, and unresolved evidence. See the [Phase 0 report](research/phase-0/README.md). |
| [decisions/](decisions/) | Proposed, accepted, and superseded architecture decisions |
| [Phase 0](phases/00-research-and-architecture/PLAN.md) | Research and architecture · closed |
| [Phase 1](phases/01-core-workspace/PLAN.md) | Core workspace · closed |
| [Phase 2](phases/02-ai-document-editor/PLAN.md) | [Linux/Omarchy MVP first](decisions/ADR-0012-omarchy-mvp-first.md) · [Omarchy release tarball](decisions/ADR-0013-omarchy-release-tarball.md) · [screen readers deferred to Phase 7](decisions/ADR-0014-defer-screen-reader-verification.md) · [power-loss deferred to Phase 7](decisions/ADR-0015-defer-power-loss-verification.md) · [Linux Codex network containment](decisions/ADR-0011-linux-codex-network.md) and [generated file review](phases/02-ai-document-editor/PLAN.md#p2-09--single-file-creation-proposals) |
| [Phase 3](phases/03-versioning-and-interoperability/PLAN.md) | Versioning, [converter toolchain](decisions/ADR-0023-converter-toolchain.md), [AI Chat improvements](phases/03-versioning-and-interoperability/CHAT_FOLLOW_UP.md), [workspace AI access](phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md), [chat retention](decisions/ADR-0021-private-chat-tabs-and-follow-up.md) and [native provider sessions](phases/03-versioning-and-interoperability/AI_PROVIDER_SESSIONS.md) · draft |
| [Phase 3 document collaboration](phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md) | Codex-only delivery phases for large documents, [workspace research](decisions/ADR-0033-workspace-research.md), [native harnesses](phases/03-versioning-and-interoperability/NATIVE_HARNESSES.md), [Linux Codex workspace](decisions/ADR-0036-codex-native-workspace.md), [Linux Cursor workspace](decisions/ADR-0037-cursor-native-workspace.md), [shared provider workspace runtime](decisions/ADR-0038-shared-provider-workspace-runtime.md), [universal providers](phases/03-versioning-and-interoperability/UNIVERSAL_PROVIDERS.md), grounded review and editing |
| [Phase 4](phases/04-spreadsheets/PLAN.md) | AI-native spreadsheets · [Offish Sheet v1 specification](phases/04-spreadsheets/FORMAT.md) · [TOON and IronCalc decision](decisions/ADR-0034-spreadsheet-format.md) |
| [Phase 5](phases/05-presentations/) | AI-native presentations |
| [Phase 6](phases/06-unified-workspace/) | Unified office workspace · [multi-file Edit and recovery gate](phases/03-versioning-and-interoperability/CHAT_FOLLOW_UP.md#multi-file-edit) |
| [Phase 7](phases/07-ecosystem/) | Ecosystem and maturity |
| [Development workflow](phases/development-workflow/PLAN.md) | Codex and Cursor roles, model trials, stall supervision and verification |

Create each subsequent phase plan as its prerequisites become clear. Use master requirement IDs in phase tasks, ADRs, and acceptance evidence. Preserve IDs if requirements change and record the reason for material scope changes.
