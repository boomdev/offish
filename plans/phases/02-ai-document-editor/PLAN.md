# Phase 2 — AI-native document editor

**Status** Accepted on Omarchy · 29 November 2026\
**Owner** Project maintainer  
**Master requirements** DOC-01, ED-01, WS-02, WS-03, AI-01, AI-02, CHG-01, NFR-01–06  
[Master plan](../../MASTER_PLAN.md) · [Phase 1 evidence](../01-core-workspace/PLAN.md) · [Phase 0 fixtures and research](../../research/phase-0/README.md)

## 1. Objectives

Deliver the first useful Offish release. A user opens a local folder, edits
Markdown visually, asks an authorised agent about the document or requests a
revision using chosen references, reviews the proposed changes, accepts independent hunks, and restores
a checkpoint. The local authoring and review workflow also runs offline with a
deterministic fixture provider. Offline authoring requires no account.

## 2. Scope

- **DOC-01, ED-01, WS-02.** Keep source mode and add a source-preserving live
  preview for common formatting, links, lists, pipe tables, and workspace-relative
  images. Add a simple syntax-hiding mode with widget-based table-cell editing.
  Label unsupported ranges and offer source mode or read-only treatment.
- **AI-01, AI-02, WS-03, NFR-04.** Add a right-panel conversation with
  cancellable streaming, explicit selection and file or folder references,
  bounded context, and local conversation retention and deletion. Ship one
  validated adapter under ADR-0005.
- **CHG-01, NFR-03, NFR-05.** Stage and label single-document proposals,
  review inline by keyboard or pointer, accept or reject independent hunks,
  detect external changes, and support checkpoint restore. An Edit turn may
  also propose one new Markdown file in an existing workspace folder.
- **NFR-01, NFR-02, NFR-06.** Verify supported behaviour on Omarchy, record performance and interchange fixtures, and package the
  first release with audited dependencies and notices.

## 3. Out of scope

Multi-document acceptance is assigned to Phase 6 under CHG-02. Automatic
acceptance, further agent providers, and a public CLI or MCP surface are
outside this release. Git workflows, converters, DOCX and PDF interchange,
and sync and backup workflows are assigned to
[Phase 3](../03-versioning-and-interoperability/PLAN.md). Spreadsheet and
presentation delivery remain in their roadmap phases. Screen-reader
verification, including Orca on Omarchy, is postponed to Phase 7 by
[ADR-0014](../../decisions/ADR-0014-defer-screen-reader-verification.md).
The maintainer wants the Phase 2 release to be useful personally before
assistive-technology coverage expands. Keyboard operation remains in scope.

## 4. Prerequisites and dependencies

Reuse the Phase 1 explorer, editor, safe save path, external revision checks,
and scoped local search. Native keyboard save, clean reload, AT-SPI focus,
and search have passed on Omarchy. Phase 1 is closed, with its
[handoff](../01-core-workspace/PLAN.md#phase-1-closeout-review) recording
the remaining checks. Direct paint carries into Phase 2 native acceptance.
Screen-reader speech is postponed to Phase 7. Real IME verification is deferred until a
composing input method is available. Verify remote CI and finish the
distribution review before release. If a filesystem watcher is introduced,
verify rescan recovery after a dropped notification.
The maintainer scheduled abrupt power-loss testing for Phase 3. Under
ADR-0002, Phase 2 proposal review required verified power-loss durability
before it could be called ready.
On 29 November 2026, [ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md)
moved that test to Phase 7. Phase 2 review and P2-08 do not wait for it.
Do not power off the development machine to produce the evidence.

Use [ADR-0001](../../decisions/ADR-0001-markdown-source-preservation.md) and
[ADR-0003](../../decisions/ADR-0003-desktop-and-first-editor.md) for source
spans and the desktop/editor choice. Use
[ADR-0002](../../decisions/ADR-0002-proposals-and-recovery.md) for review and
checkpoint guarantees,
[ADR-0005](../../decisions/ADR-0005-mediated-agent-integration.md) for provider
boundaries, and [ADR-0004](../../decisions/ADR-0004-project-license.md) for
distribution and dependency review. Use
[ADR-0013](../../decisions/ADR-0013-omarchy-release-tarball.md) for the
Omarchy release archive and
[ADR-0014](../../decisions/ADR-0014-defer-screen-reader-verification.md)
for deferring screen-reader verification to Phase 7 and
[ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md)
for deferring power-loss verification to Phase 7.

After the maintainer accepts P2-T01–T07 on Omarchy, schedule the macOS and
Windows ports. For each port, identify an owner and native environment,
record OS, WebView and assistive technology versions, and repeat the
applicable acceptance checks before release. [ADR-0012](../../decisions/ADR-0012-omarchy-mvp-first.md)

## 5. Technical design

Markdown files remain the authoritative bytes. The
[versioned Markdown profile](MARKDOWN_PROFILE_V1.md) defines the syntax,
coordinate mapping, and source edit batch. CodeMirror presents source and
preview. Rust validates the captured revision and expected bytes of each
operation through the shared workspace save path. Use one authoritative
parser for edits through document structure. The preview can use a
presentation parser for ordinary source edits.
Map UTF-16 editor selections to UTF-8 byte ranges across Unicode and line
endings. Preserve BOM, front matter, comments, raw HTML and opaque spans.
Open relative assets through the existing workspace boundary and verify
that unavailable assets have a readable fallback.

An immutable proposal targets one document and records its base revision and
typed hunks. Acceptance revalidates expected bytes, scope and dependencies
before saving. Rebase and validate remaining independent hunks after partial
acceptance. If an external edit changes the revision, refresh the review
against current content before accepting. Journal preimage and expected
postimage privately before replacement. Follow ADR-0002 for recovery,
20 retained checkpoints per document, revision-checked restore, and the
undo boundary at acceptance.

Define a provider-neutral adapter and deterministic fixture provider first.
Offish approves scope and resolves each context item through validated
workspace handles. The adapter receives a bounded snapshot and returns
candidate operations. Offish controls review and writes. Cancellation
revokes the grant and discards late output. Keep credentials in OS stores
and apply local retention and deletion to chat and checkpoints. Test one
pinned Codex app-server integration and its Sign in with ChatGPT flow under
ADR-0005. Evaluate Cursor sign-in only if the accepted fallback conditions
are met.

## 6. Implementation tasks

| Task | Requirements | Depends on | Owner | Result |
| --- | --- | --- | --- | --- |
| P2-01 · Source profile and span contract | DOC-01, WS-02, NFR-03, NFR-06 | Phase 1 save path, ADR-0001 | Workspace and editor | Version the supported Markdown profile and prove UTF-16 to UTF-8 operations and exact replay on the pilot fixtures. |
| P2-02 · Offline live preview | DOC-01, ED-01, NFR-05 | P2-01 | Editor | Render headings, emphasis, links, nested lists, tables and scoped images. Edit representative text and reveal syntax near the caret. |
| P2-03 · Simple syntax-hiding mode | DOC-01, ED-01, NFR-03, NFR-05 | P2-02 | Editor | Edit supported table cells in place with shared span operations. Provide clear source access for unsupported constructs. |
| P2-04 · Proposal acceptance and recovery | CHG-01, WS-02, NFR-03, NFR-04 | P2-01, Phase 1 recovery evidence | Workspace | Validate typed hunks, rebase independent remaining hunks, and exercise durable acceptance and restore with crash and external-edit fixtures. |
| P2-05 · Accessible inline review | CHG-01, ED-01, NFR-05 | P2-02, P2-04 | Desktop and editor | Review deterministic proposals, label additions and removals, accept and reject by keyboard, and restore a checkpoint. |
| P2-06 · Bounded context and conversation | AI-01, AI-02, WS-03, NFR-04 | Phase 1 scope boundaries, P2-04 | Desktop and agent integration | Test streaming, selection and @ references, approvals, cancellation, retention and redaction with the fixture provider. |
| P2-07 · Codex adapter and sign-in | AI-01, AI-02, NFR-01, NFR-04, NFR-06 | P2-06, ADR-0005 | Agent integration | Validate the pinned protocol, sign-in, context mediation, cancellation and containment on Omarchy. |
| P2-08 · Native release acceptance | NFR-01–06 | P2-01–P2-07, P2-09, Phase 1 handoff | Desktop and release | Complete the Omarchy release checks for offline authoring, recovery, accessibility and performance tests, notices, and distribution checks. |
| P2-09 · Single-file creation proposals | WS-01, WS-02, AI-01, AI-02, CHG-01, NFR-03–05 | P2-04, P2-06, P2-07 | Desktop, agent and workspace | Preview an exact destination and complete Markdown content, publish exclusively, and undo through Trash. |

## 7. Testing strategy

Reuse disposable copies of the pilot fixture and build byte-level checks
for nested blocks, tables, repeated paragraphs, CRLF, BOM, multilingual text,
and opaque spans. Test selection mapping and undo in the frontend. Use Rust
fixture tests for proposal validation, independent hunk acceptance, filesystem
containment, recovery journals and interrupted restore. Cover dirty drafts
and concurrent external edits with separate processes.

Run the complete local workflow with networking disabled and the fixture
provider. Test the live provider separately after containment passes.
Record exact platform, WebView, provider, fixture and build versions.
Measure on native WebViews, including the 50,000-word document, and record
p50, p95 and memory. Check keyboard navigation and focus, and real IME commit
followed by save and reopen on a suitable setup. Screen-reader speech is a Phase 7 check.

## 8. Acceptance criteria

| Test | Requirements | Pass criterion |
| --- | --- | --- |
| P2-T01 · Source fidelity | DOC-01, WS-02, NFR-03 | A no-op preserves the complete original file. Expected edits touch only intended bytes across the fixture matrix. Opaque spans survive. |
| P2-T02 · Visual editing | DOC-01, ED-01, NFR-02, NFR-05 | Edit text and pipe-table cells in the two visual modes. Scoped images render. Unsupported ranges have a visible fallback. Record native keystroke-to-paint p95 against 50 ms on the 50,000-word document. |
| P2-T03 · Review and recovery | CHG-01, NFR-03, NFR-05 | Keyboard and pointer can review labelled additions and removals, accept an independent hunk, reject others and restore an eligible checkpoint. Stale revisions refuse acceptance or restore. Restart preserves the specified journal and conflict states. |
| P2-T04 · Context and cancellation | AI-01, AI-02, NFR-04 | Granted selections and references stream through the host. An out-of-scope canary stays unread, a direct write is refused, and cancel prevents late output, access and writes. Logs contain no tokens or private content. |
| P2-T05 · Release workflow | NFR-01, NFR-05, NFR-06 | Run the complete workflow on Omarchy with native keyboard evidence. Record IME evidence or a specific maintainer decision on any release exception. Screen-reader speech is a Phase 7 check. Offline editing remains usable throughout. |
| P2-T06 · Distribution | NFR-01, NFR-06 | Produce reproducible release builds with audited dependencies and notices, verified installation and updates, and a documented compatibility and support scope. |
| P2-T07 · Generated file review | WS-01, WS-02, AI-01, AI-02, CHG-01, NFR-03–05 | Preview the exact path and bytes before creation. Reject, cancellation, an excluded destination, or a collision leave the workspace intact. Accept publishes one complete file and opens it. Undo moves the unchanged result to Trash. |

## 9. Risks and open questions

| Risk or decision | Owner | Evidence or decision needed |
| --- | --- | --- |
| Source-span ambiguity or limited visual coverage | Editor | Publish the versioned profile and fixture matrix before treating visual saves as ready. Revisit ADR-0001 or ADR-0003 if the editor cannot meet fidelity or native interaction criteria. |
| Late external changes and interrupted acceptance | Workspace | Power-loss verification is deferred to Phase 7 by ADR-0015. Verify same-file coordination, metadata, symlinks, and replacement behaviour on each deferred platform before releasing its port. |
| Cross-platform file and provider containment | Desktop and agent integration | Identify the CI and native test environments when each port begins. Verify the supported sandbox on each platform before enabling the live adapter there. |
| Provider terms or protocol changes | Agent integration | Recheck first-party documentation, pin the tested version and apply ADR-0005 fallback conditions if blocked. |
| Chat and context retention defaults | Maintainer | Agree on local conversation retention and deletion before shipping. Use the 20-checkpoint policy from ADR-0002. |

## 10. Deliverables and definition of done

Deliver the tested editor modes, versioned Markdown profile and fixtures,
private checkpoints and bounded agent integration. Publish the platform
support and limitations, accepted architecture records, CI and native
evidence, dependency notices, and release documentation. The maintainer
reviews P2-T01–T07 and the remaining Omarchy evidence from Phase 1 before accepting the Linux MVP.

## 11. Progress tracking

| Tasks | Status | Evidence or next check |
| --- | --- | --- |
| P2-01 | Complete | Profile v1 is documented. UTF-16 and absolute byte ranges round-trip, and revision-bound edits use the existing workspace save path. |
| P2-02 | Complete | The maintainer verified live preview, table source reveal, and independent scrolling on Omarchy. Native paint timing remains open under P2-T02. |
| P2-03 | Complete | The maintainer confirmed the Omarchy check and pushed the changes. |
| P2-04 | Complete on Omarchy | The Linux backend passes acceptance, restore, and checkpoint relocation. Abrupt power-loss verification is Phase 7 under ADR-0015, not a Phase 2 gate. |
| P2-05 | Complete on Omarchy | The deterministic pilot passes native inline review, partial acceptance, rejection, restore, and stale-revision checks. The maintainer's pointer review is recorded under P2-08. |
| P2-06 | Complete on Omarchy | Exact-text approval, file and folder mentions, streaming, inline review, cancellation, and local history passed P2-T04 with the fixture provider. |
| P2-07 | Complete on Omarchy | The maintainer verified live Codex, inline review, and turn cancellation on Omarchy. The isolated Responses relay passed native containment and a signed-in Ask on Omarchy. The other ports follow Linux MVP acceptance. |
| P2-08 | Complete on Omarchy | Offline workflow, IME, host paint, packaging, pointer review, and the desktop-interaction session are recorded below. The host paint p95 misses 50 ms and was accepted without optimisation for now. Power-loss verification is Phase 7 under ADR-0015. |
| P2-09 | Verified on Omarchy | P2-T07 passed with the offline provider. The maintainer also created a file with Codex (Linux pilot) and confirmed that Undo removed it from the workspace. |

### P2-01 evidence

On 27 November 2026, the locked desktop build, 28 Rust tests, 26 Rust
tests with desktop features disabled, and all five JavaScript suites passed.
The source fixtures covered LF, CRLF, BOM, supplementary Unicode characters,
leading front matter, nested markup and repeated text. The workspace test
verified a byte-identical no-op, one targeted save, and refusal of a stale
revision after an external edit. The CodeMirror test confirmed the editor
positions used by the Rust mapping. The Markdown parser integration and
native live preview were assigned to P2-02.

### P2-02 evidence

Follow-up under DOC-01, ED-01 and P2-T02. Show the current Markdown word count immediately to the left of the path in the editor footer. In both Preview styles, constrain the text column to a paper-width measure and center it as the pane resizes. Verify updates from unsaved edits and the layout when switching between Preview and Source.

29 December 2026 verification. Native Omarchy and Chromium smoke tests covered the word count, unsaved edits, Markdown and reference files, both Preview styles, and Source layout. The wide native pane showed a 624 CSS pixel Preview column with 113 CSS pixels on each side. The narrow pane used the available width. Chromium verified returning to the unsaved tab. The native inspector timed out on that step with both the baseline and updated frontends. The locked desktop build, six native binary tests, and all 211 JavaScript tests passed.

Follow-up under P2-T02. Save a user-selected Preview text width in Settings and constrain the centered column to the available space.

29 December 2026 verification. Native Offish applied the chosen Preview width with equal horizontal margins. Chromium verified persistence across reloads, cancellation, and balanced Preview layout in a narrow pane.

The source-first preview uses the MIT-licensed Lezer Markdown parser
(`@lezer/markdown` 1.8.2) and CodeMirror's existing language integration.
The parser is pinned in the npm lockfile. It interprets source for
presentation. Edits go through CodeMirror and replay as revision-checked
byte splices through the existing save path. Tables render as widgets
outside the selection and reveal their Markdown source when entered.

The locked desktop build, 29 Rust tests and six JavaScript suites passed.
Checks covered block and inline decorations, leading metadata, selection
in tables, the source toggle, byte replay and workspace image confinement.
A mocked desktop bridge confirmed that a preview edit saves using the
revision-bound batch with BOM and CRLF preserved. The maintainer confirmed
the native preview worked on Omarchy and reported that long documents
could scroll the entire window. The workspace row is now constrained to
the available viewport height. The editor and Files tree scroll
independently and their headers stay in place. The maintainer finished
the native table-preview and scroll checks. Native paint timing remains
part of P2-T02.

Under DOC-01, ED-01 and P2-T02, an Omarchy WebKitGTK probe reproduced
incorrect pointer mapping below a rendered Markdown table. The table's
vertical margins contributed 9 CSS pixels that CodeMirror's height
measurement omitted. Removing the margins aligned the visible text and
pointer hits. The [native selection regression](run-omarchy-selection.py)
passed clicks and drags at three heights above and below the table in
Live preview, Simple, and Source.

### P2-03 evidence

Simple keeps supported Markdown markers hidden and edits plain-text cells
in the [profile v1 table subset](MARKDOWN_PROFILE_V1.md). Rust validates
the target against the captured source before returning the editor edit.
Source remains available for the full Markdown document through the same
mode selector.

The locked development build, 32 Rust tests and six JavaScript suites
passed. They cover hidden markers on the active line, keyboard interaction
in table cells, empty cells, rejected structural edits, consecutive line
breaks, and exact byte preservation with LF, CRLF, BOM and Unicode.
A mocked desktop bridge also exercised validation, undo, redo,
revision-bound save and switching to Source on the same edited document.
The cell navigation regression checks cover leaving untouched cells,
applying valid edits before opening the next cell, and keeping rejected
edits available for correction. The widget test checks focus after the
table is redrawn.
The table preview suppresses WebKit's context menu on rendered cells.
The JavaScript test covers a secondary click, primary-click source reveal,
and the active cell editor's context menu.

A header-only startup was traced to an unreadable editor asset in the
debug executable. A rebuild restored the asset. The build now watches the
frontend directory and rejects a missing or empty bundle, and a desktop
test checks that Tauri can read the exact bundled editor bytes.

For the Omarchy check, open `brief.md` in a disposable pilot copy. In
Simple mode, click through several cells, then edit the Budget cell and
use Shift+Enter twice between two lines of text. Click another cell,
confirm the blank line renders, then undo, redo, and save. In Source mode,
confirm the cell contains two `<br>` tags and that surrounding pipes and
spacing remain as before. The automated session could build the app but
GTK initialization prevented the native launch.

The maintainer later confirmed the native check and pushed the changes.

### P2-04 first implementation slice

Under CHG-01, WS-02, NFR-03 and NFR-04, validate one Markdown proposal
against the captured revision and apply explicitly selected, independent
hunks. Rebase the remaining byte spans against the committed revision.
Use the workspace's locked, metadata-preserving replacement path and a
private checkpoint journal. Exercise partial acceptance, restore, and
the preimage, postimage and external-conflict recovery branches for
P2-T01 and P2-T03. The internal journal representation was provisional
pending native durability under ADR-0002.
[ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md) moves
the power-cut test to Phase 7 and leaves the recorded process-exit evidence
in force.

The Linux workspace backend now applies selected hunks under the same
directory lock and metadata-preserving replacement path used for saves.
It checks the proposal revision, rebases and revalidates the remaining
hunks, and retains up to 20 private preimages per document. Restore
requires the latest revision and an intact history chain. An interrupted
replacement is reconciled against the captured preimage and expected
postimage revisions. If the disk matches neither, Offish preserves the
disk and private preimage. Explicitly keeping the disk revision retains
the preimage for inspection and breaks the restore chain.

The locked Rust suite passed 40 tests. The P2-T01 and P2-T03 fixtures
check byte-exact restore with BOM, CRLF and Unicode, rebase, competing
acceptances, history retention and deletion, and subprocess exit before
and after both acceptance and restore. [ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md) moves native power-loss verification to Phase 7. P2-05 will connect the backend to the
review UI and seal the editor undo history on acceptance.

### P2-04 checkpoint relocation

For CHG-01, WS-02 and NFR-03, transfer checkpoint lookup when Offish
renames a file or moves it between workspace directories. Record the
source and destination in private storage before the file rename, and
reconcile an interrupted move using the file's directory entry and
identity. Under P2-T03, verify restore after relocation and restart,
including cases where the original name is reused or the destination
already exists.

Offish-managed renames and same-workspace moves now preserve the original
checkpoint store. A private location index records the planned move
before the document changes paths. On restart, Offish resolves the entry
using the original file identity. A new file at the former path starts
its own history. A move performed outside Offish can leave the history
at the previous location. Unexpected changes that leave the moving file
at neither recorded location preserve the private history for recovery.

The locked suite passed 44 desktop-feature Rust tests and 41 Rust tests
with desktop features disabled. The P2-T03 fixtures cover restart
before and after the rename, a renamed containing folder, an independent
history at the reused original path, and a destination collision both
before and after the move is recorded.

### P2-05 inline review

For CHG-01, ED-01 and NFR-05, stage a deterministic two-hunk proposal
against the saved pilot brief. Show labelled removals and additions at
their source lines with keyboard-operable acceptance and rejection.
Keep review tied to the captured disk revision and use the existing
checkpoint backend for restore. Seal editor undo at acceptance.
Under P2-T03, check rejection, partial acceptance, stale revisions,
review focus, checkpoint restore, and the undo boundary. The Linux
backend supports this implementation slice. [ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md) moves the power-loss test to Phase 7.

The original pilot used a test button in Details to stage two predefined
changes in `brief.md`. Review displays the changes on their
source lines. Acceptance writes the selected change and focuses the next
remaining hunk. Rejection drops the selected hunk. **Restore checkpoint**
returns to the captured bytes after confirmation. Review uses read-only
source so proposals remain visible inside Markdown constructs. The editor
returns to the prior Markdown mode when review ends.

On 28 November 2026, the locked offline development build, 45 Rust tests
with desktop features, 42 Rust tests without desktop features, and seven
JavaScript suites passed. The new fixtures check staging without writes,
byte spans across BOM, CRLF and Unicode, labelled controls, and exact
checkpoint restore. The existing Rust suite covers concurrent revisions
and interrupted acceptance and restore.

On Omarchy 4.5.0 with WebKitGTK 2.54.1 and GTK 3.24.52, the native
P2-T03 run on a disposable BOM/CRLF pilot copy verified AT-SPI labels and
focus, Enter to accept the schedule hunk, Tab and Enter to reject the
rebased budget hunk, checkpoint restore, and the editor undo boundary.
AT-SPI button activation exercised the click handlers and rejected an
entire proposal without a write or checkpoint. An external edit during
review dismissed the stale proposal and preserved the external bytes.
The maintainer also confirmed that the pilot proposal review worked.
On 29 November 2026 the maintainer completed the physical pointer review
recorded under P2-08. Power-loss verification is deferred to Phase 7.
Screen-reader speech is postponed to Phase 7.

### P2-06 bounded context and conversation

1. Under AI-01, AI-02, WS-03 and NFR-04, capture a saved Markdown
   selection and explicit file or folder mentions. Present the exact
   bounded snapshot for approval, applying workspace exclusions and
   using read-only, confined file handles.
2. Under AI-01, AI-02 and CHG-01, stream a local fixture response through
   the host and validate one candidate edit against the approved
   selection and current revision. Stage it through P2-05 review.
3. Under AI-01 and NFR-04, cancel an active turn and drop late output.
   Keep a bounded transcript in private local storage and give the user
   a deletion control. Recover interrupted turns without resuming grants.
4. For P2-T04, verify approval, scope exclusions, immutable snapshots,
   cancellation, candidate validation, retention and redaction. Exercise
   the selection-to-review flow on Omarchy. P2-07 retains the live
   provider and platform sandbox gates.

In a saved copy of `brief.md`, select the schedule sentence and use
**@ Add reference** to mention `assumptions.md`. Ask for a revision and
choose **Send message**. The approval dialog shows the message,
selection and exact text included from each reference. **Review proposed
edit** opens the staged change in P2-05 inline review.

The fixture can use up to six explicit mentions across open workspace
roots. The host bounds folder traversal to eight levels and 256 entries.
The snapshot includes a 4 KiB selection and up to eight text references
of 4 KiB each. Hidden entries, ignored paths, private storage, links and
invalid text stay outside the snapshot. The selected document is
available only through its selection. [ADR-0007](../../decisions/ADR-0007-pilot-conversation-retention.md)
records the pilot default of 20 local turns per workspace, the deletion
control and the retention question for release.

On 28 November 2026, the locked offline build, 49 Rust tests with desktop
features, 46 Rust tests without desktop features, and eight JavaScript
suites passed. Rust fixtures exercised immutable approved snapshots,
excluded canaries, rejected out-of-selection candidates, stale revisions,
and cancellation, including a fresh start after interrupted history.
Frontend tests covered the approval boundary and a proposal response
arriving after cancellation.

The [native P2-T04 runner](run-omarchy-conversation.py) passed on Omarchy
4.5.0 with WebKitGTK 2.54.1 and GTK 3.24.52. It exercised file and folder
mentions in a disposable workspace, verified approval excerpts and an
excluded canary, observed streamed updates, and accepted the staged edit
through inline review. Declining and cancelling left the document
unchanged. The transcript survived restart and was removed by clearing
history. Run `python -B plans/phases/02-ai-document-editor/run-omarchy-conversation.py`
after building the development binary.

The maintainer tested the P2-06 conversation workflow and confirmed it worked.

### P2-07 Codex adapter and sign-in

The Linux containment work under AI-02, NFR-04 and P2-T04 removes the
host network from the live app-server. Verify an approved synthetic request
through a fixed Responses relay and test that the same launcher isolates
host loopback. Repeat the pinned protocol and filesystem checks.

1. Under AI-01, AI-02 and NFR-04, implement the documented public OAuth
   client with browser authorization, a loopback callback, PKCE and
   verified account identity. Store credentials in the Linux Secret
   Service. Keep the offline provider available.
2. Under AI-02, CHG-01 and NFR-04, send an approved snapshot through a
   pinned, isolated Codex app-server. Route its candidate replacement
   through the existing revision-bound review. Exercise protocol errors,
   process cleanup, cancellation and absence of diagnostic secrets.
3. For P2-T04 and P2-T05, confirm the live sign-in and containment on
   Omarchy. Repeat these checks for each post-MVP port.

The pilot requires the static Codex CLI 0.172.0 executable, bubblewrap,
curl, the Linux Secret Service and `xdg-open`. Offish discovers the pinned
mise installation or a native executable on its search path. Set
`OFFISH_CODEX_BINARY` to override discovery. The provider selector defaults
to the offline provider.
To exercise Codex, select **Codex (Linux pilot)**, choose **Continue with
ChatGPT**, and finish authorization in the browser. In a disposable
workspace, approve a selection and reference, then review the proposed
replacement before accepting. [ADR-0008](../../decisions/ADR-0008-linux-codex-pilot.md)
records the containment design and dependencies.

On 28 November 2026, the native protocol probe initialized Codex CLI
0.172.0 and started an ephemeral thread with networking disabled. The
filesystem canary probe could write to its temporary sandbox state and
could not read or write the host canary or write beside the mounted
binary. The OAuth and protocol fixtures passed PKCE, callback-state and
issued-client checks, signature and claim validation, scope checks,
refresh rotation, late-frame rejection and unsolicited-tool rejection.
The frontend tests verified external disclosure before Codex approval.
The existing Omarchy conversation acceptance runner passed with the
offline provider.

To repeat the native protocol and filesystem probes on Omarchy, set
`OFFISH_CODEX_BINARY` for
`cargo test --locked --offline --no-default-features agent::codex::tests -- --ignored`.
At that point the Linux network containment check was still outstanding.

The maintainer completed browser authorization on a second attempt after
the first browser redirect reported a refused loopback connection. Follow-up
for AI-01 and P2-T04 makes the message action visible alongside the composer
and retains explicit context approval before sending.
The maintainer subsequently exercised the live Codex and inline review workflow
on Omarchy.

The regular launch initially missed the runtime behind the mise wrapper.
For AI-02 and P2-T04, the resolver test now covers the pinned mise installation,
wrapper rejection and explicit overrides. The native protocol and filesystem
probes passed on Omarchy with `OFFISH_CODEX_BINARY` unset. Version verification
still runs inside bubblewrap.
The maintainer confirmed that the regular launch found Codex and that
cancelling a live turn worked.

On 29 November 2026 the live launcher passed the P2-T04 filesystem and host
loopback canaries on Omarchy 4.5.0, kernel 7.2.15-1-omarchy, bubblewrap
0.13.1, curl 8.23.0 and Codex CLI 0.172.0. A signed-in Ask using only a
synthetic arithmetic prompt returned the expected structured answer through
the fixed HTTPS relay. The pinned offline thread probe also passed. Unit
tests exercised denied routes, invalid framing, size limits and cancellation
of an active upload. The desktop build and formatting checks passed. The
locked Rust suite passed 66 tests. The two native checks and the live Ask
ran separately. The [network decision](../../decisions/ADR-0011-linux-codex-network.md)
records the single-request limit and packaging requirements.

Repeat the two native offline checks with the command above. To repeat the
live Ask using the connected Offish account, run:

```sh
OFFISH_TEST_LIVE_CODEX=1 cargo test --locked --offline --no-default-features signed_in_synthetic_ask -- --ignored
```

Cargo uses the local dependency cache. The live test contacts the provider.
The macOS and Windows ports follow the Linux MVP as described in §4.

### Conversation usability follow-up

Under AI-01, AI-02 and CHG-01, add Ask and Edit turns with explicit
approval for either a selection or the saved document. Show staged edits
in inline review when they arrive. Under P2-T04, verify that Ask only
returns an answer, Edit remains revision-bound, and the provider receives
the approved model, effort and supported fast tier.

Ask defaults to the saved document when the cursor has no selection.
Edit defaults to its editable body and preserves front matter. The
approval dialog shows the exact text and the selected turn settings.
The pilot document context limit is 48 KiB. Validated edits open inline
automatically. If the target cannot open safely, the pending proposal
remains available through the review action. [ADR-0009](../../decisions/ADR-0009-conversation-modes-and-settings.md)
records the context and catalog decisions.

The Omarchy conversation runner passed whole-document Ask, whole-body
Edit with automatic review, selection-based review and acceptance,
cancellation, and retained history. Rust covered byte-exact whole-body
splices and model capability validation. JavaScript covered disclosure
approval and automatic review. The signed-in native Codex picker
displayed model and effort settings and Fast mode for the default model.
It used the pinned runtime catalog after the account catalog request failed.
The maintainer tested the updated conversation workflow and confirmed it
worked. Per-model and per-tier live inference coverage remains open.

### Details pane cleanup

Under ED-01, CHG-01, WS-02 and NFR-05, show the workspace-relative document
path in Details. The tab carries save status. Remove the pilot proposal
launcher now that conversation Edit opens review. Show review, checkpoint,
and conflict controls when they apply. Verify the normal and review states
through the Omarchy conversation runner under P2-T03 and P2-T04.

The Omarchy run verified the path-only normal state and the availability
of checkpoint restore after acceptance. The locked Rust suite, eight
JavaScript suites, formatting checks, and native desktop build passed.

Under ED-01 and NFR-05, pin the selected file path at the foot of the
right pane, with separate keyboard-operable copy actions for the displayed
workspace path and the absolute path. Verify both clipboard values and
confirmation feedback in the native desktop.

The Omarchy clipboard probe verified that the text button copies the
displayed path and the icon copies the full path. Both showed a temporary
Copied indicator. The frontend suites and native desktop build passed.

Under CHG-01 and NFR-05, move checkpoint selection, restore, and deletion
from Details into an anchored popover in the path footer. Keep the
existing revision checks and confirmation dialogs. Verify visibility
and keyboard access under P2-T03.

The native Omarchy conversation runner verified that checkpoint controls
appear through the footer button after acceptance. Enter opens the
popover and focuses the selector. Escape closes it and returns focus to
the button. Both action confirmations opened, and cancelling preserved the
file. The desktop build, locked Rust suite, and eight JavaScript suites
passed.

### Conversation composer layout

Under AI-01 and NFR-05, pin the composer above the file path. Put mode,
model settings, references, and send controls beneath the message field.
Expose provider, model, supported effort and speed, and account controls
through the model button. Give conversation history the remaining height
and its own scroll area. Under P2-T04, verify prompt submission,
references, provider access, and cancellation in the native WebView.

The Omarchy runner verified the transcript, prompt, toolbar, and path
positions and the toolbar control order. It opened model settings by
keyboard, focused the provider selector, and checked that Escape returns
focus to the model button. The offline Ask, Edit, reference, cancellation,
and checkpoint flows passed. JavaScript tests covered the model label and
settings with a mock Codex catalog. The desktop build, JavaScript suites,
and locked Rust workspace tests passed.

Under AI-01 and NFR-05, Enter in the composer starts the existing send
flow, while Shift+Enter inserts a newline. P2-T04 checks a multiline
prompt and keyboard access to the context approval dialog.

The native Omarchy runner confirmed that Shift+Enter preserves a newline
in the approval preview and Enter opens that preview. JavaScript tests
also covered composition, repeated keys, and a disabled Send button.
The native desktop build and locked Rust workspace tests passed.

### P2-09 · Single-file creation proposals

Under WS-01, WS-02, AI-01, AI-02 and CHG-01, add a typed creation proposal
to Edit turns and show its exact destination and contents before accepting.
Bind approval to the active workspace and a validated, absent destination.
Publish with exclusive atomic rename and expose revision-checked undo
through the existing Trash path. Verify P2-T07 with the offline provider
and test the Codex response contract without requiring sign-in. See
[ADR-0010](../../decisions/ADR-0010-generated-markdown-files.md).

The Omarchy runner verified preview without an open document, rejection
without a write, a collision after preview, creation of the exact reviewed
bytes, opening the new file, and undo to Trash. Rust tests also exercised
local scope, symlinks, cancellation, a replaced destination folder, a
collision after staging, and refusal to undo a file with changed contents.
The locked Rust tests, JavaScript suites, and desktop build passed. Codex
automated coverage used the typed reply contract. On 29 November 2026, the
maintainer reported creating a file using Codex (Linux pilot) and seeing it
disappear from the workspace after clicking Undo.

### Ask mode guidance

Under AI-01 and NFR-05, explain the Ask mode restriction when a request
needs a supported workspace change. P2-T04 checks that the reply asks the
user to retry in Edit mode and that the Ask turn stages no proposal.

The native Omarchy runner verified the guidance with the offline
provider and confirmed that the proposed filename remained absent. Rust
tests checked the Codex reply flag and preservation of ordinary answers.
The desktop build and locked Rust and JavaScript suites passed.

### Active document in references

Under AI-01, AI-02 and NFR-04, treat an explicit reference to the active
document as already covered by the captured document context. P2-T04
checks that this reference neither blocks the turn nor widens disclosure
beyond the approved selection or editable body.

The Omarchy runner attached the open poem, displayed its editable body in
the approval dialog, and staged the offline provider’s revision. Rust
tests verified both selected and whole-body context and an independent
reference. The desktop build and locked Rust workspace tests passed.

### Creation undo suggestion

Under WS-01, CHG-01 and NFR-05, make the creation undo suggestion
dismissible. Under P2-T07, verify that it also disappears on the first
manual edit or approved Edit request targeting the created file. Keep the
suggestion available for an unchanged file after a declined request.

The Omarchy runner verified dismissal with focus returning to the
composer, retention after declined context, dismissal after approval of
an Edit targeting the file, and dismissal on manual input. It also
verified that Undo still moves an untouched file to Trash. The desktop
build and Rust and JavaScript suites passed.

### Conversation history layout

Under AI-01 and NFR-05, box user prompts, keep replies unframed, and
reserve space for overlay scrollbars. Under P2-T04, verify that new
turns and streamed replies scroll to the bottom after layout updates.

A native WebKit fixture at a 190 px pane width verified prompt borders,
reply styling, scrollbar clearance, and scrolling when history is loaded,
a turn is added, a reply streams, and the final reply arrives. The desktop
build and Rust and JavaScript suites passed. An earlier run of the broader
native conversation runner stopped after its window lost keyboard focus. On
29 November 2026, the complete native conversation runner passed, including
Ask, Edit, review, cancellation, file creation and undo, and transcript
retention and clearing.

The history renderer displays prompt and reply text without visible speaker
prefixes. The JavaScript regression covers restored and streamed messages.

On 29 November 2026, the current changes passed `cargo fmt --all -- --check`,
`cargo test --locked --offline --no-default-features`, all eight JavaScript
test files, the frontend build, and the locked offline desktop build. The
standard Rust run ignored the two environment-dependent Codex probes and the
search timing fixture; their separate evidence remains as recorded above and
in the Phase 1 plan.

### P2-08 · Omarchy release acceptance

On 29 November 2026 these checks ran on the recorded reference desktop:
Omarchy 4.5.0-3, Hyprland 0.56.2-4, Linux 7.2.15-1-omarchy, Intel Core
i5-1135G7, 16 GiB RAM, GTK 3.24.52-2, WebKitGTK 2.54.1-1, fcitx5 5.1.23-1,
Rust 1.99.1-1, and Node v26.13.1.
[CI run 46264601265](https://github.com/boomdev/offish/actions/runs/46264601265)
passed for commit `0030ae2`. That earlier run does not include commit
`7ac273a`. [CI run 46293245131](https://github.com/boomdev/offish/actions/runs/46293245131)
passed for `7ac273a` on 29 November 2026. That commit is on `main`.

`run-nested-session.py` starts nested Hyprland under
`dbus-run-session --config-file` with the system session configuration.
`<standard_session_servicedirs/>` is replaced by one empty temporary
`<servicedir>`, so desktop portals are not activatable. After the offline,
IME, and install runs, `coredumpctl list` still showed the same eight
`xdg-desktop-portal-hyprland` dumps from earlier that day, and the session
temporary directories were removed.

The offline, IME, paint, and install checks below all use the binary extracted
from `target/p2-08/candidate-a.tar.gz`. Its SHA-256 is
`b89888f850baa924a8fda10924914f2f5d204f222d9afc516a48abc2a5ef8057`.
The previous `target/p2-08/install/offish` file was not the same bytes as
the `offish` inside that archive, so the stale install directory,
`clean-build/`, `offish-omarchy-x86_64.tar.gz`, and `repeat.tar.gz` were removed. After these runs, `coredumpctl list` still
showed eight `xdg-desktop-portal-hyprland` dumps.

Two builds from clean commit `7ac273a` then produced SHA-256
`c31882c23148a612b079b526d3145a3a098484818e3a36dd34eb699bd054e277`.
`BUILD-INPUTS.txt` records `working-tree: clean`. The `offish` in that
archive is SHA-256 `fa918876df46dc09582328e221f36ac2922b32cf9981bf1694d987431404597f`.
It differs from `b89888f8…` because the committed tree removed the redundant
Mod-s keymap. The offline workflow, the Fcitx Ctrl+S check, and the
side-by-side settings check were repeated on this clean pair and passed.
The host paint figures below remain the measurement of `b89888f8…`.

**Offline workflow (P2-T03–T05 and P2-T07).**
The candidate binary passed with networking disabled:

- PASS network namespace has only loopback
- PASS Enter submits the prompt and Shift+Enter inserts a newline
- PASS transcript above pinned composer, controls and path footer
- PASS Ask uses the whole document without a selection or proposal
- PASS Ask explains how to retry a workspace change in Edit
- PASS Edit stages the whole body and opens review automatically
- PASS keyboard checkpoint popover, dismissal, and both confirmation dialogs
- PASS approval, file and folder mentions, streaming and staged acceptance
- PASS declined and cancelled grants leave the file unchanged
- PASS restored the exact pre-acceptance bytes
- PASS the active file can also be mentioned without blocking Edit
- PASS generated file preview, rejection, collision, creation, and undo
- PASS creation undo expires on dismissal, an approved Edit request, or a manual edit
- PASS local transcript survives restart and clears on request

```text
python -B plans/phases/02-ai-document-editor/run-nested-session.py \
  unshare --user --map-current-user --net \
  python -B plans/phases/02-ai-document-editor/run-omarchy-conversation.py \
  --binary target/p2-08/candidate/offish-omarchy-x86_64/offish --require-offline
```

**IME (P2-T05).** Ctrl+S immediately after a Pinyin commit was a product bug.
CodeMirror skips its keymap while `view.composing` is still true, so the
`Mod-s` binding never ran and the editor showed no save message. A capturing
keydown listener in `save-shortcut.mjs` accepts Ctrl/Cmd+S during composition,
waits until composition ends, and calls `save()` once. `preventDefault()`
keeps WebKit from handling the key. The same candidate then printed
`PASS Fcitx Pinyin composition, candidate commit, Ctrl+S and reopen`.

```text
python -B plans/phases/02-ai-document-editor/run-nested-session.py bash -c '
  set -eu
  mkdir -p "$XDG_CONFIG_HOME/fcitx5"
  cat > "$XDG_CONFIG_HOME/fcitx5/profile" <<EOF
[Groups/0]
Name=Test
Default Layout=us
DefaultIM=pinyin
[Groups/0/Items/0]
Name=keyboard-us
[Groups/0/Items/1]
Name=pinyin
[GroupOrder]
0=Test
EOF
  export GTK_IM_MODULE=fcitx
  fcitx5 -D --disable wayland,waylandim,xcb,notifications >/tmp/offish-ime.log 2>&1 &
  ime_pid=$!
  trap "kill $ime_pid 2>/dev/null || true" EXIT
  sleep 1
  fcitx5-remote -o
  fcitx5-remote -s pinyin
  python -B plans/phases/02-ai-document-editor/run-omarchy-ime.py \
    --binary target/p2-08/candidate/offish-omarchy-x86_64/offish
'
```

**Paint (P2-T02).** The release figure is the host desktop, not the nested
session. On eDP-1 at scale 1.6 the candidate window was 1386×890. Forty
samples per mode miss the 50 ms p95 target. The maintainer accepted that miss
without optimising for now.

- Live preview: p50 49.8 ms, p95 62.9 ms, max 67.0 ms. Host VmHWM 167304 kB, WebKitWebProcess 262224 kB, WebKitNetworkProcess 65456 kB, combined 494984 kB.
- Simple: p50 49.8 ms, p95 64.0 ms, max 67.3 ms. Host VmHWM 167304 kB, WebKitWebProcess 265428 kB, WebKitNetworkProcess 65456 kB, combined 498188 kB.

```text
python -B plans/phases/02-ai-document-editor/run-omarchy-paint.py \
  --binary target/p2-08/candidate/offish-omarchy-x86_64/offish
```

The same binary inside the nested 1600×900 session is the repeatable
regression measurement. That compositor's monitor scale is 1, and a launch
there opened a 1344×848 window. The 40-sample results were live preview
p50 23.3 ms, p95 38.8 ms, max 39.4 ms, and simple p50 29.6 ms, p95 39.4 ms,
max 48.2 ms. Those two 39.4 ms values are the live preview maximum and the
simple p95, and they match the runner output. The host is slower most
likely because scale 1.6 turns the layout into a larger framebuffer than
the scale-1 nested window, and the host compositor is also driving the
real panel.

```text
python -B plans/phases/02-ai-document-editor/run-nested-session.py \
  python -B plans/phases/02-ai-document-editor/run-omarchy-paint.py \
  --binary target/p2-08/candidate/offish-omarchy-x86_64/offish
```

**Distribution (P2-T06).** [ADR-0013](../../decisions/ADR-0013-omarchy-release-tarball.md)
selects the reproducible tarball. `distribution/package.py` at the repository
root leaves `apps/desktop/web/editor.js` unchanged. A dirty git tree still
builds, and `BUILD-INPUTS.txt` records `working-tree: dirty` with
`git status --porcelain`. The committed artifact is the clean pair above,
SHA-256 `c31882c23148a612b079b526d3145a3a098484818e3a36dd34eb699bd054e277`,
from revision `7ac273ae5b98ae10d0ec13da33274dd6598a6976`. An earlier dirty
pair, SHA-256 `13353562122ff977603e5e450af0949eeaabf7eb438b0110d8d62e16431a6bfa`,
was built from revision `0030ae2` plus the uncommitted tree and is the one
whose binary the host paint run used. Each pair was two builds of one tree.
The archive has 269 Cargo dependencies, 10 bundled npm packages, and 5 MPL
source snapshots.

Extracting the first archive, opening a workspace, extracting the second
archive beside it, and launching that binary with no path argument reopened
the workspace. The saved roots and the name "Kept settings" remained in
`workspaces.json`. Both archives were built from the same tree, so this shows
that settings survive a side-by-side extraction. It does not exercise an
upgrade between two different versions.

```text
python -B distribution/package.py --output target/p2-08/candidate-a.tar.gz
python -B distribution/package.py --output target/p2-08/candidate-b.tar.gz
python -B plans/phases/02-ai-document-editor/run-nested-session.py \
  python -B plans/phases/02-ai-document-editor/run-omarchy-install.py \
  --current target/p2-08/candidate-a.tar.gz \
  --next target/p2-08/candidate-b.tar.gz
```

On 29 November 2026, after the save-shortcut change, `cargo fmt --all -- --check`
passed, `cargo test --locked --offline --no-default-features` passed 63 tests
and ignored three Codex probes plus the search timing fixture, `node --test
apps/desktop/tests/*.test.mjs` passed 41 tests in nine files, `npm run build`
wrote `web/editor.js`, and `cargo build --locked --offline` finished the dev
profile.

**Maintainer session.** On 29 November 2026 the maintainer ran
`target/p2-08/clean/offish-omarchy-x86_64/offish` on a disposable copy of
the pilot fixture and reported every step passed. That covers P2-T03 pointer
review and P1-T07a–e.

With the offline provider, a selected schedule sentence and `assumptions.md`
as a reference produced one proposed change. The maintainer clicked Accept,
restored the checkpoint, sent the request again, and clicked Reject. The
accepted text changed, the restore brought the original sentence back, and
the rejection left the file unchanged. The caret stayed in place after
leaving the editor for the Files list and returning, in both the light and
dark themes. Both side panes resized by drag and by arrow keys. Tabs
switched and closed, and closing a dirty tab asked before discarding the
draft. Folder rows expanded and collapsed, the row menu opened, and File
and Edit worked with the pointer. Copy, cut, and paste moved the selected
word. Copy workspace path produced `pilot/brief.md`, and copy full path
produced the disposable absolute path. With no tabs open, the tab strip was
hidden and the editor showed its empty prompt. A fresh launch focused the
Files list. Enter opened a document, F2 renamed it, Delete moved a scratch
file to Trash, and Shift+Delete permanently deleted another. Ctrl+Tab and
Ctrl+Shift+Tab cycled tabs and kept focus in the editor. Ctrl+W closed the
active tab, with the dirty-tab confirmation. Alt+Up focused File and
Alt+Down returned. Left and Right moved between dialog buttons. Hover and
keyboard focus revealed folder creation, and both created a folder. Trash
stayed visible while the file list scrolled. Renaming the workspace to
`Manual pilot` kept the open documents, and the name was still there after
relaunch.

**P2-08 closed on Omarchy.** On 29 November 2026 the maintainer deferred
abrupt power-loss verification to Phase 7
([ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md))
and closed P2-08. The process-exit and injected-failure evidence already
recorded stays in force. Do not power off this machine for the later test.

Screen-reader speech is postponed to Phase 7 by [ADR-0014](../../decisions/ADR-0014-defer-screen-reader-verification.md).
