# Phase 3 — Versioning and interoperability

Status: Draft · 29 November 2026\
Owner: Project maintainer\
Master requirements: GIT-01, IO-01, IO-02, SYNC-01, WS-01–WS-03, DOC-01, REF-01, AI-01, AI-02, CHG-01, NFR-01, NFR-03–NFR-06\
[Master plan](../../MASTER_PLAN.md) · [Phase 2](../02-ai-document-editor/PLAN.md) · [Phase 0 evidence](../../research/phase-0/README.md) · [ADR-0012](../../decisions/ADR-0012-omarchy-mvp-first.md)

## 1. Objectives

After the Omarchy MVP, the maintainer can see Git state without a terminal,
import a Word file into an editable Markdown document, read a PDF well
enough to correct uncertain extraction through review, and export a separate
DOCX or PDF without replacing the working file. An ordinary synced folder
is checked before any dedicated sync connector exists.

The phase is complete on Omarchy when P3-T01–T14 pass. macOS and Windows
are not part of this phase.

Prioritize the [document collaboration plan](DOCUMENT_COLLABORATION.md) for large-document Ask and review. Its DC phases extend AI-01 and AI-02 with separate acceptance evidence. Existing P3 gates retain their IDs.

Schedule the [AI Chat follow-up](CHAT_FOLLOW_UP.md)
after the accepted P3-02 commit work. Prioritize workspace Ask, explicit
attachments and streaming before the optional AI correction in P3-07.
The DOCX converter and offline PDF extraction have independent gates.
The [native provider sessions plan](AI_PROVIDER_SESSIONS.md) follows
P3-16. The architecture is approved for prototyping under
[ADR-0022](../../decisions/ADR-0022-native-provider-sessions.md) and has
separate implementation and rollout gates.
[DC-33U](UNIVERSAL_PROVIDERS.md) established the shared provider
interface for all platforms. Follow [ADR-0039](../../decisions/ADR-0039-universal-providers.md)
for new integrations and qualify native workspace access separately.
The [workspace AI access plan](WORKSPACE_AI_ACCESS.md) governs folder
disclosure, default workspace research, and reviewed changes.

## 2. Scope

- **GIT-01, WS-01.** Detect a repository that contains the workspace. Show
  branch and file status in the explorer. Offer explicit local commit.
  Accepting an AI proposal does not create a commit.
- **GIT-01.** Show a file diff and recent history. Push, pull, and clone
  stay explicit network actions and come after local commit works.
- **IO-01, DOC-01, WS-02.** Import one DOCX into a new Markdown file that
  uses the Offish Markdown profile. Keep the original DOCX. Report lost
  comments, tracked changes, and layout. Extracted images use relative links.
- **IO-01, REF-01.** Extract PDF text in reading order when the text layer
  is reliable. Run offline OCR for scanned or image-only pages. Flag pages
  whose order is uncertain. Keep the source PDF distinct from any notes.
- **IO-01, CHG-01.** Optional correction of a PDF extraction is a reviewed
  proposal. It cannot write the workspace by itself.
- **AI-01, AI-02, WS-03, NFR-04, NFR-05.** Improve AI Chat on Omarchy with
  workspace Ask, explicit inline attachments, streamed answers and private
  chat sessions. Put file-specific controls in the center pane. See the
  [AI Chat scope and acceptance cases](CHAT_FOLLOW_UP.md).
- **IO-02.** Export DOCX and PDF to a separate destination. The working
  Markdown file stays in place. Overwrite requires confirmation. Report
  font and layout substitutions against one documented style mapping.
- **SYNC-01.** Exercise one OS-synced folder on Omarchy with offline edits
  and a conflict. Write down how sync, version history, and backup differ.
  Do not add a vendor connector.
- **NFR-03, NFR-04, NFR-06.** Importers and exporters run with resource
  limits and cannot follow links outside the workspace. GPL-family
  converters stay outside the Offish binary. Fixtures and loss reports are
  versioned.

## 3. Out of scope

XLSX, PPTX, OpenDocument, and HTML import or export belong to later phases.
Multi-file proposals require coherent review, conflict handling and crash
recovery before rollout. A template designer, page layout, and
headers and footers stay deferred. Screen-reader verification and the
power-cut test stay in Phase 7
([ADR-0014](../../decisions/ADR-0014-defer-screen-reader-verification.md),
[ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md)).
macOS and Windows ports wait for the decision in
[ADR-0012](../../decisions/ADR-0012-omarchy-mvp-first.md). Dedicated
Dropbox, Drive, or OneDrive connectors are not this phase. AI commit
messages, signing, hooks, submodules, and worktrees are not exposed until
a later task records a separate decision.

## 4. Prerequisites and dependencies

Phase 2 tasks P2-01–P2-09 are complete on Omarchy. The maintainer accepted
the Linux MVP on 29 November 2026. Implementation of this phase can start.

Reuse the Markdown profile, single-file review, checkpoints, and the rule
that accepting a proposal has no Git side effect
([ADR-0001](../../decisions/ADR-0001-markdown-source-preservation.md),
[ADR-0002](../../decisions/ADR-0002-proposals-and-recovery.md)).
Phase 0 already passed a Git root, status, and ignore probe (P0-T09) and a
DOCX and PDF baseline (P0-T14). Those probes are constraints, not the
phase result. [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md)
records the P3-04 converter decision and the reading-order threshold for
the misordered Phase 0 fixture.

GPL-family Pandoc and Poppler stay outside the application, as recorded in
Phase 0. Tesseract and its English data may be invoked as separate local
programs. Any new dependency needs a license and redistribution check
before it is packaged ([ADR-0004](../../decisions/ADR-0004-project-license.md)).

## 5. Technical design

Rust owns path checks, conversion requests, loss reports, and Git
operations that change the workspace. The desktop shows status, reports,
and review. Converters run offline with read-only input snapshots and
bounded output under [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md).
Only Offish publishes validated results. Git commands run as separate
processes with a bounded workspace view and a timeout. Only explicit
push, pull, or clone can open the network.

**Git.** Discover the repository root that contains each workspace root.
Do not follow a symlink out of the workspace to decide that root. Status
is read-only. Commit is a separate confirmed action with a message the
user can see before it runs. The commit includes only paths inside the
workspace that the user selected. Offish journals, checkpoints, and chat
storage stay out of the commit. If `git` is missing, the explorer says so
and the rest of the editor still works.

**Import.** The original DOCX or PDF remains in place and is labelled as
the source. The Markdown derivative is a new file. The loss report names
the converter and version, the source hash, extracted assets, and each
unsupported feature that was dropped. Publish the new derivative, assets,
and report together as an import directory using a no-replace rename.
The DOCX import dialog lets the user choose a local source and an existing
destination folder in an open workspace root. File and folder action menus
open the same dialog. A folder action preselects that destination.
Name the Markdown after the selected DOCX, changing only its extension.
Keep the byte copy and loss report in the import folder's `source/`
subfolder. Keep image paths relative to the Markdown file.

**Workspace references.** Open a standalone PNG in a read-only viewer
using the same confined image reader as Markdown preview. Open SVGs with
Preview and read-only Source modes. Every folder
has an actions menu. Removing a root changes workspace registration and
preserves the other roots' routing keys and open drafts.

**PDF.** Prefer the embedded text layer when it is present. OCR runs only
for pages without a usable text layer, and only through a local engine.
A page with uncertain order is marked in the derivative and in the report.
The published threshold for "uncertain" is part of P3-04, before any AI
correction is enabled. An AI correction is an ordinary reviewed edit
against that derivative, with the page reference visible.

P3-07 starts from the imported Markdown derivative. For the Omarchy
acceptance slice, the user selects one source page and requests a correction
with an image-capable Codex model. Render that page from the preserved
PDF copy through the isolated converter. Bind the proposal to the matching
page body and its saved derivative revision. Show the source page in review
and use the existing checkpoint flow for acceptance. Keep page labels and
layout or readability warnings visible. The import report continues to
describe the original extraction.

**Export.** The destination is chosen by the user and is not the working
Markdown path. An existing destination file is overwritten only after
confirmation. The export report lists style substitutions. One mapping
covers headings, lists, links, pipe tables, and workspace images. Features
outside that mapping are reported rather than invented.

The P3-08 follow-up adds a format-specific template picker to export and
template management under File → Settings. Offish stores imported
reference DOCX documents and PDF print stylesheets in local application
data. The qualified P3-08 templates remain available as built-in
defaults. Template selection uses the existing export isolation and
publication checks. Authoring templates and editing page layouts inside
Offish remain deferred.

**Synced folders.** The first check uses a folder the operating system is
already syncing. Offish does not log in to a sync vendor. The written
strategy says: sync copies the files a person put in that folder, history
in Offish is checkpoints plus Git when a repository exists, and backup is
a separate copy that can be restored without the sync client. Private
Offish data stays outside the synced tree.

## 6. Implementation tasks

| Task | Requirements | Depends on | Owner | Result |
| --- | --- | --- | --- | --- |
| P3-01 · Git detection and status | GIT-01, WS-01 | Phase 2 explorer | Workspace | A workspace inside a repository shows branch and changed, added, and untracked files. A normal folder shows no Git marks. Ignore rules hide ignored paths. Missing `git` is an explicit empty state. |
| P3-02 · Local commit | GIT-01, NFR-04 | P3-01 | Workspace | The user reviews the paths and message, then creates one commit. Accepting a proposal does not commit. Private Offish data is not in the commit. |
| P3-03 · History and diff | GIT-01 | P3-01 | Desktop | A selected file shows its Git diff and a short list of commits that touched it. This view does not change the file. |
| P3-04 · Converter decision | IO-01, IO-02, NFR-03, NFR-06 | Phase 0 P0-T14 | Maintainer | [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md) records the converter commands, reference package versions, license boundary, containment and publication requirements, and reading-order threshold. Qualify the toolchain on native Omarchy. |
| P3-05 · DOCX import | IO-01, DOC-01, WS-02 | P3-04, Markdown profile | Workspace | Import produces a profile Markdown file, relative images, the preserved DOCX, and a loss report. Detect comments and revisions before conversion and report the losses. The Markdown contains the text before supported pending edits. |
| P3-06 · PDF text, order, and OCR | IO-01, REF-01, NFR-03 | P3-04 | Workspace | Text-layer pages and scanned pages are covered. Uncertain reading order is flagged. OCR is offline. The source PDF is unchanged. |
| P3-07 · Reviewed PDF correction | IO-01, CHG-01, AI-01 | P3-06, P3-13–P3-15 | Desktop and agent | A correction is a proposal against the derivative and shows source page references. Rejecting it leaves both the PDF and the derivative unchanged. |
| P3-08 · DOCX and PDF export | IO-02, NFR-03 | P3-04, P3-05 | Workspace | Export writes a separate file, asks before overwrite, leaves the Markdown unchanged, and reports style substitutions. Pin the PDF engine and record its expected style substitutions before enabling export. |
| P3-09 · Explicit Git network actions | GIT-01, NFR-04 | P3-02 | Workspace | Push, pull, and clone are separate confirmed actions. They are the only Git operations that open the network. Failure leaves the local commit in place. |
| P3-10 · Synced-folder check | SYNC-01, WS-02 | Phase 2 save path | Workspace | One OS-synced folder survives an offline edit and a conflicting remote change without losing the unsaved draft. The sync, history, and backup note is published in this plan. |
| P3-11 · Omarchy acceptance | NFR-01, NFR-05, NFR-06 | P3-01–P3-10, P3-12–P3-16 | Maintainer | The maintainer runs P3-T01–T14 on Omarchy and records the results. Unpack the release tarball, check the converter exclusion from the payload and binary linkage, and record the artifact hash. |
| [P3-12 · File footer and chat status](CHAT_FOLLOW_UP.md#p3-12--file-footer-and-chat-status) | AI-01, NFR-05 | Phase 2 editor | Desktop | File controls follow the editor. Chat shows actionable status. |
| [P3-13 · Workspace Ask and Edit](CHAT_FOLLOW_UP.md#p3-13--workspace-ask-and-edit) | AI-01, AI-02, NFR-04 | Phase 2 approval and search | Desktop and agent | Start Ask or Edit without a file open, attach context explicitly, and let the agent research within an approved scope. |
| [P3-14 · Inline file and selection attachments](CHAT_FOLLOW_UP.md#p3-14--inline-file-and-selection-attachments) | AI-01, NFR-05 | P3-13 | Desktop | Insert, edit, navigate and remove inline attachments by keyboard and pointer. |
| [P3-15 · Stream Codex answers](CHAT_FOLLOW_UP.md#p3-15--stream-codex-answers) | AI-01, CHG-01, NFR-04 | Phase 2 Codex adapter | Desktop and agent | Stream visible answer text and validate edit candidates before review. |
| [P3-16 · Chat tabs, history and follow-up context](CHAT_FOLLOW_UP.md#p3-16--chat-tabs-history-and-follow-up-context) | AI-01, WS-03, NFR-04 | P3-13–P3-15 | Desktop and agent | Each chat has its own resumable context, transcript and deletion action. |

## 7. Testing strategy

Use synthetic fixtures with known bytes, plus the existing pilot where a
Markdown document is the source. Keep third-party documents out of the
repository unless their license allows redistribution.

Git tests cover a normal folder, a repository, a nested repository, an
ignored file, a detached binary, and a commit that must not include the
checkpoint directory. An acceptance test creates a proposal, accepts it,
and checks `git status` for an uncommitted change.

DOCX fixtures cover headings, a list, a link, a pipe-table-sized table, and
one image. One fixture contains a comment, a pending insertion, and a
pending deletion. The report names both loss categories. The derivative
excludes the comment and insertion and retains the text marked for deletion.
PDF fixtures cover single-column text, the Phase 0 two-column case, and a
scanned page. Test unavailable containment, missing tools or OCR data,
timeout and process cleanup, resource limit failures, and interrupted
publication. Compare source and existing destination bytes after failure or
cancellation. Export tests also compare the working Markdown hash before and
after export.

Test that converters run offline and cannot read host files outside their
explicit read-only mounts. Keyboard operation is required for
status, commit, import, export, and review. Screen-reader speech is not a
Phase 3 gate.

## 8. Acceptance criteria

| Test | Requirements | Pass criterion |
| --- | --- | --- |
| P3-T01 · Git status | GIT-01, WS-01 | Explorer marks match `git status` for the fixture repository. A non-repository workspace has no Git marks. Ignored files stay hidden. |
| P3-T02 · Commit boundary | GIT-01, CHG-01 | A confirmed commit records only the selected workspace paths. Accepting a proposal leaves the commit history unchanged. Private Offish directories are absent from the commit. |
| P3-T03 · DOCX import | IO-01, DOC-01, NFR-03 | The original DOCX is byte-identical. The new Markdown opens in the editor and preserves headings, lists, links, tables, and image links on the fixture. The loss report names dropped comments and tracked changes. Pending insertions are excluded and pending deletions retain their text. The derivative, assets, and report appear together. |
| P3-T03a · Import destination and reference files | IO-01, WS-01, WS-02, NFR-05 | Import from File and a folder actions menu. Pick a workspace destination in the dialog and verify the bundle appears there. Open a PNG directly and from Markdown. Remove a root and reopen the workspace to verify it stays removed while the remaining routes and drafts still refer to the same files. |
| P3-T04 · PDF extraction | IO-01, REF-01 | The text-layer fixture keeps its words. The scanned fixture is read by offline OCR. The two-column fixture is visibly marked uncertain under the ADR-0023 geometry rule. The single-column control passes unflagged. If geometry unavailable for usable text, page is flagged uncertain; retained text and page number with reason appear in both derivative and loss report. The source PDF is unchanged. |
| P3-T05 · PDF correction review | IO-01, CHG-01 | A proposed correction can be rejected with no write. Accepting it changes only the derivative and creates a checkpoint. The correction review shows visible source page references. |
| P3-T06 · Export | IO-02, NFR-03 | DOCX and PDF exports appear only at the chosen destination. The working Markdown bytes are unchanged. A second export to the same path asks before replacing it. The report lists substitutions. Record the selected PDF engine version and expected substitutions, and verify that declining replacement preserves the existing export. |
| P3-T07 · Network Git | GIT-01, NFR-04 | Push, pull, and clone do not run unless the user confirms that action. A failed push keeps the local commit. No other Git command opens a network socket. |
| P3-T08 · Synced folder | SYNC-01, WS-02 | An offline edit and a conflicting external copy leave the unsaved draft recoverable. The published note distinguishes sync, Offish history, and backup. |
| P3-T09 · Read-only file Git view | GIT-01, NFR-04, NFR-05 | From a file's workspace action, inspect its saved Markdown diff against HEAD and up to ten recent commits for that path. Handle clean, new, and unavailable file states. Opening, refreshing, or dismissing the view leaves the working file, draft, index, and refs unchanged. The view works by keyboard on Omarchy. |

The [AI Chat acceptance cases](CHAT_FOLLOW_UP.md) define P3-T10–T14.

## 9. Risks and open questions

| Risk or decision | Owner | Evidence or decision needed |
| --- | --- | --- |
| Git library or the system `git` binary | Workspace | P3-01 uses the system `git` binary with `--no-optional-locks`. Status does not refresh the index. |
| DOCX converter command | Maintainer | Decided in P3-04: Pandoc 3.11 (GPL-2.0-or-later) as isolated subprocess. See [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md). |
| PDF reading-order threshold | Workspace | ADR-0023 records the geometry rule and fixture replay. P3-T04 verifies the user-visible warning, including when geometry is unavailable. |
| PDF engine and version pinning | Workspace | P3-08 qualified Pandoc 3.11, WeasyPrint 70.0, and the Offish print template with Liberation fonts. See [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md#export-p3-08). |
| Subprocess containment (Omarchy) | Workspace | P3-04 qualifies Bubblewrap and systemd user services on the reference host. P3-05 and P3-06 verify the implemented bounds and failure paths before enabling conversion. |
| Release artifact inspection | Maintainer | Must unpack release tarball, verify GPL tools absent from payload and linkage, record artifact hash. Block release until complete. |
| Which synced client to use on Omarchy | Maintainer | Name the client before P3-T08. If none is installed, record that gap instead of skipping the written strategy. |
| Commit identity and signing | Maintainer | P3-02 may use the existing `user.name` and `user.email`. Signing and AI commit messages stay out until a separate decision. |

## 10. Deliverables and definition of done

Deliver the Git status and local commit flow, DOCX import, PDF extraction
with an order flag, reviewed PDF correction, DOCX and PDF export, the
synced-folder note, and the fixture loss reports. The maintainer accepts
P3-T01–T14 on Omarchy before the phase is complete. Known limits at the
start of the phase are one-file review, no vendor sync connector, and no
claim that a power cut was tested.

## 11. Progress tracking

| Task | Status | Evidence or next check |
| --- | --- | --- |
| P3-01 | Complete on Omarchy | System `git status --porcelain=v2 --no-optional-locks` reports branch, changed, added, and untracked files. A normal folder has no marks. Ignored paths are hidden. A missing `git` program is reported as unavailable. A symlinked directory does not inherit an outside repository. |
| P3-02 | Complete on Omarchy | P3-T02 passed. Explicit confirmation committed one reviewed saved file, preserved unrelated staging and the editor draft, and refreshed Git history and badges. Proposal acceptance left Git refs and the index unchanged. |
| P3-03 | Complete on Omarchy | P3-T09 passed with a real Git repository, native keyboard navigation, and unchanged file, index, HEAD, and editor draft. |
| P3-04 | Decision complete on Omarchy | [ADR-0023](../../decisions/ADR-0023-converter-toolchain.md#validation-and-reconsideration) records converter and containment feasibility evidence. Product checks belong to P3-05, P3-06, and P3-08. Release artifact inspection belongs to P3-11. |
| P3-05 | Implemented and checked on Omarchy | A native Offish test imported a selected DOCX into a subfolder under a different workspace root, verified the original bytes and bundle, and opened the Markdown. The same check opened a standalone PNG, verified folder menu destination selection, and removed roots while preserving the other root's draft and files. |
| P3-06 | Complete on Omarchy | P3-T04 passed with Poppler 26.11.0 and Tesseract 5.5.5 in the isolated converter. The mixed fixture covered embedded text, offline OCR, two-column uncertainty and a single-column control. The desktop import showed the warning and opened the derivative in the editor. File and folder action bundles and shared DOCX import bundles preserved the source bytes. |
| P3-07 | Checked on Omarchy | Desktop review passed with a rendered source page, rejection without a write, and acceptance with a checkpoint. The signed-in mixed fixture also passed reject, accept and restore. One post-fix run failed at provider completion for the second proposal and three subsequent attempts passed. The provider failure cause remains unconfirmed. See the [P3-07 verification](#p3-07--reviewed-pdf-correction). |
| P3-08 | Complete on Omarchy | P3-T06 passed for separate DOCX and PDF output, explicit replacement confirmation, source preservation, and the visible style substitution report. [Export verification](#p3-08--docx-and-pdf-export). |
| P3-09 | Planned | Explicit push, pull, and clone. |
| P3-10 | Planned | One OS-synced folder and the sync, history, and backup note. |
| P3-11 | Planned | Maintainer pass of P3-T01–T14 on Omarchy. |
| P3-12 | Complete on Omarchy | P3-T10 passed. The center footer works with long paths and keyboard checkpoint controls. Completed chats omit routine status and reference counts. |
| P3-13 | Verified on Omarchy | P3-T11a/b passed on the earlier route. The default Codex route passes native search and edit capture through its installed code-mode host. The maintainer verified workspace search and both edit review decisions in the desktop. [Native session evidence](AI_PROVIDER_SESSIONS.md#linux-codex-workspace-tools). |
| P3-14 | Completed | P3-T12 passed with the native offline conversation probe and composer regressions. [Inline file and selection attachments](CHAT_FOLLOW_UP.md#p3-14--inline-file-and-selection-attachments). |
| P3-15 | Completed | P3-T13 passed with the pinned offline runtime and native conversation probe. [Stream Codex answers](CHAT_FOLLOW_UP.md#p3-15--stream-codex-answers). |
| P3-16 | Completed | P3-T14 passed with the native chat-tabs probe and host isolation and migration regressions. [Chat tabs, history and follow-up context](CHAT_FOLLOW_UP.md#p3-16--chat-tabs-history-and-follow-up-context). |

### P3-07 · Reviewed PDF correction

The send action requires the rendered preview for the current derivative
revision and selected page. The host checks the previewed source path and
hash against the preserved PDF and import report before sending. An
isolated correction turn keeps its chat lease and interruption record
without invalidating the ordinary Codex thread. Invalid UTF-8 offsets are
rejected before the proposed range is sliced.

The Omarchy desktop test used a disposable two-page bundle with garbled
Markdown on page 2. The preview and review showed the source page. Reject
preserved the derivative. Accept saved the corrected text and reported a
checkpoint. The PDF copy and import report remained byte-identical. The
signed-in P3-T05 backend test used the mixed import fixture with Codex CLI
0.177.1 and GPT-6.2 Sol. Passing runs corrected the two-column order,
preserved the PDF and report, and restored the derivative from a checkpoint.
Formatting, the locked build, 230 headless Rust tests, 84 frontend tests,
and the 22 strict PDF isolation checks passed.

### P3-08 · DOCX and PDF export

The Omarchy desktop exported a saved Markdown fixture through File and the
native Save As picker to a DOCX inside the workspace and a PDF outside it.
Both export reports appeared. Declining replacement preserved the previous
file bytes and confirmation replaced the chosen export. The source
Markdown and image stayed byte-identical. The maintainer independently
confirmed that both DOCX and PDF export worked in Offish.

The P3-T06 renderer test ran through Bubblewrap and a transient systemd
user service with Arch `pandoc-cli` 3.11-94, `python-weasyprint` 70.0-1,
and `ttf-liberation` 2.1.5-2. The DOCX contained heading styles, numbered
lists, a linked relationship, a pipe table with a cell break, and an
embedded raster image. Poppler verified PDF text, links, an embedded
raster image, and embedded Liberation Sans fonts. Host tests verified
refusal of changed destinations and safe cleanup on cancellation.

```sh
cargo test --locked --no-default-features --lib p3_t06_native_renders_docx_and_pdf_with_styles_links_and_image -- --ignored --nocapture
```

The locked desktop build, formatting, 234 headless Rust tests, and
84 frontend tests passed. Windows export remains outside the Omarchy
qualification.

### P3-08 follow-up evidence

The template picker uses a separate session for each opening. Tests delay
list, validation, and import responses across format switches and dialog
reopens. The template library tests cover failed catalog publication,
directory sync, and copy deletion, with recovery after reopening the
library. The stylesheet tests reject malformed and resource-dependent
files and accept nested page rules.

The locked desktop build, formatting, the full no-default-features Rust
suite, and 102 frontend tests passed. Both native converter tests passed
with the qualified Pandoc and WeasyPrint versions. A desktop smoke test
exported an unopened Markdown file to PDF from its file-tree action.
In an isolated desktop profile, a seeded PDF template remained available
after a restart. Removing it selected the built-in profile and deleted
only the stored copy. The native GTK Add template interaction could not
be completed by the desktop automation. Template import and export were
verified through the Rust library and native converter tests.

### P3-02a · Bind the local commit preview

The first P3-T02 work package extends the existing read-only file Git view
with the captured HEAD and exact saved revision used to compute its patch.
Reuse the current file snapshot and revision checks. A later commit action
can compare these values before acting on the user's review. Test a saved
edit with unchanged HEAD, a moved HEAD, and preservation of the index and
saved bytes across preview reads.

Verified on 30 November 2026. The fixture changed the saved revision without
advancing HEAD, then committed only an unrelated path while the selected
Markdown file stayed staged. The second preview reported the new HEAD and
the same saved revision, patch, and file history. All nine Git tests,
formatting, the locked desktop type check, and the diff check passed.

### P3-02b · Publish one confirmed local commit

Implement the backend transaction under [ADR-0018](../../decisions/ADR-0018-confirmed-local-git-commit.md).
The P3-T02 backend gate verifies saved-byte fidelity, explicit branch and
revision checks, a one-path commit tree, preserved unrelated staging,
busy-index handling, and a read-only preview. The desktop confirmation
will use the accepted backend in a separate package.

Backend review passed on 30 November 2026. Disposable Git fixtures verified
that the commit matches the reviewed bytes, preserves staging on other
paths, and rejects stale reviews, a newly staged selected entry, unsupported
index modes, and active content transformations. The checks also covered
ordinary v4 and SHA-256 indexes, disabled hooks and fsmonitor, and a Git
subprocess retaining a pipe past the deadline. After three Cursor attempts,
Codex fixed a timeout on empty saved Markdown and added a regression test.
All 25 Git tests passed. The full headless Rust suite passed 89 tests with
four existing ignores. Formatting, the locked type check, and the diff check
also passed. Desktop confirmation and native P3-T02 verification remain open.

### P3-02c · Confirm one local commit in the desktop

Extend the Markdown Git details dialog with a single-file commit review.
Show the workspace path, reviewed branch, saved diff, and user-entered
message before the user explicitly commits. Route the exact preview through
the active workspace and pass the runtime's private path exclusions to the
backend. Disable duplicate submission, distinguish verified publication
from rejection and uncertainty, and refresh Git details and explorer marks
after a verified commit without reloading the editor draft.

P3-T02 requires a disposable native fixture with a saved change and an
unrelated staged file. Verify cancel, explicit confirmation, stale review,
unchanged working files, draft preservation, and no implicit Git commit on
proposal acceptance. Cover outcome handling and duplicate submission with
automated tests. Keep the P3-T09 read-only path and keyboard controls intact.

Verified on 30 November 2026 in an isolated Omarchy session. Cancel and
stale confirmation left HEAD unchanged. A reviewed commit updated only
the selected file and left the working bytes, unsaved draft, and unrelated
staging intact. The clean refresh retained the commit ID and updated the
file badge and history. A disposable Rust fixture verified that accepting
a proposal changed the selected file without changing HEAD or the index.
The controller tests cover late responses and uncertain review blocks
across files and workspace changes. After three Cursor attempts, Codex
corrected the workspace association of late uncertainty warnings.
All 55 Node tests and 91 Rust tests passed, with four existing Rust ignores.
Formatting, the locked type check, the desktop build, and the diff check
passed.

### P3-01 · Nested file badge follow-up

P3-T01 must also pass when the explorer lists a directory below the Git
root. Git's NUL-delimited porcelain v2 status names are repository-relative.
Convert those names to paths relative to the listed directory before matching
row marks or ignore rules. Retain folder rollups, and cover modified, staged
new, untracked, clean, and ignored rows in a real nested repository fixture.

Verified on 30 November 2026 with the rebuilt debug binary in an isolated
Omarchy session. A disposable repository showed M, A, and ? on file rows
two folders deep, retained M on the enclosing folders, showed no mark for
the clean file, and hid the ignored file. The full headless Rust suite
passed 73 tests with four existing ignores. Formatting, the locked native
build, and diff checks passed. The maintainer launched Cursor directly for
this correction, so its implementation usage was unavailable to the wrapper.

### P3-03 · Read-only file Git view

Use the selected workspace Markdown path and the existing workspace path boundary. Compare the saved bytes to the same path at a captured HEAD and show up to ten HEAD-reachable commits touching that path. This is history for the current path. New paths without a HEAD entry display their state and any matching history. Provide clean, no-repository, missing-Git, and unsupported-content states. Keep the query bounded and local. The preview disables repository diff drivers, text conversions, filters, and fetches. A keyboard-accessible dialog triggered from the existing file actions presents the plain-text diff and history.

On 30 November 2026, the native acceptance check used a locked debug desktop build and a disposable repository in the nested Omarchy session. Keyboard navigation opened the view through Shift+F10 and through the file's action button. The patch showed the saved file against HEAD and excluded a separately staged version and unsaved draft. The commit subject appeared, Refresh reloaded the patch, and both Escape and Close returned focus to the trigger. File bytes, index bytes, HEAD, and the unsaved draft were preserved. Rust Git fixtures also covered literal paths, nested workspace roots, path confinement, configured Git filters, and the ten-commit cap.

The editor build, 46 Node tests, 72 Rust tests with four existing ignores, formatting check, locked native build, and diff check passed. System Clippy completed with existing warnings. After three supervised backend stalls, Codex implemented the backend under the workflow fallback. A supervised desktop attempt stalled, and the maintainer then launched Cursor directly to implement the desktop view. Codex reviewed and accepted the resulting changes. The manual run has no wrapper usage record.

### P3-09 · Markdown commands and Word review round trips

DOC-01, ED-01, IO-01 and IO-02. Add the same slash menu to Preview and Source. Extend the Markdown profile with a clickable table of contents and inline review annotations. Preserve the earlier import policy in the historical P3-05 record. New imports retain supported comments and pending text edits and continue to report unsupported Word review constructs.

Verify keyboard filtering and insertion in both modes, editable source and clickable TOC entries, selection comments across save and reopen, and accept/reject for tracked insertions, deletions and replacements. Inspect native OOXML fields, comment ranges and revision elements in an exported package and reimport it through the ordinary conversion path. Retain the converter isolation and file publication rules from ADR-0023.

Extend the Markdown controls under DOC-01 and ED-01. Verify slash command ranking and Heading submenu navigation, reversible selection formatting, cell-focused table editing and structure operations, and preview link activation and workspace document selection. Retain source-span edits and the existing workspace access boundary.

The frontend build and 191 Node tests passed. Chromium with a simulated workspace bridge verified both Preview styles, including heading and list formatting, slash navigation, table operations, link activation and workspace document selection. Native Linux WebKitGTK verified clicking a plain-text cell, moving to the next row with the arrow key, and saving both edits with exact surrounding Markdown in a table without outer pipes. The locked Linux build, Rust formatting and diff checks passed. The full Rust run hit two PDF tests that require a systemd user manager. The remaining suite passed with 407 tests and 33 existing ignores.

The selection toolbar follow-up under ED-01 passed the frontend build and 192 Node tests. Chromium verified the new toolbar order, the Chat shortcut hint, the shared add and edit link icon, popup dismissal and undoable link deletion in both Preview styles.

A second ED-01 follow-up moved Normal text after the six heading levels and made numbered-list conversion increment item markers. The frontend build and 193 Node tests passed. Chromium verified both changes in both Preview styles.

The table follow-up under DOC-01 and ED-01 uses icon buttons at the focused row and column. Validate editable cell spans against the Markdown parser so that inline markup, sparse rows and preceding closed blocks do not prevent in-place editing.

Chromium verified icon alignment, row and column operations, cell clicking and arrow navigation, heading order and sequential list numbering in both Preview styles. Native Linux WebKitGTK saved edits to a formatted cell and an implicit empty cell in a table below a fenced block. The surrounding Markdown bytes were preserved. The frontend and locked Linux builds, 193 Node tests, and 409 Rust tests passed. The same two systemd-dependent PDF tests were excluded from the Rust run.

The link follow-up under ED-01 covers caret navigation and editing in Preview, and reuses chat's workspace result rows in the link picker. Verify that long result lists scroll without moving the editor actions.

The frontend and locked Linux builds and 194 Node tests passed. Chromium verified caret motion, selection, editing and deletion, opening links, matching chat result rows, and a single scrolling result list with 20 records at a 420-pixel viewport height in both Preview styles. Native Linux WebKitGTK crossed a link with unmodified arrows in both directions and saved text entered on either side while preserving the link.

The table navigation follow-up under ED-01 moves the caret out of the table at its edges, preserving the blank separator before any prose added below. The comment popup uses a trash icon with the Delete comment label. The frontend and locked Linux builds and 197 Node tests passed. Chromium verified keyboard entry and exit, preserving a cell edit, writing below a table at EOF, and deleting a comment in both Preview styles. Native Linux WebKitGTK entered a table from the keyboard, edited a cell, exited downward, and saved the new paragraph and the cell update.

The next ED-01 follow-up keeps link destinations concealed during label editing and lets Tab enter visible floating controls. Workspace filename suggestions in the link editor and chat rank prefix matches before substring matches and show each path on a separate line.

The frontend build, 197 Node tests, and 410 Rust tests passed. The two systemd-dependent PDF tests were excluded from the Rust run. Chromium verified character movement and editing within a label, Tab focus for link, selection and review tools, link opening, and the shared two-line result layout in both Preview styles. Native Linux WebKitGTK saved an edited label with its destination intact and displayed the prefix match first in both pickers with 24 competing substring matches.

The comment follow-up under DOC-01 and ED-01 groups comments by their visible text anchor, retains each comment as an independent Markdown annotation, and supports editing, adding and deleting comments from the same popup. Verify horizontal keyboard navigation into commented text and keep link delimiters hidden during label editing.

The frontend and locked Linux builds, 198 Node tests, and the focused Rust review-export test passed. Chromium verified bracket-free link editing, horizontal keyboard entry into commented text, editing and adding notes, and deleting one note while its thread stays visible in both Preview styles. Native Linux WebKitGTK reached the comment controls with left and right arrows and saved an edited note while preserving the original anchors and creation dates.

The floating controls follow-up under DOC-01 and ED-01 covers arrow navigation and focus styling, compact containing-folder paths in the link picker, and deleting text with its affected comments in one undoable edit.

The frontend and locked Linux builds and 201 Node tests passed. Chromium verified toolbar arrows, hover-equivalent focus borders, folder-only paths, and comment cleanup with Backspace, Delete and Undo in both Preview styles. Native Linux WebKitGTK verified toolbar focus movement and saved a deletion with the associated comment markers and metadata removed.

The UI follow-up under ED-01 keeps formatting delimiters hidden while editing a link label in Preview and moves each comment's edit and delete controls into its author and date header. The frontend and locked Linux builds and 201 Node tests passed. Chromium verified rendered link formatting, label edits, and the placement and function of both header actions in both Preview styles.

The formatting follow-up under DOC-01 and ED-01 adds source-preserving underline, inline-format shortcut and selection states, and keyboard submission for comments. Verify the distinction and spacing between comment and chat controls.

The frontend and locked Linux builds and 203 Node tests passed. Chromium verified all three shortcuts, active inline-format buttons, equal toolbar gaps, distinct comment and chat icons, and Enter and Shift+Enter in the comment form in both Preview styles. Native Linux WebKitGTK saved an underlined selection using Ctrl+U and a two-line comment using Shift+Enter and Enter.

The Preview follow-up under ED-01 gives selection and link toolbar buttons a shared height and uses CodeMirror cursor commands to cross hidden inline syntax. Nested inline formatting states use the selected text beneath the delimiters. The frontend and locked Linux builds and 204 Node tests passed. Chromium checked both Preview styles, including Shift+Arrow selection and existing link, comment and table navigation. Native Linux WebKitGTK saved edits on opposite sides of formatted text after crossing it with the left and right arrows.

The selection toolbar follow-up under DOC-01 and ED-01 marks existing links and comment threads as active. The comment button opens the thread when the selection overlaps one anchor and is disabled for selections with multiple anchors. The frontend and locked Linux builds and 205 Node tests passed. Chromium verified partial link labels, partial and reversed comment selections, multiple comments on a single anchor, and distinct anchors in both Preview styles.

The document tab bar uses matching sizes and styles for Review text and the Preview/Source toggle under ED-01. The frontend build and 205 Node tests passed. Chromium verified the controls with tracking enabled and with enough open tabs to show the tab scrollbar.

The clean frontend build and 180 Node tests passed. Chromium verified slash filtering and keyboard selection in Source and Preview, TOC navigation, review highlights and acceptance. A separate Chromium run of the app shell with simulated workspace calls verified comment creation, the review dialog, the tracking toggle and the visibility of annotations in Source.

The isolated Pandoc 3.11 round trip verified a native TOC field, a comment spanning two paragraphs, inserted and deleted runs, and reimport of all three kinds of data. Word calculates page numbers when the exported field is updated. Microsoft Word itself and the Windows runtime were outside this verification run.

The locked Linux desktop build and the full no-default-features Rust suite passed with 407 tests and 33 ignored. The isolated DOCX/PDF export fixture also passed. Rust formatting and diff checks passed.
