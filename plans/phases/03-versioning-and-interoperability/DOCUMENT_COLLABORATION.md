# Phase 3 · Document collaboration

Status · DC-01 through DC-33F accepted. DC-33K and DC-33L accepted on Linux. [DC-33U](UNIVERSAL_PROVIDERS.md) closed on 26 December 2026 after Codex and Cursor passed Ask and Edit on Linux and Windows. [ADR-0039](../../decisions/ADR-0039-universal-providers.md) governs future integrations. [DC-33M Windows native workspace access](NATIVE_HARNESSES.md#dc-33m-deferred-windows-native-workspace-access) is deferred. Feature work includes the [spreadsheet slice](../04-spreadsheets/PLAN.md#6-implementation-tasks). DC-34 through DC-36 are [first release gates](#verification-and-release-rules). Current Codex session used for DC-13 onward. Model and effort switching unavailable.

Owner · Codex for analysis, implementation, tests, independent review, fixes and acceptance. No Cursor development runs or handoffs. Cursor remains an in-app provider under test.

[Phase 3](PLAN.md) · [Master requirements](../../MASTER_PLAN.md) · [Workspace access](WORKSPACE_AI_ACCESS.md) · [Provider sessions](AI_PROVIDER_SESSIONS.md)

The [native harness work](NATIVE_HARNESSES.md#implementation-evidence) runs alongside DC-34 through DC-36. Ordinary Codex and Cursor Ask and Edit use native workspace tools by default on Linux. [ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md) defines the [shared runtime refactor](NATIVE_HARNESSES.md#shared-provider-workspace-runtime) and the path to Windows qualification.

## Product outcome

Open an imported contract, ask a question without preparing excerpts, inspect the evidence, review the entire document when requested, then negotiate individual changes in the same chat. Keep accepted Markdown authoritative. A partial search must never appear as an exhaustive review.

DC-09b confirmed the original research result error. At baseline 60cbaf8f, ordinary Ask has no automatic active-file target. Explicit mentions and even the saved source of a short inline passage can hit 48 KiB before dispatch. Research has five calls, 8 KiB per result, 64 KiB total and an 8 MiB disk budget. Literal search takes the first match per file. Repeated range reads charge the whole file. Reproduce these routes separately.

## Delivery within the five-hour Codex usage window

Each **row** below is one independently testable phase. Groups are milestones only. Plan one row per fresh allowance by default. The five hours describe the account's usage window. Elapsed development time gives no reliable estimate of quota consumption. No fixed token entitlement or guarantee of uninterrupted execution is assumed.

1. Begin in a fresh Codex context with the row, relevant decisions, last evidence and focused source paths. Check the actual remaining five-hour allowance, reset and any other binding limit where available. Account for concurrent consumption. Keep readings local. Avoid parallel model calls, large transcripts and unfiltered test output.
2. DC-01 calibrates the smallest phase. Use before/after allowance changes for comparable completed phases at the same model and effort. Include analysis, implementation, checks, review and correction. Keep raw token observations separate from account percentages. Exclude samples distorted by resets or unrelated activity. Never infer remaining quota from context length.
3. Target at most **half a fresh window** for the planned work, reserving a quarter for unexpected failures and a quarter for uncertainty. These are scheduling targets. Start only when the conservative comparable cost plus reserves fits. Without a trustworthy reading or comparable sample, use the smallest testable slice first. Split uncertain rows before editing, for example by provider, parser versus integration, or negative versus positive fixtures. Give each child a suffix, its own passing check and the parent's model assignments. Keep unfinished behavior disabled.
4. Recheck after analysis and before integration. If the estimate has grown, move an independent remainder to a numbered child phase and finish verifying the current slice. Preserve mandatory checks. If interrupted, record the last passing check, outstanding work and changed paths when possible. Resume from the diff and evidence. Never count an incomplete phase as accepted.
5. Keep progress in this document by DC ID with changed paths, checks, results, open risks and next dependency. Keep quota details in local workflow records only. Use direct tracking per [workflow](../../../.codex/workflow.md). Run a separate review pass against the diff and original acceptance case before closing each row.

## Model assignments

**M** means GPT-6.3-Astra Medium. **H** means GPT-6.3-Astra High. A / I / T denotes analysis, implementation and testing including review, in order. Fixes use I and reruns use T. Use one Codex session at a time. H is reserved for bounded decisions or adversarial review. If changing effort requires a new session, carry only the row, evidence and diff references. Verify the actual model and effort before work. If unavailable, use GPT-6.2-Astra at the corresponding effort and recalibrate. Record substitutions. The model assignments concern development, independently of the model a user chooses inside Offish.

## A · First question on a large contract

AI-01, AI-02, IO-01, DOC-01, NFR-04. Run in order. Keep the existing small-file path operational. The first useful fix ships at DC-03. Enable automatic context after provider parity.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-01 | M / M / M | Add a deterministic Markdown generator and recording fake provider using existing test helpers. Record baseline latency, calls and disclosure. Characterize ordinary Ask, a short selection, an explicit mention and Edit at 48 KiB and one byte over. Identify pre-dispatch failures separately from provider errors. |
| DC-02 | H / M / M | Write the context decision and contract tests for revision-bound references, passage-only transmission, stale sources and fallback. Document precisely which parts of ADR-0027 and ADR-0009 change. Resolve conflicts before behavior changes. |
| DC-03 | M / M / H | In agent.rs and workspace/context.rs validate a selection locally and send only its range with source identity. Assert an adjacent sentinel stays out of initial requests and replay. Cover UTF-8, CRLF, duplicate selections and stale revisions. |
| DC-04 | M / M / M | Add a host reference for oversized named Markdown in place of eager text. Bind workspace root, path, revision and size. Test mixed small/large mentions, duplicate names, excluded paths and unsupported providers. Keep rollout disabled. |
| DC-05 | M / M / H | Add a bounded reference reader to workspace/research.rs. Return exact ranges, continuation and truncation metadata. Test a long single line, end-of-file, replacement, cancellation and root removal. No arbitrary path reads. |
| DC-06 | M / M / M | Connect the Codex research relay to references. A scripted turn reads a late clause from 1 MiB and answers without receiving the whole file. Test refusal, retry and budget exhaustion. |
| DC-07 | M / M / M | Connect the Cursor structured research loop to the same cases. Verify parity and no direct CLI file or shell access grant. Enable oversized mentions for qualified routes. |
| DC-08 | M / M / M | In conversation.mjs and editor.mjs show a removable active-document reference in Ask. Test tab switches, explicit overrides, removal, duplicate suppression, unsaved edits and no open file. Never silently answer from a stale saved copy. |
| DC-09 | M / M / M | Exercise synthetic DOCX import through first Ask on Omarchy with both provider fixtures. Check a late clause, a selected passage and an explicit file. Distinguish local preparation, research exhaustion and provider context errors in recovery UI. |
| DC-09a | M / M / M | Exercise two-document analysis through Codex Edit and verify a single reviewed Markdown creation. Distinguish invalid responses from transport failures. |
| DC-09b | H / H / H | Reproduce aggregate research exhaustion in Edit with a large Markdown reference and a second file. Check the reply limits, coverage and creation preview with synthetic data. Preserve approval and source integrity. |

## B · Targeted investigation and citations

AI-01, AI-02, WS-03, NFR-02, NFR-04, NFR-05. Depends on A. Run in order.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-10 | M / M / M | Extend scoped search with multiple hits per document, case handling and paged results. Test repeated terms, ignored files, multiple roots and stable continuation. Preserve workspace discovery. |
| DC-11 | M / M / M | Build an outline from existing Markdown structure with stable revision-relative spans. Test unheaded introductions, repeated headings, tables, annexes and heading-free files. |
| DC-12 | M / M / M | Expose outline, section reads and cross-reference lookup through the shared research contract. Reuse range reads. Verify both adapters, ambiguous clause numbers, cycles and missing targets. |
| DC-13 | H / M / M | Measure repeated reads and implement bounded per-turn reuse. Set explicit call, byte, memory and cancellation limits from fixtures. Test a question needing more than five operations, no-progress loops and invalidation on source change. |
| DC-14 | M / M / H | Bind answer citations to host-issued evidence IDs, revision and exact spans. Reject fabricated IDs, cross-chat references and unauthorized reads. Preserve valid provenance across reload. |
| DC-15 | M / M / M | Render keyboard-accessible citations that open and highlight the source. Verify focus return, Unicode offsets, moved or stale files and multiple citations to one file. |
| DC-15a | H / H / H | Fix the WebKitGTK abort when opening a saved passage. Exercise Read and Source with multi-page Markdown, keyboard return, revision checks and an active accessibility registry. |

## C · Whole-document review

AI-01, AI-02, NFR-03–NFR-06. Depends on B. Run in order. Keep review opt-in and separate from targeted Ask.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-16 | H / M / M | Specify review state, retention and cost bounds in an ADR. Implement deterministic section partitioning with bounded overlap. Assert full source coverage without counting overlap twice, including long tables and annexes. |
| DC-17 | M / M / M | Implement a serial review runner against a fake provider. Track pending, completed, failed and skipped spans. Validate structured responses before crediting coverage. Cap retries and stop on cancellation. |
| DC-18 | M / M / H | Persist review progress privately under chat retention rules. Test restart, retry, reset, deletion, revision changes and account isolation. Resume only eligible work. |
| DC-19 | M / M / M | Build bounded synthesis with deduplication and cross-clause checks. Preserve evidence and unresolved conflicts. A missing annex forces a partial result. Separate processing coverage from finding accuracy. |
| DC-20 | M / M / M | Wire the review runner to Codex sessions. Verify bounded batches, compaction or fresh-session fallback, interruption and no duplicate findings on retry. |
| DC-21 | M / M / M | Wire Cursor sessions to the same review suite. Verify session retirement after uncertain cancellation and bounded reconstruction. |
| DC-22 | M / M / M | Add review action, scope and provider disclosure, progress, stop, resume and omitted-section list. Verify keyboard operation and distinguish partial results from completed processing on both routes. |

## D · Provider capabilities and collaborative editing

AI-01, AI-02, CHG-01, NFR-03–NFR-06. Depends on B and C. Run in order. DC-26 and DC-29 are split into separately tested and committed phases below. Apply the five-hour usage-window checks to each lettered row. Complete all children before accepting the parent.

Keep [ADR-0029](../../decisions/ADR-0029-document-review.md) in force. Review remains read-only. Reopening a report, navigating to evidence and changing a finding’s status are local actions. Discuss sends context only when the user submits a message. Amendments use the existing proposal and acceptance flow.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-23 | H / M / M | Record provider contract decision. Separate driver, configured account and model identity behind existing bindings. Test collision, sign-out and legacy binding migration without changing credentials. |
| DC-24 | M / M / M | Declare supported tools, model options, context reporting, streaming, cancellation, resume, branching and steering for existing adapters. Test unknown capabilities and safe defaults. |
| DC-25 | M / M / M | Drive composer controls and request validation from declarations. Test unsupported options, model changes and honest degraded modes. Keep host policy authoritative. |
| DC-26a | M / M / M | Give the saved review and its findings stable identities. Resolve each quoted passage to DC-14 revision and byte spans within the credited batches. Preserve multiple sources. Test duplicate quotes, ambiguous matches, Unicode, legacy checkpoints and replacement. Never guess a location. |
| DC-26b | M / M / M | Add a persistent review entry to the originating chat. Reopen the current report after restart or switching documents without rerunning review. Show partial coverage and omissions. Add keyboard-accessible Go to source and focus return. Verify chat and account isolation, stale or moved files, replacement, reset and deletion. |
| DC-26c | M / M / M | Add Discuss to a finding and attach comments to highlighted ranges. Collect several comments in one editable prompt. Show and remove individual attachments. Test both adapters, stale evidence, draft preservation and zero disclosure before Send. |
| DC-26d | M / M / M | Add Discuss entire report. Answer follow-ups from saved findings, evidence references, coverage and unresolved issues without reattaching or resending the document. Bound context and disclose omissions. If the report cannot fit, offer an explicit narrower scope. Test prioritization, partial reports, overflow and exclusion of unrelated document text on both adapters. |
| DC-27 | H / M / H | Translate one finding into an existing revision-checked change proposal for a bounded range in a large document. Test stale base, front matter, unchanged surrounding bytes, rejection and rollback. |
| DC-28 | M / M / H | Group several non-overlapping proposals using existing review infrastructure. Verify overlap refusal, partial acceptance, concurrent edits and recovery. Preserve existing multi-file gates. |
| DC-29a | M / M / M | Let users mark each finding Open, Dismissed or Resolved and reopen it. Default to Open. Persist status per finding in the private chat. Test restart, duplicate findings, replacement, reset and deletion. Keep finding status independent of proposal acceptance, rejection and processing coverage. |
| DC-29b | M / M / M | Carry finding statuses and accepted, rejected and pending changes into follow-up discussion. After an accepted edit, preserve the original report as historical evidence. Revalidate remaining passages against the new revision before proposing changes. Block ambiguous or changed targets. Test revising only the remaining clause after restart on both adapters. |
| DC-29c | M / M / M | Run the contract workflow below with both scripted adapters. Record the saved diff, evidence, disclosures, omissions and restart results. Verify keyboard operation on Omarchy. Record separate gaps for live models and Windows. |

### Contract workflow and checkpoint before DC-30

1. Import a long synthetic DOCX contract, save the Markdown and run Review. Reopen the report from chat after restart without another provider request.
2. Ask “Which risks should I prioritize as the supplier?” Discuss one finding, navigate to the cited clause and comment on several passages. Check that the report’s coverage limits remain visible and the original document is not resent.
3. Request two amendments. Accept one, reject the other and save. Mark the first finding resolved, dismiss another and leave one open. Restart, reopen a dismissed finding and negotiate the outstanding clause.
4. Verify the saved Markdown contains only approved changes, with front matter and unrelated text intact. Confirm stale evidence cannot authorize an edit. Complete the workflow entirely in Offish.

Pause after DC-29 for a real-world user trial before starting DC-30. Record friction and decide what to correct before provider switching work. Keep private contracts out of automated tests and project records.

## E · Provider continuity and extension

AI-01, AI-02, NFR-04, NFR-06. Depends on D. Run in order.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-30 | H / M / H | Specify a portable context record and build its bounded serializer. Prioritize original objective, current question, decisions, eligible findings and source references. Exclude credentials, hidden reasoning, raw tool logs and automatic attachment copies. Test redaction and overflow. |
| DC-31 | M / M / H | Add destination preview and explicit transfer consent. Start an isolated session and revalidate references. Test decline, account changes, deleted sources and switching in both directions. No silent transfer or reuse of native handles. |
| DC-32 | M / M / M | Evaluate ACP with a local fake agent, installed OpenCode and a capability matrix. Assess tools, licensing, portability, isolation and maintenance. Defer Claude, local inference and cloud API comparisons by user request. |
| DC-33 | H / M / H | If ACP qualifies, prototype one opt-in read-only adapter behind a disabled flag. Test cancellation, unsupported actions, containment and malformed messages. Otherwise record failed criteria and a regression fixture. New production providers require separate qualification. |

### OpenCode desktop integration

Requested after the DC-33 trial. AI-01, AI-02, CHG-01 and NFR-04. Use the existing Offish host permissions and proposal workflow. Defer separate providers. Linux first.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-33A | H / M / H | Desktop provider, isolated Zen authentication, model catalog and live Ask route. Test discovery, model validation, IPC and UI selection. |
| DC-33B | H / M / H | Mediate bounded document navigation and fresh full-review batches. Test retrieval, citations, cancellation and saved reviews. |
| DC-33C | H / M / H | Review amendments, staged proposals, scoped chat persistence and consented switching. Test human acceptance and isolation. |

### Console authentication

AI-01, AI-02 and NFR-04. The requested account flow supersedes use of ambient Zen API keys and anonymous-by-default service. Maintain the Linux sandbox, distinct credentials and account-bound chat and review context.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-33D | H / M / H | Console device login, cancellation, renewal, secure storage, account controls and explicit public access. Check the installed protocol, error handling and UI. |
| DC-33E | H / M / H | Authenticated ACP, model discovery and account and organization isolation. Test installed credential import, invalidation, leaks, regression and live service behavior where authorized. |

## F · Release evidence

Depends on A–E. AI-01, AI-02, IO-01, CHG-01, NFR-02–NFR-06. Keep each route independently reproducible.

| Phase | A / I / T | Scope and passing evidence |
|---|---|---|
| DC-33F | H / H / H | AI-01, AI-02, CHG-01, NFR-04. Remove cumulative research quotas across provider routes, preserve cancellation and review, verify continuations beyond prior limits and display provider usage when available. Evaluate native read-only access against exclusions. |
| DC-33G | M / M / M | AI-01, NFR-04. Bound Cursor stdout by bytes and keep only reply metadata. Verify large referenced Ask turns, tool refusal, malformed replies and session recovery with synthetic fixtures. Track Windows runtime evidence separately. |
| DC-33H | M / M / M | Deliver explicit Cursor attachments and workspace route activity through the mediated adapter. |
| DC-33I | H / H / H | Enable native Codex workspace Ask and Edit on Linux. See [ADR-0036](../../decisions/ADR-0036-codex-native-workspace.md). |
| DC-33J | H / H / H | Enable native Cursor file tools in ordinary Linux Ask and Edit. Verify draft isolation, private file changes, citations, account-scoped follow-up and Accept or Reject. Track signed-in and Windows evidence separately. See [ADR-0037](../../decisions/ADR-0037-cursor-native-workspace.md). |
| DC-33K | H / M / H | Extract the shared native workspace lifecycle and review from Codex ownership. Preserve Linux Codex and Cursor behavior and verify both through the common path. |
| DC-33L | H / M / H | Resolve routes from capabilities and the qualified runner through the common adapter contract. Verify registration, continuity, effective disclosures and cancellation. |
| DC-33M | H / H / H | Deferred. When resumed, follow the [seven-step Windows plan](NATIVE_HARNESSES.md#dc-33m-deferred-windows-native-workspace-access). Assess Codex and Cursor separately against the [native workspace acceptance matrix](NATIVE_HARNESSES.md#acceptance-matrix) under the documented trust model. |
| DC-34 | M / M / M | Run the benchmark below on Omarchy with the signed-in Codex product provider using authorized synthetic data. Record model, build, results and gaps. |
| DC-35 | M / M / M | Repeat with the Cursor product provider and verify consented switching. Track parity gaps separately. |
| DC-36 | M / M / H | Run integrated regression and recovery checks, review containment and document rollout switches, downgrade behavior and platform gaps. Require evidence before enabling each qualified path. |

## Verification and release rules

Run DC-34, DC-35 and DC-36 in order on the first release candidate after feature work. All three must pass before release. Continue focused tests during development and repeat affected checks after fixes. The contract benchmarks assess document collaboration. Spreadsheet behavior has its own [acceptance criteria](../04-spreadsheets/PLAN.md#8-acceptance-criteria).

Generate synthetic 50 KiB, 250 KiB and 1 MiB Markdown contracts with known clause spans and a DOCX import case. Include definitions, repeated terms, conflicting exceptions, an indirect termination right, a late annex, Unicode, a long paragraph and a private excluded canary. Keep real contracts out of tests. Use scripted adapters for deterministic assertions. Live checks require an authorized account and synthetic workspace. Mark unavailable checks pending. Never send private user material for verification.

For each provider verify first Ask, explicit attachment, selection, late-clause lookup, exhaustive termination review, cited answers, proposed amendments, partial acceptance, restart and consented switching. Require every seeded termination ground and exception to be accounted for in the benchmark, every displayed citation to resolve to retrieved evidence, zero excluded canaries and zero unapproved writes. Record omissions and false positives separately from coverage. Measure first response, total latency, tool calls, bytes disclosed, memory and cancellation on the same fixtures. Compare against DC-01 and the master performance targets. A missed finding fails the benchmark even if traversal completed.

Run focused tests per row and the applicable [repository validation sequence](../../../.codex/workflow.md#validation) including Rust and editor CI for cross-layer changes. Test native interactions on Omarchy when UI changes. Track Windows evidence separately under [ADR-0025](../../decisions/ADR-0025-windows-port.md). Split newly discovered fixes into independently verified rows when necessary. Do not waive failed checks to meet a usage target.

Preserve [mediated access](../../decisions/ADR-0005-mediated-agent-integration.md), [native session ownership](../../decisions/ADR-0022-native-provider-sessions.md), [Cursor containment limits](../../decisions/ADR-0026-cursor-mediated-provider.md) and [review and recovery](../../decisions/ADR-0002-proposals-and-recovery.md). Revisit [explicit mention budgets](../../decisions/ADR-0027-explicit-file-mention-budget.md) only through DC-02. Keep small-document behavior as fallback where feasible. When retrieval is unavailable, explain the limitation without silently truncating or widening access. Defer embeddings, unrestricted filesystem tools, new document formats and automatic writes.

## DC-01 evidence · 17 December 2026

At 7c75a58, [agent tests](../../../apps/desktop/src/agent/tests.rs) register the [contract fixture and recording adapter](../../../apps/desktop/src/agent/tests/document_context.rs). Run `cargo test --locked --offline --no-default-features document_context -- --nocapture`. The test uses fresh projects and real preparation, approval and polling with a synthetic workspace research grant. It bypasses account binding and makes no live requests. Each cell below shows adapter starts and file or edit-target bytes. Prompt bytes are separate.

| Source size | Ask | Passage | File mention | Whole Edit |
|---|---|---|---|---|
| 49,152 bytes | 1 / 0 | 1 / 49,152 | 1 / 49,152 | 1 / 49,152 |
| 49,153 bytes, 50 KiB, 250 KiB and 1 MiB | 1 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

At the boundary the passage also appears in the 72-byte prompt. Plain Ask sends a 24-byte question with research available. The fake performs no retrieval. Each oversized refusal precedes dispatch and leaves history empty. A separate injected provider refusal reaches the adapter once and surfaces through polling. The original user incident remains unattributed.

One local debug run measured preparation through polling or rejection, excluding fixture and request construction. At 49,152 bytes Ask, passage, mention and Edit took 13.9, 17.4, 12.6 and 6.7 ms respectively. At 1 MiB they took 8.5, 86.8, 1.5 and 26.6 ms. These are single observations, unsuitable for latency thresholds.

Both focused tests passed. Rust formatting and diff checks passed. The full locked offline no-default-features suite passed with 249 passed and 17 ignored after rerunning with the host user bus for PDF isolation. No production paths changed. DC-02 should specify the replacement disclosure rules before changing these baseline assertions.

## DC-02 evidence · 17 December 2026

[ADR-0028](../../decisions/ADR-0028-document-context.md) defines initial disclosure, source revalidation, retrieval capability and fallback. ADR-0009 and ADR-0027 link to their staged amendments. The [context tests](../../../apps/desktop/src/agent/tests/document_context.rs) exercise existing range capture and dispatch, citation storage at the current boundary, changed access, same-size rewrites, root substitution, deletion and refusal without retrieval. The capability table models future behavior only. The DC-01 baseline remains unchanged.

All six focused tests and Rust formatting passed. The full locked offline no-default-features suite passed with 253 passed and 17 ignored. No application behavior changed. DC-03 must exercise actual inline disclosure and transcript replay on large sources, replacing the passage prediction with integration evidence. Reference issuance and per-read checks remain DC-04–05.

## DC-03 evidence · 17 December 2026

[Prompt expansion](../../../apps/desktop/src/agent.rs) keeps the inline quote, citation and revision validation. The [workspace reader](../../../apps/desktop/src/workspace/context.rs) no longer adds a source snapshot for a passage. Separate file mentions and authorized workspace reads remain independent. ADR-0028 records rollout status.

[Mixed attachments](../../../apps/desktop/src/agent/tests.rs) and [boundary and replay tests](../../../apps/desktop/src/agent/tests/document_context.rs) verify exact provider input, Unicode and CRLF, duplicate and stale selections, and citation-only prompt replay. The recorded passage now reaches the adapter once with zero attached source bytes at all five sizes through 1 MiB. The recorder emits an explicit completion event so the follow-up check uses a completed turn.

High review found no blocking issues. Its read-only environment prevented temporary fixture creation. The main Medium session verified all seven focused tests and the full Rust suite (254 passed, 17 ignored), formatting, diff checks and locked offline desktop build. No live account or user contract was used. The expanded prompt limit remains 32 KiB. DC-04 introduces host references for oversized named Markdown behind the rollout gate.

## DC-04 evidence · 17 December 2026

The [context reader](../../../apps/desktop/src/workspace/context.rs) validates oversized named Markdown using the existing bounded local snapshot. The [research grant](../../../apps/desktop/src/workspace/research.rs) binds the routed source, workspace and root identity, revision and byte size for the turn. Only a random ID, disambiguated label and byte size serialize. [Conversation preparation](../../../apps/desktop/src/agent.rs) rechecks access and revision before dispatch and counts the reference without storing its ID in history. Existing small snapshots, folder limits, whole Edit and non-Markdown caps remain. The capability switch exists only in tests. Production rejects unsupported oversized Markdown with a passage suggestion.

The [nine focused tests](../../../apps/desktop/src/agent/tests/document_context.rs) replace the predicted routing table with real preparation and fake dispatch. They cover mixed sizes, duplicate paths and root names, fresh IDs per turn, exclusions, private files, malformed text, folder scope, changed workspace or root, same-size rewrite and deletion. Formatting, diff checks, locked offline desktop build and full no-default-features Rust suite passed (256 passed, 17 ignored).

DC-05 must resolve IDs only inside the issuing grant and revalidate each bounded read. Local validation currently reads the full saved file at preparation and approval. Repeated-read performance remains for DC-13. Neither live provider receives references yet.

## DC-05 evidence · 17 December 2026

The [reader](../../../apps/desktop/src/workspace/research.rs) accepts a grant-local opaque ID and a half-open UTF-8 byte range. The reply contains id, start, end, text, next and truncated. Continue at next until the requested end. A null next means EOF. Truncated means this reply stopped before the requested end. An empty range is valid only at EOF. Offsets must preserve character and CRLF boundaries. The 8 KiB reply limit includes JSON escaping and metadata. Successful nonempty reads record source lines.

[Turn lifetime](../../../apps/desktop/src/agent.rs) and [workspace root access](../../../apps/desktop/src/workspaces.rs) expire independently of cloned directory handles. Reads check cancellation, deadline, confinement, revision and byte size. A source change or failed load retires the handle. [Six focused tests](../../../apps/desktop/src/agent/tests/document_context.rs) passed, including foreign IDs, path rejection, long lines, exact continuation, stale content, root removal and turn revocation.

High review identified two gaps. Reference preparation now refuses a set requiring more than 8 MiB for one validation each, and a 6,000-tab fixture forces truncation through JSON escaping alone. Both regressions passed. The full locked offline no-default-features Rust suite passed (262 passed, 17 ignored), as did formatting, diff checks and the desktop build. System Clippy completed with existing warnings.

DC-06 connects the Codex relay. Provider access remains disabled. Each read still charges the full file against the shared 8 MiB disk budget. At that boundary even a one-byte read consumes the full allowance. The five-call and 64 KiB aggregate limits remain. DC-13 owns reuse and budget tuning.

## DC-06 evidence · 17 December 2026

The [Codex adapter](../../../apps/desktop/src/agent/codex.rs) includes document_references only for a grant with bound documents. New threads with references declare read_document with id, start and end. The adapter skips speculative folder previews in those turns. [Range validation](../../../apps/desktop/src/workspace/research.rs) distinguishes invalid offsets from terminal failures. A range error returns a bounded unsuccessful tool reply. Codex may issue a new call within the original budget. Offish never automatically retries a refused request.

The [scripted Linux app-server peer](../../../apps/desktop/src/agent/codex/tests.rs) exercised initial input, dynamic tool discovery, a bad offset, a corrected read of the final 256 bytes of a 1 MiB synthetic contract and an answer extracted from Annex A. The initial text payload stayed under 2 KiB with no file body. [Context tests](../../../apps/desktop/src/agent/tests/document_context.rs) checked source attribution, foreign turns, path substitution, malformed arguments, duplicate calls and exhaustion.

All 17 focused tests passed. Locked offline desktop build, formatting and diff checks passed. System Clippy completed with existing warnings. The first suite run encountered an active turn in the offline history cap test during concurrent build work. That test passed in isolation and the full no-default-features rerun passed (264 passed, 17 ignored). No history code changed.

No live account or external model was used for the fixture. The test gate remains closed in production. DC-07 must check tool availability before qualifying resumed Codex sessions, especially threads originally started without read_document. The scripted turn covers a fresh thread only.

## DC-07 evidence · 17 December 2026

[Workspace preparation](../../../apps/desktop/src/agent.rs) now permits large named Markdown references for Codex and Cursor when workspace research is authorized. [Cursor](../../../apps/desktop/src/agent/cursor.rs) parses typed research requests and supplies current descriptors. [Codex](../../../apps/desktop/src/agent/codex.rs) registers the reader on new native research threads. A [private capability marker](../../../apps/desktop/src/agent/session_state.rs) distinguishes older threads. Both use the [shared reader](../../../apps/desktop/src/workspace/research.rs). See [ADR-0028](../../decisions/ADR-0028-document-context.md), the workspace access plan and README for rollout and limitations.

The [Linux Cursor fixture](../../../apps/desktop/src/agent/tests/document_context.rs) ran the production workspace send through bubblewrap with a scripted CLI. It read the final 256 bytes of a 1 MiB contract after correcting a bad range. It verified the workspace was inaccessible and CLI permissions denied direct reads, writes, shell and MCP. A direct tool attempt, extra path arguments, a foreign ID and exhausted calls failed. Legacy Codex chats retained passage support.

The installed Codex 0.177.1 experimental schema has dynamicTools on thread/start only. The [native restart test](../../../apps/desktop/src/agent/codex/tests.rs) passed with the installed app-server and synthetic local Responses relay. A thread created without a document resumed and read the last 16 bytes of a 1 MiB file through read_document. Reproduce with `cargo test --locked --offline --no-default-features --lib native_app_server_researches_after_resume_through_the_local_relay -- --ignored`.

All 19 focused tests and the full no-default-features suite passed (266 passed, 17 ignored, including the separately exercised restart test). The locked offline desktop build, formatting and diff checks passed. System Clippy completed with existing warnings. No live model or Windows runtime was tested. Windows Cursor still has the filesystem limitations in ADR-0026. DC-08 adds automatic removable context. Until then use an explicit file mention.

## DC-08 evidence · 17 December 2026

[Conversation](../../../apps/desktop/conversation.mjs), [editor](../../../apps/desktop/editor.mjs) and [styles](../../../apps/desktop/web/offish.css) show a removable Reading label for ordinary Codex and Cursor Ask. Explicit attachments take precedence. Removal is local to the path and in-memory chat. The README and [ADR-0028](../../decisions/ADR-0028-document-context.md) describe disclosure and continued workspace research.

[Preparation](../../../apps/desktop/src/agent.rs) and [context collection](../../../apps/desktop/src/workspace/context.rs) validate the editor revision against the actual bytes and recheck before dispatch. [Document tests](../../../apps/desktop/src/agent/tests/document_context.rs) cover 49,152 and 49,153 bytes, changed files before preparation and dispatch, and invalid combinations. The [Codex fixture](../../../apps/desktop/src/agent/codex/tests.rs) keeps its explicit mention. [UI tests](../../../apps/desktop/tests/conversation.test.mjs) cover no tab, switching, dirty files, overrides, duplicate prevention, removal, reset and changed retry context.

The clean npm install and bundle passed, with 103 JavaScript tests passing. A headless Chromium smoke check with mocked desktop calls exercised two 50,000-byte Markdown tabs, a real CodeMirror edit, blocked submission, switching and removal. The locked offline Rust suite passed with 269 tests and 17 ignored. The desktop build, formatting and diff checks passed. System Clippy completed with existing warnings.

No live provider or native DOCX import was exercised in this phase. DC-09 covers the imported contract through first Ask on Omarchy and recovery messages. The existing bounded research limits still apply.

## DC-09b evidence · 24 December 2026

The original path reproduced “The research result budget is exhausted” with a synthetic 63,921-byte Markdown contract, a 7,853-byte comment file and one new report. The initial 64 KiB aggregate includes escaping and metadata. The maintainer chose full explicit Codex attachments where they fit. [ADR-0028](../../decisions/ADR-0028-document-context.md#dc-09b--explicit-codex-attachments) records the disclosure change. Ordinary workspace research still permits relevant reads in all added roots under the existing limits.

In agent.rs and agent/codex.rs, reuse the text validated at dispatch. Send each eligible document in full or retain its reference alone. The tests in agent/tests/document_context.rs and agent/codex/tests.rs verify automatic Ask and provider isolation, escaped input size, mixed attachments, full contract delivery, a separate comments read and a creation preview. Neither source changed and the destination remained absent. The native Linux Codex 0.177.1 test forwarded a 252,028-byte synthetic attachment intact to a local relay and returned a creation proposal. The existing native restart and document retrieval test also passed.

Accepted after review with GPT-6.3-Astra High. The offline Rust suite passed 317 tests with 26 ignored after rerunning with the host user bus for two PDF checks. The two native tests above ran separately. All 127 JavaScript tests passed serially. Formatting, diff check, locked desktop check and build passed. System Clippy retained the existing warnings. No live model or Windows runtime was tested. Model context and session history can still limit delivery. DC-34 remains next.

## DC-09a evidence · 21 December 2026

The signed-in Linux Edit test reproduced a closed App Server connection twice with two 55,000-byte synthetic Markdown contracts. The host issued a 13-request document budget and both standalone launchers accepted only 1 and 6. The launchers now share the parser in `agent/codex/relay/limits.rs`, tracked by `build.rs`. The relay test checks each host policy against that parser. The Codex transport reports premature EOF separately.

With Codex CLI 0.177.1 and gpt-6.1-terra medium, `signed_in_codex_two_document_creation` in `agent/tests/document_context.rs` passed in 17.35 seconds. The creation preview contained both notice periods, both sources matched their original bytes and the destination remained absent before acceptance. The locked offline Rust suite passed 314 tests with 25 ignored. Formatting, diff checks and the native debug build passed. Windows runtime and the separate retry with zero recorded references remain unverified. DC-34 remains next.

## DC-09 evidence · 17 December 2026

On Omarchy, the [first Ask integration test](../../../apps/desktop/src/agent/tests/document_context.rs) generated a [synthetic DOCX](../../../apps/desktop/src/docx.rs) and ran the isolated Pandoc 3.11 importer for each fresh workspace and empty chat. The resulting review/contract.md was 85,069 bytes. Both the [scripted Codex app-server peer](../../../apps/desktop/src/agent/codex/tests.rs) and the sandboxed Cursor CLI fixture answered “Give 30 days’ notice.” for automatic context, an explicit mention and a passage. The first two routes retrieved the final 256 bytes with source attribution. The passage disclosed the quote without the adjacent clause or a document reference. The source and derivative remained unchanged. The first fixture run assumed every Codex turn had a retrieval tool. Moving that assertion to reference turns fixed the passage case. All six cases passed on rerun.

Reproduce with `cargo test --locked --offline --no-default-features --lib imported_docx_first_ask -- --ignored --nocapture`. The test requires the host user bus, isolated converter and bubblewrap. Codex uses test preparation and the actual protocol transport. Cursor uses workspace send with synthetic credentials. These peers know where to look. Live model search quality and the original contract failure remain unverified.

[Conversation](../../../apps/desktop/conversation.mjs) preserves the draft and identifies preparation failures. [Research](../../../apps/desktop/src/workspace/research.rs) reports incomplete coverage and a narrower next step. [Codex](../../../apps/desktop/src/agent/codex.rs) and [Cursor](../../../apps/desktop/src/agent/cursor.rs) use [shared diagnostics](../../../apps/desktop/src/agent.rs) for recognized model context failures. Unrecognized provider errors retain their existing handling. See the README and [UI tests](../../../apps/desktop/tests/conversation.test.mjs).

The bundled editor displayed all three recovery states in WebKitGTK on a nested headless Wayland display with mocked desktop calls. This check used DOM interaction separately from the Rust import test. The accessibility bus was unavailable. Clean npm install, bundle, 104 JavaScript tests, locked offline desktop build, formatting and diff checks passed. The full no-default-features Rust suite passed with 271 passed and 18 ignored, including the separately exercised import test. System Clippy completed with the same warnings as DC-08. DC-10 starts repeated-match and paged search.

## DC-10 evidence · 17 December 2026

[Scoped search](../../../apps/desktop/src/workspace/research.rs) walks roots and sorted directory entries under the existing access rules. [Search pages](../../../apps/desktop/src/workspace/research/pages.rs) return non-overlapping literal occurrences, including repeats on one line. Each content hit carries a line, zero-based UTF-8 byte position and bounded context. Case-sensitive matching remains the default. Set case_sensitive to false for Unicode simple case folding. Path-only hits are labelled. Routed folder queries still list the directory.

Each page contains up to eight hits within 8 KiB. A single-use cursor binds the query and case setting to the grant. Offish checks the paths, identities and contents scanned through the first omitted hit’s file on continuation. An invalid or shifted cursor fails before publishing results. Unvisited files can still change. No file body is retained for paging. Each page consumes a call and repeated scans count against disk and visit limits. See the README for partial coverage and older Codex chat limitations. DC-13 will measure reuse.

The [Codex](../../../apps/desktop/src/agent/codex.rs) and [Cursor](../../../apps/desktop/src/agent/cursor.rs) adapters share the request format. [Search tests](../../../apps/desktop/src/agent/tests/search_pages.rs) cover same-line hits, CRLF, long Unicode lines, literal punctuation, case, multiple roots, ignored content, byte and call limits, exact page boundaries, strict arguments and stale or foreign cursors. The [Cursor fixture](../../../apps/desktop/src/agent/tests.rs) read the ninth occurrence from a second root and retained path discovery and edit review. The [native Codex test](../../../apps/desktop/src/agent/codex/tests.rs) exercised two pages in code mode through the installed app-server and a local synthetic relay, then resumed the session. Reproduce with `cargo test --locked --offline --no-default-features --lib native_app_server_researches_after_resume_through_the_local_relay -- --ignored`.

Ten focused tests passed. The full locked offline no-default-features Rust suite passed with 276 passed and 18 ignored, including the separately exercised native Codex test. All 104 JavaScript tests, the locked offline desktop build, formatting and diff checks passed. System Clippy reported the same warnings as DC-09. No live model or Windows runtime was exercised. DC-11 adds the Markdown outline.

## DC-11 evidence · 17 December 2026

The [Markdown outline](../../../apps/desktop/src/markdown/outline.rs) uses the existing pulldown-cmark offset iterator, [source map and front matter rules](../../../apps/desktop/src/markdown.rs). [Saved documents](../../../apps/desktop/src/workspace.rs) supply the host revision. Lookup requires the same revision and an exact section start. These are local coordinates. The caller must still check workspace authority and the saved revision before a read.

Each section has a disjoint UTF-8 byte span through the next heading, plus a subtree span including its children. Together the disjoint spans cover the source body once, excluding the BOM and fenced front matter. An introduction or a nonempty heading-free document has an unnamed section. Leading blank lines stay with the first heading. Empty and metadata-only files have no sections. Top-level ATX and Setext headings define boundaries. Titles can repeat. Annexes use the same heading rules. Quoted and listed headings, fenced examples and HTML comments do not split the surrounding section. Top-level pipe tables keep their original spans. Outlining a table does not grant Simple mode editing access.

[Markdown tests](../../../apps/desktop/tests/markdown.rs) cover duplicate headings, skipped levels, inline formatting, Unicode, CRLF, exact source coverage, a heading-free body over 1 MiB and tables before and after a code fence. [Workspace tests](../../../apps/desktop/tests/workspace.rs) reject stale positions after a same-length rewrite and reject invalid text. The [isolated Pandoc test](../../../apps/desktop/src/docx.rs) verified the imported heading and its table on Omarchy. The first sandbox run skipped conversion due to unavailable systemd access. The host rerun executed it successfully.

The full locked offline Rust suite passed with 280 passed and 18 ignored. Formatting, diff checks and the desktop build passed. System Clippy reported the same warnings as DC-10. During the build, an existing CodeMirror preview test observed only two of five list markers. All 12 preview tests passed in isolation and all 104 JavaScript tests passed twice after the build. No JavaScript changed.

The outline requires valid source-map coordinates. Mixed and standalone CR line endings remain unsupported for this operation. No provider received an outline in this phase. DC-12 connects outline, section reads and cross-reference lookup to mediated research.

## DC-12 evidence · 17 December 2026

The [shared request types and heading lookup](../../../apps/desktop/src/workspace/research/sections.rs) expose `document_outline`, `lookup_reference` and `read_section` to both providers for authorized large Markdown references. The [range reader](../../../apps/desktop/src/workspace/research.rs) stops at the next heading, including a child heading. Lookup follows one reference at a time and reports cycles when the provider supplies the visited section starts. Plain paragraph labels still require text search. See [ADR-0028](../../decisions/ADR-0028-document-context.md) for paging, access checks and older chat compatibility.

The [section tests](../../../apps/desktop/src/agent/tests/document_context/sections.rs) cover ambiguous numbers across pages, missing targets, cycles, Unicode continuation, table counts, malformed requests, changed files and revoked access. The [Cursor fixture](../../../apps/desktop/src/agent/tests/document_context.rs) located and read a late annex. The [installed Codex app-server](../../../apps/desktop/src/agent/codex/tests.rs) used all three operations after resuming a chat through a local synthetic relay. The isolated Pandoc regression passed all six combinations of first question, passage and explicit mention across both adapters.

The focused run passed 33 tests. The full locked offline Rust suite without default features passed 285 tests with 18 ignored. The native relay and Pandoc regressions above ran separately. All 104 JavaScript tests, the desktop build, formatting and diff checks passed. System Clippy reported the same warnings as DC-11. No live model or Windows runtime was exercised.

Each operation still charges the full file against the shared 8 MiB disk allowance. A turn can run out of bytes or reach five calls before checking every reference. DC-13 will measure repeated reads and test bounded reuse, cancellation, invalidation and questions requiring more than five operations.

## DC-13 evidence · 18 December 2026

workspace/research.rs and agent/cursor.rs allow twelve calls with document references and five otherwise. Eight one-byte reads of an 8 MiB fixture now fit the original 8 MiB disk cap instead of requiring 64 MiB. Keep one snapshot up to 8 MiB, recheck scope, identity, size and timestamps, check cancellation every 64 KiB during loading and cap identical ranges at four. Result limits remain 8 KiB and 64 KiB aggregate. Metadata checks cannot detect changes invisible to filesystem timestamps. The document_context and search_pages suites passed 32 tests including cancellation, replacement and repeated calls. DC-14 binds evidence.

## DC-14 evidence · 18 December 2026

workspace/research.rs issues identifiers for nonempty document and section reads, bound to the random turn reference, call, revision and returned byte span. agent.rs resolves markers against that grant before saving the message. Invalid IDs are marked unverified. Discovery and legacy line sources remain informational. 33 document_context and search_pages tests passed including serialization, unauthorized attempts and foreign citations. DC-15 provides navigation.

## DC-15 evidence · 18 December 2026

conversation.mjs and editor.mjs render native buttons, check saved revision and current buffer, and map UTF-8 bytes to CodeMirror offsets. Escape returns focus to the originating button. 106 JavaScript tests passed including citations.test.mjs for Unicode, CRLF, moved revisions and distinct button targets. Native focus behavior awaits interactive testing. DC-16 starts opt-in review.

## DC-15a evidence · 24 December 2026

Two WebKitGTK 2.54.3 renderer aborts followed citation navigation after a completed Cursor answer. A local replay using anonymized Markdown layout and the same nine byte ranges reproduced SIGABRT with matching WebKit frames 3 through 8. Public debug symbols were unavailable. Selecting the passage in Source view avoided the abort. A single caret in Preview also survived but lost the highlight.

Markdown citations now switch to Source before selecting the passage and stay there until the user switches back. The editor checks the saved revision and current buffer, keeps plain-text references read-only and accounts for the leading BOM when mapping byte offsets. Escape from the editor returns to the originating button. Replaying all nine buttons, including the final range twice, verified selection, Escape and the return to Preview with AT-SPI enabled. No provider requests were made.

The [Linux native regression](check-citation-navigation.py) uses the bundled editor, synthetic Markdown and mocked desktop IPC. It creates a private runtime directory before starting D-Bus, the compositor and the accessibility registry. Run it with Python after building the frontend. The native regression, 129 JavaScript tests, 323 offline Rust tests, frontend and desktop builds, formatting and whitespace checks passed. The Rust suite skipped 26 opt-in checks. Windows was not tested.

## DC-16 evidence · 18 December 2026

ADR-0029 and agent/document_review.rs define disclosure, cost, retention and deterministic partitioning. The exact_partition test passed for Unicode, CRLF, front matter, a long table, an annex and rejected sizes. Overlap is context only. DC-17 implements serial processing.

## DC-17 evidence · 18 December 2026

agent/document_review.rs reserves an attempt before dispatch, verifies batch identity, output bounds and quotes within the core, and checks cancellation before and after the provider. Both document_review tests passed including malformed responses, two-attempt exhaustion, cancellation and serial continuation. DC-18 persists reservations.

## DC-18 evidence · 18 December 2026

workspace/context/history.rs keeps one optional review in the locked catalog and compares prior state and generation on writes. Resume requires the same account digest, roots, provider, path, revision and partition. Four tests passed including agent/tests.rs restart, retry, stale writer, reset, deletion and isolation cases. DC-19 synthesizes the stored findings.

## DC-19 evidence · 18 December 2026

agent/document_review.rs deduplicates identical findings with batch provenance, preserves different interpretations of the same quote and checks up to 32 targets against workspace/research/sections.rs. Four review tests passed. A missing annex yields partial results even with full processing. This heuristic checks references and possible conflicts, without guaranteeing semantic accuracy. DC-20 connects the first provider.

## DC-20 evidence · 18 December 2026

agent/document_review/transport.rs uses the chat lease, account binding and fresh Ask sessions with only preceding context and core text. No research or edit access. The ordinary Codex relay test passed twice within one test using the installed app-server and synthetic replies, without preceding session data. The review and relay suites passed 19 tests with two opt-in tests ignored. Also corrected a transport cap found during integration in agent/codex/relay.rs. Targeted document research can use 12 calls plus a final answer. Ordinary review remains one relay request per batch. DC-21 adds Cursor.

## DC-21 evidence · 18 December 2026

agent/document_review/transport.rs requires a verified Cursor subject, uses disposable storage and waits for worker shutdown. No provider handle can be reused after uncertain cancellation. Six tests passed including agent/tests/document_context.rs through the sandboxed CLI fixture. It interrupted the first request, resumed both batches, checked core and overlap limits and verified that repeated findings retained both sources. DC-22 adds user controls.

## DC-22 evidence · 18 December 2026

The desktop Review dialog in document-review.mjs, conversation.mjs and web/index.html uses src/main.rs commands for inspection, one batch and cancellation. The disclosure identifies the destination, default model, full source scope, maximum requests and replacement of prior progress. Results separate processed bytes from omissions, unresolved references and possible conflicts. See README and ADR-0029.

All 110 JavaScript tests and 291 Rust tests passed with 19 Rust tests ignored. Separate opt-in checks passed for the installed Codex app-server with a synthetic relay and the six Pandoc import cases. The Cursor interruption fixture ran in the regular suite. Clean npm installation, editor bundle, Rust formatting, check, locked offline build and diff checks passed. System Clippy matched the existing warnings. A native Omarchy WebKitGTK smoke test using synthetic IPC and keyboard input found a duplicate proposal control ID. After correction it passed citation opening, Escape focus return, review on both provider selections and partial versus complete processing. tests/document-review.test.mjs covers consent, stop, resume, focus and unique IDs. Windows and live model accuracy remain untested. DC-23 is next.

## DC-23 evidence · 18 December 2026

[ADR-0030](../../decisions/ADR-0030-provider-contract.md), agent/provider.rs, agent.rs and workspace/context/history.rs separate the driver, configured subject, session route and model settings. Existing credential and ledger formats are unchanged. Colliding literal subjects and Cursor fallback receive a distinct context key and may start fresh. Eight focused tests passed for identity, sign-out transitions, workspace and account isolation, legacy Cursor migration, unknown identity, PDF dispatch and session lifecycle. Sign-out was simulated locally. DC-24 declares capabilities.

## DC-24 evidence · 18 December 2026

agent/provider.rs now describes the six mediated research tools, model controls, image input, streaming, cancellation, resume, context reporting, branching and steering for each adapter. Driver ceilings narrow per-model advertisements. Both agent/codex.rs and agent/cursor.rs return the same catalog schema. Five focused tests passed including unknown options, offline defaults, account visibility, image support and Cursor ordering. Declared resume support remains subject to session eligibility. DC-25 consumes the declarations.

## DC-25 evidence · 18 December 2026

conversation.mjs filters driver and model options, drops stale responses, clears incompatible controls and explains default-model fallback. agent/provider.rs, agent.rs and workspace/context/history.rs validate requests and saved options. agent/cursor.rs verifies explicit model membership before sending content. This extra lookup may add latency. ADR-0030 supersedes the older Cursor bracket override exception in ADR-0026. The review default is unchanged.

The first full run exposed a legacy fixture passing an encoded binding as a raw subject. Restored its historical hash path and added a separate literal-prefix isolation test. The final locked offline Rust suite passed 296 tests with 19 ignored. Three additional opt-in tests passed for imported DOCX and the installed Codex app-server with a local synthetic relay. The sandboxed Cursor fixture checked listed and unavailable models. All 114 JavaScript tests passed, including unavailable catalogs, stale replies across drivers, changing options and legacy overrides. The isolated Omarchy WebKitGTK test verified both selectors with synthetic catalogs and left the desktop accessibility socket unchanged. Clean npm install, bundle, formatting, diff, cargo check and desktop build passed. System Clippy matched DC-22 warnings. Live accounts and Windows remain unverified. Next is DC-26a.

## DC-26a evidence · 18 December 2026

agent/document_review.rs and its transport preserve a revision-bound summary with each reservation and completion. Random review identities distinguish replacements. Legacy identity derives from saved metadata. Six document_review tests passed including overlapping matches, multiple batches, Unicode, restart and replacement. Ambiguous quotes stay unlinked.

## DC-26b evidence · 18 December 2026

Chat summaries and the saved_document_review command in main.rs use the original account, provider, chat and workspace. The saved dialog works without the active document, blocks navigation on changed revisions and reuses editor focus return. Seven Rust and 31 focused JavaScript tests passed including moved files, chat isolation, historical results and local reopening.

## DC-26c evidence · 18 December 2026

The composer and review dialog collect up to eight finding comments alongside the existing inline selection pills. agent/document_review/discussion.rs checks identity, revision and grant scope, and supplies only selected data on Send. Nine focused Rust and 25 conversation tests passed including both driver selections, fabricated IDs, replacement, passage-only disclosure, removal and draft recovery. Provider transport checks follow in DC-29c.

## DC-26d evidence · 18 December 2026

Nine focused Rust tests and 30 conversation and review UI tests passed. Both provider routes exercised with saved fixtures including unresolved references, excluded text and oversize refusal.

## DC-27 evidence · 18 December 2026

Three collaboration tests and 30 conversation and review UI tests passed. A large UTF-8 fixture verifies protected front matter, unchanged bytes on discard, stale staging refusal, save and checkpoint restoration.

## DC-28 evidence · 18 December 2026

18 Rust collaboration and proposal tests and 30 JS tests passed. Reversed selections map to source order. Overlap, malformed replies, stale staging and concurrent writes fail closed. Partial acceptance relocates the remaining hunk and checkpoints restore exact bytes. Existing multi-file gates unchanged.

## DC-29a evidence · 18 December 2026

12 Rust and 31 JS tests passed including duplicate findings, reload and resynthesis, reopening, replacement, reset, deletion, and failed status writes. Status changes use the original account and a chat lease.

## DC-29b evidence · 18 December 2026

13 focused Rust and 31 UI tests passed. Both scripted provider routes reconstructed the chat for each turn, tracked pending, accepted and rejected hunks, then staged only the relocated second clause. Stale drafts, missing quotes and duplicate matches were blocked. Historical navigation stays disabled for original offsets. Pending records describe decisions, not recoverable unsaved preview contents.

## DC-29c evidence · 18 December 2026

apps/desktop/src/agent/tests/document_context/collaboration.rs runs the synthetic DOCX workflow using both provider routes. Offish imported and saved 85,102 bytes of Markdown including synthetic front matter. Each review read six batches with up to 512 overlap bytes per boundary. All six completed, with zero skipped batches, three seeded findings and one unresolved Annex A reference. The scripted replies produced no extra findings. This tests processing and disclosure, and says nothing about live model recall.

Reconstructing the chat from storage restored the same report, revisions and byte evidence without another provider batch. The supplier question used the saved report. The single-finding and two-passage turns used the selected evidence, comments and explicit excerpts. The provider fixtures checked for the absence of unrelated delivery text and front matter in those requests. Review context is limited to 32 KiB. Existing provider session history may still be available to the provider.

The only saved change was “Give 30 days’ notice.” to “Give 60 days’ notice.” The rejected adjacent clause, unrelated bytes, front matter and source DOCX matched exactly. Reopening restored the resolved, dismissed and open findings. After reopening the dismissed finding, the next proposal targeted only that clause. Pending, rejected and accepted decisions remain distinct from finding status. Additional tests cover changed and ambiguous quotes, legacy reports without stored finding IDs, and grouped replacement transport through the installed Codex app-server with a synthetic local relay and a sandboxed Cursor fixture CLI.

The isolated WebKitGTK keyboard run on Omarchy used simulated host replies. It checked opening Saved review, changing status, returning focus with Escape, navigating to source and back, and drafting an amendment. The desktop accessibility socket was unchanged. During review we exposed the source path and exact quote in each draft, suppressed conflicting edit targets and kept the attachment mode fixed until removal. Adding another amendment still requires reopening Saved review.

Clean npm install and bundle, 117 JavaScript tests, formatting, diff checks, 305 regular Rust tests with 21 ignored, five explicit integration checks, cargo check and the desktop build passed. System Clippy completed with the DC-25 warning counts. Live accounts and Windows remain unverified. Restart coverage reconstructs chat and storage handles, without an interactive app relaunch. The real-world trial is next. Record friction without private document content before DC-30.

### DC-29 trial correction · 18 December 2026

Saved review stretched to the full height of the chat and narrowed the transcript. The button now occupies a normal list entry after the latest message and scrolls with the history. The entry also works in a chat containing only a review. All 117 JavaScript tests and the desktop build passed. Isolated Omarchy WebKitGTK checks with synthetic host replies verified compact height, scrolling and keyboard access with zero and 50 messages.

### DC-29 trial correction · Review actions and current passages · 18 December 2026

Open appears directly below the original quote. Saved reports resolve unchanged unique passages at the current revision. For an accepted amendment, Offish identifies the replacement from its saved checkpoint and the verified result of the edit, including a subsequent checkpoint when available. It keeps the original evidence intact and disables Open when the location cannot be verified. Expired checkpoints, later manual edits, repeated passages and deletions can prevent navigation. The report explains the personal status checklist and hides internal batch numbers.

Amend prepares a draft with optional instructions. Send uses a default request to address the selected findings and respect the document’s terminology and style when the prompt is blank. A compact × removes an attachment. The Omarchy WebKitGTK fixture verified button placement, full-width comment space, keyboard navigation and explicit Send without extra instructions. It caught an uninitialized provider state in reopened chats, now covered by a regression test. The synthetic host captured the request without contacting a live model.

Passed 118 JavaScript tests, 305 regular Rust tests with 21 ignored, and five opt-in integration checks. Formatting, diff, bundle, check and native build passed. System Clippy completed with the existing warning counts. Windows and live models remain unverified. DC-30 remains paused.

### DC-29 trial correction · Hide and restore findings · 18 December 2026

Hide replaces the status selector. Hidden findings are saved with the private report and can be inspected in a collapsed section at the bottom. Restore returns them to their original order. Previous Dismissed and Resolved entries appear there too. Discuss entire report still includes hidden findings, as disclosed alongside the button. Visibility changes do not edit the document or affect proposal decisions.

The isolated Omarchy WebKitGTK keyboard check verified hiding the only finding, reopening, expanding the hidden section, restoring, navigating and preparing an amendment. The suite passed 119 JavaScript tests, 305 regular Rust tests with 21 ignored, and five opt-in integrations. Formatting, diff, bundle, check and native build passed. System Clippy retained the existing warning counts. DC-30 remains paused.

### DC-29 trial correction · Attachment scrollbar clearance · 18 December 2026

The review attachment container in web/offish.css reserves 1rem on the scrollbar side for the ×, wrapped text and comment field. In isolated WebKitGTK on Omarchy, a long finding forced vertical scrolling. A virtual pointer click on × removed the attachment without sending. All 119 JavaScript tests and the desktop build passed.

## DC-30 evidence · 18 December 2026

ADR-0031 and agent/transfer.rs specify the 12 KiB record. Three focused Rust tests passed for credential and tool-log screening, Unicode, whole-entry overflow, priority, private revisions, hidden notes and excluded quotations. The module stays test-only until the DC-31 consent flow is connected. Pattern matching cannot identify every sensitive phrase.

## DC-31 evidence · 18 December 2026

The conversation UI offers Cancel, Send question only and Send with context on a text-only Ask after changing provider. Explicit attachments and edits stay on their ordinary paths. The host checks a single-use preview against both accounts, model settings, chat history and current references. The destination starts a fresh generation without automatic documents, research, previous working decisions or native handles. Local history remains visible. Review the outgoing text for sensitive prose before sharing.

Tests in agent/tests/document_context/collaboration.rs and tests/conversation.test.mjs cover both directions with synthetic providers, cancellation, draft retention, changed accounts, missing sources, changed questions, isolated sessions and an occupied destination. An isolated WebKitGTK keyboard check with simulated IPC passed for Escape and Enter. Passed 309 regular Rust tests with 21 ignored, five additional opt-in integrations and 121 JavaScript tests. The occupied destination assertion also passed a focused rerun. Formatting, diff, bundle, check and native build passed. System Clippy completed with 50 library and 70 test warnings. Live accounts and Windows remain unverified. Trial provider switching before DC-32.

## DC-32 evidence · 18 December 2026

User confirmed the provider switching trial passed. [ADR-0032](../../decisions/ADR-0032-opencode-acp.md) records the capability matrix and prototype decision. The opt-in Rust ACP client in apps/desktop/src/agent/acp.rs passed both the local Python fake and installed OpenCode 2.5.1 probes. Verified an attempted write fails on the read-only work mount. Reproduce on Linux with `cargo test --locked --offline --no-default-features --features acp-prototype --lib agent::acp -- --include-ignored`. Requires bubblewrap, system Python and OpenCode. No live model or Windows checks.

## DC-33 evidence · 18 December 2026

The disabled Linux feature acp-prototype implements a read-only Offish Adapter. [ADR-0032](../../decisions/ADR-0032-opencode-acp.md) records limits, reproduction and remaining qualification. Seven focused tests passed including malformed and oversized frames, wrong sessions, unexpected actions, cancellation, read-only containment, Edit rejection, catalog discovery and a synthetic Ask through Offish preparation, approval, installed OpenCode 2.5.1 and polling. The private loopback endpoint checked the question and approved passage and excluded a path and private canary. OpenCode also used the prompt for title generation. No document changes or proposals.

Passed 309 regular Rust tests with 21 ignored, formatting, diff checks, feature-enabled desktop check and default native build. System Clippy retained 50 library and 70 test warnings. No UI changes. No external model, credentials or Windows tests. DC-34 remains the signed-in Codex benchmark.

## DC-33A evidence · 18 December 2026

Added OpenCode selection, key-scoped chat identity, isolated model discovery, explicit model validation and live Ask. Public synthetic arithmetic reached Zen and returned HTTP 429 for the free usage limit. No paid or personal data checks. Added a sanitized limit message. Seven focused Rust checks, 122 JavaScript tests, bundle, formatting, desktop check, diff and isolated WebKitGTK keyboard send with simulated IPC passed. See ADR-0032 for authentication and network boundaries.

## DC-33B evidence · 18 December 2026

Enabled active Markdown, bounded host research, discussion and fresh review batches. A scripted ACP peer requested a late range of a 52 KiB agreement via a document reference, produced a source and completed a multi-batch review. The saved report was restricted to the original identity. Eight focused Rust checks, 122 JavaScript tests including active-document and review controls, formatting, bundle, desktop check and diff passed. Real Zen review quality remains unverified.

## DC-33C evidence · 18 December 2026

OpenCode shares Offish’s validated proposal conversion. The installed CLI with a synthetic loopback model produced two amendments, left the file unchanged before approval and applied only the selected hunk. Reopening preserved chat and review history. Different identities had no automatic replay. All six transfer directions passed simulated consent, isolation and change checks. Public Zen returned 429 during DC-33A. Paid accounts, live answer quality and Windows remain unverified. README covers launch and selection.

Passed ten focused Rust checks, 309 regular Rust tests with 21 ignored, five existing opt-in integrations and 126 JavaScript tests. The isolated Linux WebKitGTK keyboard check with simulated IPC verified dropdown selection, model disclosure in Review and Ask dispatch. Formatting, diff, bundle, check and native build passed. System Clippy retained 50 library and 70 test warnings. DC-34 remains the signed-in Codex benchmark.

## DC-33D evidence · 18 December 2026

Added OpenCode Console device authorization, renewal, dedicated Linux secret entry, reconnection, disconnect and session-only public controls. Live Console returned a device code and the expected pending response. Three focused Rust checks passed, plus a separate isolated GNOME Keyring round trip in a temporary D-Bus session. Passed 127 JS checks, editor build, desktop check, formatting and diff checks. WebKitGTK with synthetic IPC verified the login code, Escape, approval, model selection, Review and Ask. Account-backed dispatch remains blocked until DC-33E. No human authorization or paid requests.

## DC-33E evidence · 18 December 2026

Bound Zen discovery and ACP sessions to the selected Console account and organization. The installed OpenCode 2.5.1 CLI imported a synthetic credential, listed additional models and returned to the public catalog in a fresh sandbox. An isolated GNOME Keyring test verified simulated renewal, reopening in a new process, failed renewal and disconnect. Live verification ended at the pending device challenge. Signed-in catalog access, real token renewal and paid inference remain unverified.

Passed 15 focused Rust checks, 313 regular Rust tests with 24 ignored, five opt-in integrations and 127 JavaScript tests. Formatting, diff, editor bundle, desktop check and native build passed. System Clippy retained 50 library and 70 test warnings.

### DC-33E follow-up · Zen free usage limits

The free-limit response previously suggested signing in even with a Console credential. Model settings now show Console or public access, and quota messages distinguish them. When OpenCode starts on another default, Offish explicitly selects the requested advertised model through ACP and checks confirmation before prompting.

OpenCode 2.5.1 sent a synthetic bearer token and the requested deepseek-v4.1-flash-free model to an isolated loopback endpoint. No live account or quota was tested. All 15 focused Rust checks passed. All 127 JavaScript checks passed serially after one unrelated table preview assertion failed in the concurrent run. Bundle, native build, formatting and diff checks passed.

## DC-33F evidence · 24 December 2026

Accepted for workspace Ask and Edit under [ADR-0033](../../decisions/ADR-0033-workspace-research.md). The maintainer chose user-managed token use across added roots. The original 64 KiB failure and the other cumulative research quotas are removed. A native read-only mount would expose ignored and private content. Offish continues to serve requests from the provider integrations and checks current access for each operation. Only Offish applies reviewed changes.

- Workspace research, attachment handling and the composer now support extra text references, paged directories and continuous excerpt reads. Tests reconstructed 256 KiB from pages, made 300 repeated reads, attached 15 files, and reached a late match past 2,000 entries and 8 MiB. Long UTF-8 lines and CRLF round-tripped. Changed revisions, revoked access, cursor replay and duplicate tool calls failed closed. Unreadable text triggered an incomplete search notice.
- The Codex relay and both launcher sources share a policy for sequential research. Linux verified 16 requests through the production launcher, plus cancellation, failed uploads and single-request isolation. The installed Codex app-server exercised resumed research and full explicit Edit attachments with a local synthetic upstream.
- A scripted Cursor CLI in the sandbox located an unattached contract in a second root, read through a 128 KiB line to the final notice clause and proposed a report in the first root. The report was absent until acceptance and the source remained unchanged. The fixture checks that a resumed prompt includes only the latest result. A separate 15-read Cursor turn and 16-read OpenCode ACP turn reached a late clause. Both Codex and Cursor passed imported contract and grouped amendment checks with synthetic replies.
- Chat history stores optional provider usage. Tests covered Codex thread and turn association, Cursor result metadata and OpenCode context updates. An isolated WebKitGTK run with simulated desktop IPC checked restored usage labels and keyboard focus.
- Linux checks passed with 128 Node tests, 287 Rust library tests, 11 Markdown tests and 25 workspace tests. The default offline test invocation skipped 26 opt-in checks. Five Linux integration checks and the scripted OpenCode check passed separately. The frontend and desktop builds, default and ACP checks, formatting, Clippy with warnings and diff whitespace checks passed.

No live provider prompts, paid benchmarks, real user documents or Windows runtime checks were used. Provider context and request limits, editor file support, the workspace timeout and separate Review and change contracts remain. Older native Codex sessions may need a fresh chat for the new tool schema. DC-34 and DC-35 retain the live quality and performance benchmarks.

## DC-33G evidence · 24 December 2026

The shared Cursor reader now keeps only session and reply metadata for a prompt. It limits each stdout line to 1 MiB and total stdout to 64 MiB per invocation. A final result is required. Multiple JSON values, direct tool events and oversized output fail with distinct errors. Offish continues to supply referenced document data through mediated research.

On Linux, the scripted CLI answered after outline, lookup and section reads on a synthetic 1 MiB Markdown file. The resumed prompt carried only the latest research note. The final invocation emitted 12,000 thinking events, assistant deltas, a full assistant flush and one result. Offish displayed the answer once. The short inline control and refusal cases passed. A valid result followed by an oversized line left the answer empty, sent one request and required a fresh session on the next approved send.

Passed 323 Rust tests with 26 ignored on the host user bus, 129 JavaScript tests, the editor and native builds, formatting and diff checks. The current Codex session was used. Model and effort switching were unavailable. Windows runtime confirmation with a signed-in Cursor account remains open. All fixtures and recorded evidence used synthetic data.

## DC-33N · Markdown authoring and text review

DOC-01, CHG-01 and NFR-05. Add selection formatting and anchored insertion forms, Preview table structure controls, inline comment and tracked change actions, grouped Backspace deletions, and per-tab editor scroll restoration. Extend the P3-09 marker format with an in-document metadata footer and legacy reader support. Verify source preservation, preview and keyboard behavior, and document export.

Implemented in the current Codex session. Chromium with simulated desktop IPC exercised selection formatting and headings, link creation and editing, toolbar and slash-menu table creation, Preview row and column changes, pointer and keyboard review, acceptance and rejection, consecutive Backspace, and return to the same visible line after switching files. The 186 JavaScript tests and 408 Rust tests passed, with 33 Rust tests ignored. The editor bundle, locked native build, formatting and diff checks passed. The browser check used synthetic files on Linux.

DC-33N follow-up · Create comments from the Markdown selection toolbar using an anchored form. Keep the tracking toggle in Review text. Verify selection anchoring and keyboard access.
Chromium with simulated desktop IPC verified toolbar keyboard focus, form cancellation, exact selection anchoring, and the Review text tracking toggle. The editor bundle, 186 JavaScript tests and diff checks passed.

DC-33N tracking follow-up · Replace the Review text dialog with a direct Track Changes toggle. Persist the mode in the Markdown file under ADR-0001 and verify reopening, draft preservation, and revision conflicts.
Native Offish verified closing and reopening with tracking enabled and restoring the original BOM, CRLF and front matter when switching it off. Chromium verified draft preservation and undo, on and off across reload, and protection against a conflicting disk revision. The editor bundle, 216 JavaScript tests, and locked desktop build passed.

The hidden tracking directive now ends before the first body line's formatting. Native Offish and Chromium verified that a leading H1 keeps its Preview style through tracking toggles and reopening. The regression test covers both Preview styles. The locked desktop build and all 217 JavaScript tests passed.

The inactive Track Changes control uses the Review button's label color. When tracking is off, text entered at the visible start or end of a pending change is inserted outside its markers.

Native Offish and Chromium verified label colors and plain text at both edges of an existing insertion. The regression tests cover insertions, deletions, adjacent revisions, and undo. The locked desktop build and all 219 JavaScript tests passed.

Tracked revisions use a single-row popup with Accept and Reject icons, the revision type, author and timestamp. Escape or moving the caret dismisses the popup. Alt+T toggles Track Changes for the active Markdown document.

Native Offish and Chromium verified the compact revision row and the saved tracking state after Alt+T. Chromium also exercised Accept and Reject, keyboard focus, Escape and comment controls. All 219 JavaScript tests and six native binary tests passed, along with the editor bundle and locked desktop build.

DC-33N revision follow-up · Add the Author Name preference and use Offish User when the preference is empty. The toolbar beside Track Changes navigates revisions and accepts or rejects them individually or in bulk. Ctrl-click keeps the caret at the resolved change. Existing-file AI edits use the pending source record described in ADR-0002. The record carries author AI and leaves the accepted body intact until acceptance. Markdown projects the pending edits into the tracked change controls and preserves the current document mode through review. Spreadsheet Preview retains its review panel.

Chromium verified the configured author on comments and tracked edits, toolbar navigation, Ctrl-click, and bulk actions. Native Offish reopened pending Markdown and spreadsheet revisions, preserved Markdown Preview and Source through decisions, and accepted a spreadsheet change through its Preview panel. Rust covered revision rebasing, checkpoints, and stale body rejection. The desktop build, six native binary tests, 219 JavaScript tests, and 412 Rust tests passed. The two PDF tests that require a systemd user bus were excluded from the Rust run.

DC-33N toolbar follow-up · Track Changes uses a split button with a thin divider between its label and chevron. The toolbar stays open during editing and tab switches. The chevron, Escape, closing the active or originating document, and exiting Offish dismiss it.

Chromium verified the split layout, outside pointer clicks, tab switches, and the dismissal controls. Native Offish verified the split layout, revision navigation, and dismissal with Escape, the chevron, and file close. The editor bundle, 219 JavaScript tests, locked desktop build, and diff checks passed.

DC-33N proposal follow-up · Split broad, single-hunk Markdown proposals during staging. Match unchanged headings and blocks in document order, trim the changed spans between them, and verify that the split reproduces the full proposed result before persisting it. Keep the existing review-history limit of 32 hunks per decision.

The saved-review regression covered repeated headings, unchanged prose, Unicode, a BOM, CRLF, and accepting one section before completing the rest. Native Linux Offish rendered unmarked headings and exercised independent acceptance and rejection. Passed 417 Rust tests, 223 JavaScript tests, and the locked desktop build. The two PDF tests that require a systemd user bus were excluded. Formatting and diff checks passed.

DC-33N heading follow-up · Split a renamed heading from the prose beneath it when heading level, order, and surrounding anchors support the match. Preserve grouped edits when the titles cannot be paired confidently or suggest a reorder. The saved-review regression accepted a heading rename and a separate body rewrite before accepting the remaining edits and recovering the exact proposed text. Native Linux Offish accepted a heading rename and rejected its prose edit. Passed 419 Rust tests, 223 JavaScript tests, and the locked desktop build. The two systemd-dependent PDF tests were excluded. Formatting and diff checks passed.

DC-33N editable proposal follow-up · Store eligible AI wording proposals as Track Changes with a shared ID for each replacement. Keep the deletion selectable and allow editing inside the insertion. Make each decision cover both sides and save refinements with the ordinary document revision check. Preserve the source-record review route for structural proposals and spreadsheets. See ADR-0002.

Native Linux Offish verified copying struck-through wording, refining the proposed insertion, editing nearby text, saving and reopening, and accepting or rejecting pairs. Rust verified source staging, structural fallback, and revision conflicts. Passed 421 Rust tests, 225 JavaScript tests, and the locked desktop build. The two systemd-dependent PDF tests were excluded. Formatting and diff checks passed.

DC-33N file authoring follow-up · Add Ctrl+F and an Edit menu action for finding text in Markdown and spreadsheets. Find uses the open draft and the current document mode. Paste clipboard images into Markdown as editable relative links to sibling `images/` assets. Verify file confinement, naming collisions, keyboard navigation, and rendering after save and reopen.

Native Linux Offish verified the Edit menu and Ctrl+F, Markdown text and table matches, spreadsheet navigation to an offscreen cell, and PNG insertion and rendering after save and reopen. A second paste used a distinct filename. Rust covered collision handling and rejection of an image folder symlink. The locked desktop build, formatting and diff checks, 221 JavaScript tests, and 413 Rust tests passed. Two PDF tests require a systemd user bus and were excluded from the passing run.

On Windows, the accelerator handler routes Ctrl+F to Offish before WebView2 opens browser search. Windows runtime verification remains open. [Microsoft WebView2 accelerator documentation](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2acceleratorkeypressedeventargs2)

DC-33N Preview follow-up · Backspace after an image and Delete before it remove the whole Markdown image reference. Find in File floats over the top right of the editor and preserves the document viewport dimensions.

Native Linux Offish verified both keys after pasting and reopening a document, undo, and deletion with Track Changes enabled. The pasted asset remained available on disk. The Markdown and spreadsheet viewport bounds stayed identical when Find opened. The editor bundle, 222 JavaScript tests, locked desktop build, and diff checks passed.

DC-33N follow-up · Keep chat selection attachments bound to the saved revision (DC-03 and DC-08). Show attachment blockers at the selection and offer an explicit save-and-attach action for unsaved edits.
Chromium with simulated desktop IPC verified direct attachment from saved text, explicit save-and-attach, cancel without saving, Ctrl+L, and a disk conflict without an attachment. The 186 JavaScript tests, editor bundle, locked native build and diff checks passed.

DC-33N crash follow-up · Reproduce the WebKitGTK abort with AT-SPI enabled. Exercise attaching a long Preview selection and reopening the saved passage through the composer. Retain revision checks and the DC-15a Source fallback for saved passage navigation.
The user crash and synthetic replay matched the six WebKitGTK frames recorded for DC-15a. Replaying a long selection reproduced the abort when the composer focused after its attachment widget. Placing the caret before the widget passed all nine synthetic Preview selections. Saved attachments now reuse Source navigation for exact ranges. The extended native regression passed saved attachment, save-and-attach, and reopening with AT-SPI enabled. The 186 JavaScript tests, Chromium attachment and conflict smoke, editor bundle, locked native build and diff checks passed.

DC-33N renderer follow-up · Retest the matching WebKitGTK abort after the attachment appears. Keep focus in the document on attachment and verify that users can then enter the composer and type.
The second user dump matched the previous renderer abort through frame 9. Attaching now collapses the native selection before inserting the composer widget and keeps focus in the document. The WebKitGTK regression with AT-SPI verified that the widget appears, identified the document caret, reopened source, and verified composer input after a delay. Chromium verified pointer entry and text input after attaching, save-and-attach, cancel, Ctrl+L and disk conflict. The 186 JavaScript tests, bundle, locked native build and diff checks passed.

DC-33N focus follow-up · Restore composer focus after a successful attachment. Keep the document selection collapsed before inserting the widget and place the composer caret before the widget.
The WebKitGTK regression with AT-SPI verified focus through Add to chat, Ctrl+L and Save and add to chat. It exercised every synthetic passage, reopened the exact ranges and typed a follow-up without a separate focus action. All 186 JavaScript tests, the editor bundle and diff checks passed.

A subsequent desktop crash matched the earlier WebKitGTK abort. The debug executable on disk predated the focus change. The rebuilt desktop passed six consecutive pointer-driven attachments and immediate keyboard input in an isolated Wayland session with AT-SPI, including selections crossing a Preview table. A separate probe that set the document selection through AT-SPI reproduced the abort before the toolbar opened. The reported desktop workflow still needs confirmation against the rebuilt executable.

The maintainer confirmed that the rebuilt executable returned focus to chat and requested a caret after the attachment. On WebKitGTK 2.54.3 with AT-SPI, setting that caret directly, moving it after a delay, and moving past the pill with the arrow-key handler reproduced the renderer abort. The same abort occurred in the desktop app on a selection crossing a Preview table. The tested implementation retains the caret before the pill pending a fix for the right-side placement.

DC-33N right-side caret follow-up · Use a text glyph for the pill’s remove button and restore the caret immediately after the pill. [WebKit bug 279313](https://bugs.webkit.org/show_bug.cgi?id=279313) documents an out-of-range accessibility caret offset with embedded content and Unicode. Keeping the pill’s SVG remove icon reproduced the abort. Replacing it with a text “×” preserved the button’s accessible name and allowed the composer to focus after the pill without a delay. The WebKitGTK regression types Unicode after the pill for the toolbar, Ctrl+L and save-and-attach paths and still verifies exact source reopening.

The rebuilt desktop passed six consecutive attachments with pointer selection, toolbar clicks or Ctrl+L, and Unicode keyboard input verified after each new pill through AT-SPI. The WebKitGTK regression, all 186 JavaScript tests, the editor bundle, the locked debug build and diff checks passed.

DC-33N Enter follow-up · Use the editor's newline command for Markdown in Preview and Source when list continuation does not apply. Native Linux verification reproduced the duplicate line break before the fix and verified a single break after it, including with CRLF and Track Changes. The smoke check also covered headings, replacing a selection, and continuing and exiting a list. All 225 JavaScript tests, the editor bundle, the locked desktop build and diff checks passed.

DC-33N revision color follow-up · Preserve the tracked insertion and deletion colors when Preview adds inner formatting. Native Linux verified inline and line-leading AI replacements, link text, and ordinary links and comments. Preview and Source both showed the expected colors, and the fixture's source bytes were unchanged. All 225 JavaScript tests, the editor bundle, the locked desktop build and diff checks passed.

DC-33N Preview caret follow-up · WebKitGTK 2.54.3 aborted when accessibility caret and insertion offsets exceeded its text mapping. Synthetic Markdown with hidden formatting reproduced both stacks at the end of the document. Hiding CodeMirror's zero-width buffer images with CSS visibility preserves their layout while excluding them from WebKit's caret count.

The [native accessibility regression](check-citation-navigation.py) now checks caret placement and Unicode input after formatted text with and without links. It passed alongside the Linux pointer selection regression, 225 JavaScript tests, the editor bundle, the locked desktop build and diff checks. The rebuilt desktop also passed link activation, tab return, Preview and Source switching, and typing at the end of a formatted document.
