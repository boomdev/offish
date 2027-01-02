# Phase 1 — Core workspace

This record reflects the platform schedule at phase closeout. The current schedule defers macOS and Windows implementation and verification until after the Linux/Omarchy MVP. [ADR-0012](../../decisions/ADR-0012-omarchy-mvp-first.md)

Status: Closed on 27 November 2026 with recorded follow-up work.\
Owner: Project maintainer. Task roles below name the accountable workstream.  
Master requirements: WS-01–03, ED-01, DOC-01, NFR-01–06.  
[Master plan](../../MASTER_PLAN.md) · [Phase 0 closeout](../00-research-and-architecture/PLAN.md#12-phase-0-closeout) · [Phase 0 evidence](../../research/phase-0/README.md)

## P1-11 · Stabilization across workspace and document types

2 January 2027 · Direct Codex review and corrections. Keep the existing desktop, Rust workspace and shared provider boundaries. Pause feature delivery while exercising the following cases.

- WS-01, WS-02, ED-01, NFR-03 · Preserve the live tab on concurrent opens and recover a deliberately empty draft. Keep interrupted saves recoverable through Trash and reject invalid recovery records.
- WS-03, AI-02, NFR-04 · Share exclusion handling across search, attachments and provider reads. Check malformed policies, nested scope and recovery after correcting a rule.
- WS-01, NFR-02 · Measure search and explorer listing in a Git checkout as well as a plain folder. Avoid rescanning every Git status record for each visible file.
- CHG-02, NFR-03 · Verify multi-file recovery and undo across roots, including interruptions during publication and inconsistent journal entries.
- SHEET-01, NFR-06 · Check linked worksheet limits and simplify redundant structural edit logic under the [Phase 4 plan](../04-spreadsheets/PLAN.md).

### Review findings and corrections

The review found inconsistent checks in separate callers of the same workspace operations. Keep document state in the editor, filesystem policy and recovery in Rust, and provider protocols behind [ADR-0039](../../decisions/ADR-0039-universal-providers.md). No new dependencies or user document formats were needed.

- `document-state.mjs` shares one pending read per path and workspace generation. A delayed response cannot replace a live editor. An empty recovery draft can be loaded and saved.
- `workspace/private_storage.rs` centralizes path and file identity checks. Search checks private files before using cached results, including hard-linked aliases. Invalid exclusion patterns now block the affected subtree until repaired. Private JSON reads check the opened file and bound the read.
- A permanent folder deletion checks for busy directories and interrupted saves again after moving the folder to Trash. A waiting save verifies the workspace and parent after taking the lock. Cross-root recovery checks the stored original text and syncs already published destinations before marking a group complete. See [journal compatibility](../03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md#chg-02-transaction-and-recovery).
- `sheet/links.rs` uses one traversal for both versions of a review and enforces the remaining byte budget at the workspace reader. Acceptance checks the preview revisions again before publishing. Structural edits and named references now handle spaces between operands and operators.
- Revoking an offline conversation releases the chat lock before returning. Asynchronous workers retain their lock through shutdown. The history test that exposed the race passed 25 consecutive runs after the correction.
- Git marks now use exact and descendant lookups in the sorted status map. The previous loop scanned the whole map for each visible entry and repeatedly allocated the same prefix.

### Validation on 2 January 2027

Omarchy 4.6.3, Linux 7.3.10-6-omarchy x86_64, Intel Core i5-1135G7, Rust 1.100.1, Node 26.13.1 and npm 11.20.0.

The clean npm install, editor build and all 232 Node tests passed. A headless Chromium 159 smoke test with simulated Tauri commands opened a file twice during a delayed read, verified one tab, loaded an empty draft and saved it against the original revision with Ctrl+S.

Rust formatting, the locked desktop check and build, and the diff check passed. The locked headless suite passed 440 tests with 33 ignored by default. Both PDF isolation tests passed using the host systemd user bus. All six native binary tests passed. Headless Clippy diagnostics fell from 84 to 59 across all targets. The spreadsheet crate passed with warnings denied. The remaining desktop warnings include large enum variants, long parameter lists and nested conditions. The release fixture also reports unused native provider test support.

### NFR-02 measurements

The release backend fixture created 10,000 Markdown files of about 1 KiB each with the OS page cache warm from creation. In the Git checkout, median root open and list time went from 9.41 s to 49.6 ms during builds. The table shows separate runs after the builds finished, with 20 listings and 20 alternating warm searches per run. An empty index means the first search after clearing the application cache.

| Location | Open and list p50 / p95 | Empty index | Warm search p50 / p95 | Peak process RSS |
| --- | ---: | ---: | ---: | ---: |
| Btrfs, untracked files in this Git checkout | 20.5 / 26.0 ms | 74.5 ms | 38.0 / 47.8 ms | 24,420 KiB |
| tmpfs, plain folder | 6.0 / 10.5 ms | 61.0 ms | 32.3 / 37.5 ms | 24,804 KiB |

Run `cargo test --release --locked --no-default-features --test workspace search_timing_fixture -- --ignored --nocapture` with `TMPDIR="$PWD"` for the checkout, or with the default temporary folder for the plain case. An exploratory debug build under load reached 304.5 ms warm p95 on tmpfs. The release runs met the 300 ms backend search target. These measurements exclude the webview and rendering.

Windows, signed-in provider runs, real power-loss testing and native end-to-end UI timings remain outside this pass. The existing release gates still apply.

## P1-10 · Desktop appearance (WS-01, NFR-01, NFR-05)

Follow the system scheme and use the active Omarchy palette by default on Omarchy. Settings can select Offish's own system-aware palette on Omarchy. The theme editor copies the active palette and typography into an independent draft. Saving enables the app-local copy. Disabling it preserves the saved values and restores the underlying selection.

29 December 2026 verification. The native Omarchy build loaded the installed palette and passed the override, edit, save, disable and re-enable checks. Chromium and WebKitGTK smoke tests covered reload persistence. Chromium also covered draft cancellation and system scheme changes. All 209 JavaScript tests and six native binary tests passed. The two PDF isolation tests require a systemd user bus unavailable in the test sandbox. The Rust suite passed with those two tests filtered. The Windows desktop runtime remains unverified for this change.

Follow-up under P1-10 and P1-T07d. Let users collapse either workspace pane from its divider and toggle both with File → Focus mode or Alt+F. Restore the previous pane arrangement when leaving Focus mode. Keep visible pane resizing and keyboard navigation available. Use the active theme's accent and editor surface for the header logo.

29 December 2026 verification. Native Offish on Omarchy and Chromium passed the pane and Focus mode smoke checks. Chromium also covered mouse and keyboard resizing and navigation to a collapsed pane's button. Rendered logo pixels matched the Omarchy accent and editor surface in the native build and the built-in light and dark colors in Chromium. The locked desktop build, six native binary tests, and all 214 JavaScript tests passed.

Divider refinement under P1-T07d. Collapsed panes reclaim the full divider width and show their toggle at the editor edge. The divider buttons sit above workspace content. Native Offish and Chromium verified full-width Focus mode and hit testing where the left button overlaps spreadsheet row numbers.

Pane resizing suppresses text selection while the separator holds pointer capture. A Chromium pointer test verified both separators resize without selecting text and that an ordinary editor drag still selects words after release. The locked desktop build and all 214 JavaScript tests passed.

The header now draws the fish as vector paths with the active accent and editor surface. Chromium at 2× and native Offish on Omarchy rendered the themed vector logo.

## 1. Objectives

First milestone: open a local folder on Omarchy, edit one Markdown file in source mode, and save it offline. If another editor saves first, Offish must preserve the on-disk version and the unsaved draft. This milestone is complete when P1-T01–T03 pass.

Phase 1 exit adds restart recovery, folder operations, local search, keyboard and accessibility evidence, reproducible builds and CI.

## 2. Scope

- Three panels, keyboard navigation, an explorer, editor tabs, and local settings. The right panel gives workspace context and file status. (WS-01, ED-01, NFR-05)
- Source editing, save and reload, file watching, conflict resolution, and recovery on ordinary local folders. (WS-02, DOC-01, NFR-03)
- Rebuildable local search with visible scope and freshness. (WS-03, NFR-02)
- Omarchy acceptance, portability boundaries, fixture-based CI, and a dependency and license inventory. (NFR-01, NFR-04, NFR-06)

## 3. Out of scope

Phase 2 owns visual Markdown saves, simple syntax hiding, agent integration, proposal acceptance and checkpoints. Phase 3 owns full Git, converter and sync workflows. Later format work follows the master plan.

## 4. Prerequisites and dependencies

Phase 0 is closed with approved transfers D0-01 through D0-04. Reuse the licensed [pilot fixtures](../../research/phase-0/fixtures/pilot/) and the recorded Omarchy desktop baseline. Identify macOS and Windows verification environments before Phase 2 planning.

The accepted [desktop ADR](../../decisions/ADR-0003-desktop-and-first-editor.md) selects Tauri and CodeMirror. The [Markdown ADR](../../decisions/ADR-0001-markdown-source-preservation.md) makes source bytes authoritative. The [proposal ADR](../../decisions/ADR-0002-proposals-and-recovery.md) informs revision tracking and recovery. Development packaging follows the [license ADR](../../decisions/ADR-0004-project-license.md).

## 5. Technical design

Start with a Cargo workspace and a desktop application under `apps/desktop/`. Keep Rust workspace operations in focused modules. Extract a crate when a second caller needs the boundary. The UI sends typed requests through a narrow bridge. Rust owns authorized roots, path validation, revisions, persistence and indexing. Keep filesystem and watcher behavior behind interfaces with Linux tests first.

Carry base revision, draft and observed disk revision separately. A clean buffer can reload after an external save. A dirty buffer keeps its draft and exposes both versions for explicit resolution. A watcher signals work, while a rescan restores freshness after missed events. Saving checks the base revision, stages data on the destination filesystem, applies the required metadata policy, syncs staged data, replaces the file and syncs the parent directory. Document the race boundaries for external applications and retain recoverable copies where outcomes are ambiguous.

Preserve untouched Markdown bytes, including newline conventions and a BOM. Give invalid or unsupported input an explicit read-only state. Store private recovery and index data outside the opened folder. Pin and audit dependencies before packaging.

The first search slice uses the in-memory index described in
[ADR-0006](../../decisions/ADR-0006-phase-1-search-index.md).

## 6. Implementation tasks

| Task | Requirements | Depends on | Owner | Result |
| --- | --- | --- | --- | --- |
| P1-01 · Shell and folder opening | WS-01, ED-01, NFR-01, NFR-04, NFR-06 | Phase 0 exit (met) | Desktop | Run the locked build on Omarchy. Open a user-selected folder offline and browse it in the three-panel shell. |
| P1-02 · Source tabs and safe save | WS-02, ED-01, DOC-01, NFR-03 | P1-01 | Workspace and desktop | Open one Markdown file, edit, save and reopen. Preserve bytes outside the edit and report errors with the draft intact. |
| P1-03 · External edit handling | WS-02, NFR-03 | P1-02 | Workspace | Reload clean buffers and present both versions for dirty conflicts. Check revisions at save, coordinate Offish writers and recover watcher freshness. |
| P1-04 · Recovery and metadata | WS-02, NFR-03, NFR-04 | P1-02, P1-03 | Workspace | Verify interrupted saves, restart recovery, metadata preservation, and the local filesystem durability policy. |
| P1-05 · Explorer and settings | WS-01, WS-02, ED-01 | P1-03 | Desktop and workspace | Create, rename, move, duplicate, and recoverably delete entries where supported. Show dirty and read-only state and apply local workspace settings. |
| P1-06 · Local search | WS-03, NFR-02, NFR-04 | P1-03 | Workspace | Index authorized files, respect exclusions, refresh after changes, and rebuild the index. |
| P1-07 · Native editor acceptance | ED-01, DOC-01, NFR-01, NFR-02, NFR-05 | P1-02 | Desktop | Exercise keyboard navigation, real IME, Linux assistive technology and direct paint timing in WebKitGTK. Investigate any failure before exit. |
| P1-08 · CI, packaging and handoff | NFR-01, NFR-06 | P1-01 to P1-07 | Maintainer | Pin Rust and frontend builds, run fixture checks in CI, audit transitive terms and notices, and produce the development build and Phase 2 evidence checklist. |

## 7. Testing strategy

Automate Rust filesystem and index checks on disposable folders. Use process-level tests for simultaneous saves and interrupted recovery. Verify the normal desktop flow on Omarchy with networking disabled. Use fixture copies and record the filesystem, runtime, hardware and scale. Capture actual IME and assistive technology observations. Record repeated cold and warm measurements with p50, p95 and peak memory where applicable.

Use the [native Omarchy acceptance runner](run-omarchy-acceptance.py) for
P1-T03 clean reload, P1-T06 startup and search timings, and keyboard and
AT-SPI observations under P1-T07. Record IME and physical paint separately
from automation timings.

## 8. Acceptance criteria

| Test | Requirements | Pass criterion |
| --- | --- | --- |
| P1-T01 | WS-01, ED-01, NFR-01, NFR-04 | On native Wayland, open a local folder and Markdown tab offline. Reject reads outside the authorized folder and explain inaccessible entries. |
| P1-T02 | WS-02, DOC-01, NFR-03 | A no-op save is byte-identical. A bounded edit changes only the intended bytes on LF, CRLF, BOM and mixed Unicode fixtures. A failed save retains the draft. |
| P1-T03 | WS-02, NFR-03 | A clean tab reloads, a dirty tab keeps both versions, a stale save is refused, and two Offish writers do not silently overwrite one another. A forced missed watcher event is reconciled by a rescan. |
| P1-T04 | WS-02, NFR-03, NFR-04 | Process exits around replacement, disk-full and permission failures, symlink and identity changes, and supported mode, owner, ACL and extended-attribute cases preserve or recover the expected data. See the closeout deferral for the abrupt power-loss test. |
| P1-T05 | WS-01, WS-02, ED-01 | Explorer mutations and reopened settings preserve intended file identity and contents. Destructive operations have a recoverable path where supported and explain limits otherwise. |
| P1-T06 | WS-03, NFR-02, NFR-04 | Exclusions and authorization hold after external edits and index rebuild. On the reference hardware, record warm search p95 against 300 ms and cold explorer startup on 10,000 files against 3 s. |
| P1-T06a | WS-03, ED-01, NFR-04 | Search saved UTF-8 text across available roots. Show root, file, line, scope and scan freshness. Jump to the match without changing an unsaved draft. |
| P1-T06b | WS-03, NFR-02, NFR-04 | Revalidate the bounded in-memory index on every search, provide a rebuild action, and verify exclusions, external edits, deletes, and link containment. Measure before adopting persistent storage. |
| P1-T07 | ED-01, DOC-01, NFR-01, NFR-02, NFR-05 | Complete the source flow by keyboard, record AT-SPI behavior, commit real IME text and reload it intact, and measure keystroke-to-paint p95 against 50 ms on 50,000 words in WebKitGTK. Record any required change to the shell or target for explicit review. |
| P1-T05a | WS-01, WS-02, ED-01 | Create and rename files and folders within the workspace. Reject invalid paths and collisions without touching existing entries. An open tab and its unsaved draft follow a rename. |
| P1-T05b | WS-01, WS-02, ED-01 | Move a file or folder within the workspace, retaining open drafts. Duplicate saved files and folder trees independently. Reject collisions and unsupported entries before publishing a copy. |
| P1-T05c | WS-01, WS-02, NFR-03, NFR-04 | Move to private Trash and restore after reopening the workspace. A collision at the original path leaves both entries intact. If the filesystem cannot move the entry to Trash, leave it in place. |
| P1-T05d | WS-01, WS-02, ED-01, NFR-04 | Add multiple ordered roots from File or create a workspace from one or more folders. Preserve drafts when adding roots. Persist the workspace and restore it on normal launch. With no recent workspace, show Create Workspace above any saved tiles. Center the button by itself when the catalog is empty. Keep access scoped to registered roots. |
| P1-T05e | WS-01, WS-02, NFR-04, NFR-05 | Show an Empty Trash icon at the right edge of the Trash footer. Cancel and Escape preserve all contents. Explicit confirmation permanently removes Trash contents for the active workspace roots, with accessible confirmation, visible errors and no effect on live files or unrelated roots. |
| P1-T07a | ED-01, NFR-05 | The caret is visible in light and dark themes. Resize each side pane with mouse and arrow keys while keeping the editor usable. Close active and background tabs, with confirmation before discarding a dirty draft. |
| P1-T07b | WS-01, ED-01, NFR-05 | Expand and collapse the Files tree, open row actions with the three-dot button, switch and close document tabs, and operate the File and Edit menus by pointer and keyboard. With no open tabs, hide the strip and center the prompt in the editor pane. Verify commands preserve workspace scope and unsaved drafts. |
| P1-T07c | WS-01, WS-02, NFR-05 | On launch with a workspace and no open document, focus the Files tree. Navigate visible tree rows with arrow keys. Enter opens the selected document. F2 opens rename. Delete confirms a move to Trash. Shift+Delete separately confirms permanent deletion. Open drafts retain their existing protections. |
| P1-T07d | ED-01, NFR-05 | Alt+Left/Right moves through panes and dividers. Files reveals the active document. The editor restores its caret. Details focuses its first available button. Alt+Up focuses File, and Alt+Down returns to the last workspace control. Left/Right moves between dialog buttons. Ctrl+W closes the focused editor pane’s active tab, including files shown with a read-only message, with the existing draft protection. Ctrl+Tab and Ctrl+Shift+Tab cycle through open tabs in display order and wrap in both directions. Rapid presses keep focus in the editor pane. |
| P1-T07e | WS-01, WS-02, NFR-05 | Show folder creation actions on hover and keyboard focus, and create entries in the chosen folder. Keep Trash visible while the tree scrolls. Rename the workspace without disturbing its roots or open drafts, and keep the new name across relaunch and in the workspace chooser. |
| P1-T08 | NFR-01, NFR-06 | Locked builds and fixture checks pass in CI. The development package and notices match the audited dependency set. Record Windows and macOS environments and owners for Phase 2. |

## 9. Risks and open questions

| Risk | Owner | Resolution |
| --- | --- | --- |
| External writers can race the final revision check | Workspace | Define and test the supported guarantee and conflict behavior in P1-T03 and P1-T04. |
| File replacement changes metadata or loses state after a power cut | Workspace | Resolve on Omarchy before Phase 1 exit. Record portability limits for Phase 2. |
| Omarchy composition or paint behavior fails the editor target | Desktop | Resolve at P1-T07. Reopen the desktop ADR if essential criteria fail. |
| Search or packaging needs a new dependency | Workspace or maintainer | Compare maintenance, license and portability before adopting it. Record the audit at P1-T08. |

## 10. Deliverables and definition of done

A runnable Omarchy development build, locked dependencies, automated tests and CI, native desktop evidence, documented save and recovery guarantees, and a Phase 2 handoff. The maintainer reviews P1-T01–T08 and any proposed exceptions before Phase 1 exit.

## 11. Progress tracking

| Task | Status | Evidence or remaining work |
| --- | --- | --- |
| P1-01 | Native offline check passed | The maintainer completed the Omarchy workflow with networking disabled. Backend tests pass for scoped reads and path confinement. |
| P1-02 | Implemented, native smoke passed | The native keyboard save kept all original bytes plus one insertion. Btrfs tests pass for no-op saves, localized LF and CRLF/BOM edits, mode bits and invalid input. |
| P1-03 | Native conflict checks passed | Open buffers rescan disk periodically. Backend tests pass for stale writes and competing Offish handles. The maintainer verified native clean reload and both conflict resolution actions. The notification-loss check follows the introduction of a filesystem watcher. |
| P1-04 | Process-level checks passed | Btrfs process-exit tests pass before and after replacement. Tested ownership, group, mode, POSIX access ACLs and user attributes are preserved. Injected disk-full and permission errors preserve accepted bytes. Abrupt power-loss testing is deferred to Phase 7 by [ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md). |
| P1-05 | Implemented, native smoke passed | The maintainer verified create and rename (P1-T05a) and confirmed move, duplicate, and recoverable Trash in the native app (P1-T05b–T05c). The maintainer also confirmed that the Omarchy workspace smoke test passed (P1-T05d and workspace naming in P1-T07e). |
| P1-06 | Complete | Multi-root search, exclusions, revalidation, and index rebuild passed automated checks. Native search result navigation passed. Warm search reached 125.4 ms p95 and explorer startup reached 1824.1 ms p95 on the 10,000-file fixture. |
| P1-07 | Native keyboard checks passed | The native runner verified keyboard navigation, save, and AT-SPI focus. Speech, real IME and direct WebKitGTK paint timing are tracked in Phase 2. |
| P1-08 | Development archive built | Locked local builds and suites pass. The archive contains the executable, dependency inventory and collected notices. The handoff records the remaining CI, distribution and platform checks. |

27 November 2026, Omarchy Btrfs. The locked Rust build and six backend tests passed. The pinned npm
dependencies installed from the local cache and the editor bundle built.
The Wayland launch stopped at GTK initialization in the command sandbox.
The later native runs are recorded in the acceptance pass below.

The maintainer reported a successful native smoke test on Omarchy and
identified caret contrast, pane resizing, and tab closing as usability
follow-ups. P1-T07a covers the follow-up checks.

### P1-T03 and P1-T04 follow-up

- The maintainer confirmed that **Use disk version** and **Keep draft and
  save** both worked in the native Omarchy app.
- On Omarchy Btrfs, a child process exited after journaling and after pathname
  replacement. Reopening recovered the draft in the first case and
  recognized the committed bytes in the second. An external edit after the
  first exit stayed on disk until the draft was explicitly saved.
- Preserved the tested UID, GID, mode, POSIX access ACL and user extended
  attribute across replacement. A separate save into a directory with a
  default ACL left the original file's no-ACL policy intact.
- Injected ENOSPC before writing and EACCES after journaling left the
  original file intact. The latter retained the durable draft.
- A process exit leaves the kernel running. Abrupt power-loss verification
  is Phase 7 under [ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md).
  Non-cooperating writers
  retain the final check-to-rename race documented in ADR-0002.


### P1-T05a explorer follow-up

The Omarchy Btrfs tests verify creation, rejection of invalid names and
links, no replacement of existing entries, and saving against the original
revision after both file and enclosing-folder renames. An unresolved save
recovery draft blocks a file rename. Frontend tests verify that tab remapping
retains the draft and revision, leaves unrelated tabs alone, and refuses a
destination already open in another tab. The locked desktop build and
frontend bundle passed. The maintainer confirmed the native walkthrough.


### P1-T05b–T05c explorer follow-up

- Move preserves the file revision and keeps open drafts attached to the
  same tab. The backend takes directory locks in stable order and requests
  a no-replacement rename. A destination conflict, invalid path, or move
  into a descendant leaves the source in place.
- Duplicate copies saved bytes into a private staging directory and publishes
  only after the copy succeeds. Linked and special entries in the source
  tree cause duplication to fail. A copied file has its own identity.
- Trash records the original path before moving the entry into private
  recovery storage outside the workspace. Restore works after reopening
  the workspace and refuses to overwrite. Cross-volume Trash and restore
  require filesystem support for atomic rename. An unsupported rename fails
  with the source intact. Empty Trash is covered by P1-T05e below.
- On Omarchy Btrfs, all 13 Rust tests passed, including file and folder
  restore after reopening and collision preservation. Frontend remapping
  tests, editor bundle and locked desktop build passed. The maintainer
  later confirmed all three actions in the native app.

### P1-T05e Empty Trash

- The Files footer opens a separate irreversible-action confirmation. The
  purge uses the active workspace's registered roots and existing root-scoped
  Trash. Shared roots have shared Trash. Unavailable roots are reported.
- Verification on 29 November 2026 passed the editor bundle, nine Node
  test files, rustfmt, locked headless Rust suite, native build and Cargo
  type check. The headless Rust suite passed 69 tests with four existing
  ignores. Clippy passed through the system binary with pre-existing warnings.
- A headless Chromium smoke test with mocked Tauri IPC checked icon position,
  Cancel, Escape, duplicate submission, error and retry, successful
  confirmation and the existing Trash button. Rust tests used disposable
  roots to verify permanent deletion, retries, unavailable-root reporting
  and preservation of live and unrelated files, including a symlink target.


### P1-T05d multi-folder workspaces

Offish saves the ordered root list and last workspace in its local application
configuration. **File → Close Workspace** clears the last selection and
returns to saved workspaces. **File → Exit** retains the last selection.

On 2026-11-27 the locked desktop build and Rust and JavaScript suites passed.
The tests cover restoring the catalog, clearing the last selection while
retaining saved entries, root order and deduplication, same-named files under
different roots, and unavailable roots. A native launch in the coding sandbox
failed during GTK initialization.

A frontend smoke test with a mocked Tauri bridge confirmed the creation
button in both chooser states and confirmed that a restored workspace
skips the chooser.

The maintainer confirmed the native Omarchy workspace smoke test passed.
The smoke test covered creation, rename, and restore after relaunch.

To repeat the check, start with an empty Offish configuration and verify
the centered creation button and multiple folder selection. Open a file and type without
saving, then add a folder and check that its root appears below the existing
roots while the draft remains open. Save, exit, and relaunch without a folder
argument. Confirm the same roots reappear in order. Choose **File → Close
Workspace**, check that the saved tiles appear below **Create Workspace**,
and reopen the workspace from its tile.

### P1-T06 local workspace search

**Edit → Find in Workspace** and Ctrl+Shift+F search saved UTF-8 text in
the available roots. Results show the root, relative path, and line number.
Selecting a result opens its tab and highlights the match if it still
aligns with the open text. Search focuses the first result, Up and Down
move between results, and Enter opens the focused result. Ctrl+Shift+F
returns focus to the query while the dialog is open. **Rebuild Index**
discards cached text and scans the roots again.

The locked build and Rust and frontend suites passed. Rust tests cover
ordered multi-root matches, nested ignore rules, private paths, symlinks,
invalid input, external edits and deletion, and rebuild. Frontend tests
verify UTF-16 coordinates and the fallback when a draft has moved a
match. A mocked-bridge check verified search dialog invocation, result
display, and opening a result. It also verified first-result focus, Up and
Down at both ends of the list, and query focus when there are no matches.

On 27 November 2026, a release backend run on Btrfs and an Intel Core
i5-1135G7 searched 10,000 files of roughly 1 KiB each. An empty index
scanned in about 77 ms. Across 20 alternating warm queries with zero and
100 matches, p50 was 30 ms and p95 was 45 ms. The OS page cache was warm
from fixture creation. These are backend timings. They exclude GTK,
bridge and rendering latency.

Run the timing fixture with
`TMPDIR="$PWD" cargo test --locked --no-default-features --release search_timing_fixture -- --ignored --nocapture`.
The maintainer confirmed native Up/Down navigation and opening a search
result, and that Ctrl+Shift+F returns focus to the query from the results.
The [acceptance run](#phase-1-acceptance-pass) records end-to-end timings
and host peak memory.

### Phase 1 acceptance pass

On 27 November 2026, the locked desktop build, 22 Rust tests and all four
JavaScript suites passed. A frontend check against a disposable on-disk
file used a mocked Tauri bridge and CodeMirror view with real editor state.
It verified clean reload of a BOM/CRLF Unicode document after external
replacement and preservation of a dirty draft and the competing disk
version on a subsequent external write.

The 10,000-file release backend fixture measured 72 ms with an empty index.
Warm search was 30 ms p50 and 35 ms p95. Opening and listing the root took
1.7 ms p50 and 2.4 ms p95. Peak RSS for the backend test process was 21 MiB.
The fixture was on Btrfs and the OS page cache was warm from fixture creation.

The maintainer's native Omarchy run reached a usable 10,000-file explorer
in 1817.7 ms p50 and 1824.1 ms p95 across five launches, passing the 3 s
target. The successful follow-up launched in 1789.5 ms and verified
clean reload, keyboard tab switching and save, and AT-SPI focus. The
save preserved all original bytes plus one typed insertion. Search result
navigation and opening passed. Across 20 warm queries, time from the
keyboard request to the AT-SPI result status was 93.5 ms p50 and
125.4 ms p95, passing the 300 ms target. Offish host peak RSS was
167776 KiB (about 164 MiB).

The maintainer repeated the native run with networking disabled
(`--startup-runs 1 --search-runs 2`). P1-T01 passed. The 10,000-file
explorer became usable in 1797.1 ms. Clean reload, keyboard save and
navigation, AT-SPI focus, and opening a search result passed. The two warm
queries measured 113.5 ms p50 and 123.7 ms p95 through the AT-SPI status.
Offish host peak RSS was 161184 KiB (about 157 MiB).

GTK failed to initialize in the coding sandbox. Hyprland IPC and the user
D-Bus connection for AT-SPI were also unavailable. For the native run,
use a terminal in the active Omarchy session with `hyprctl`, `wtype`, and
Python GObject bindings for AT-SPI installed:

```sh
npm --prefix apps/desktop run build
cargo build --release --locked
python plans/phases/01-core-workspace/run-omarchy-acceptance.py
```

The runner uses an isolated configuration and disposable fixture. It
measures cold process startup against a warm filesystem cache and warm
search from the keyboard request to the accessible status. It checks
external clean reload and keyboard focus via AT-SPI. Host peak RSS excludes
the WebKit subprocesses. Let its temporary window keep keyboard focus.
Use `--search-only` to run the search measurements independently of the
clean-reload and save checks.
The maintainer deferred real IME commit and reload because only the Belgian
keyboard layout is configured on the reference machine. Keep the acceptance
check for a session with a composing input method.

A CodeMirror model check on a 50,000-word CRLF fixture verified exact Unicode
insertion and undo. The sandbox still could not reach Hyprland or the user
D-Bus, so it could not measure native paint. Earlier native AT-SPI focus
results still apply to the tested keyboard flow. Screen-reader speech moves
to [Phase 2 native acceptance](../02-ai-document-editor/PLAN.md#8-acceptance-criteria).

### P1-T07b workspace UX

The Files pane expands folders in place and uses one floating menu for each
row’s actions. Tabs carry an active indicator, unsaved marker and close
button. The File and Edit menus use the normal workspace operations.
Opening an outside file requires a workspace switch and refuses to discard
unsaved tabs. Clipboard commands use GTK plain text, and tab switching keeps
the editor’s undo history.

Fourteen Rust tests passed on Btrfs, including picker confinement and link
rejection. Frontend tests cover popup placement, tab remapping and pane
sizing. The editor bundle and locked desktop build passed. The acceptance
pass records the keyboard workflow that subsequently ran on Omarchy.
Detailed picker, clipboard and pointer checks carry into native release
acceptance.

A mocked-bridge frontend check verified that the strip starts empty, gains
a tab when the first document opens, and becomes empty again when the last
tab closes. The empty-state CSS hides the strip and centers the editor prompt.

On 30 November 2026, a native pointer regression check used 120 files in an
isolated Omarchy session. With the overlay scrollbar visible after scrolling,
the previous build intercepted a click on the three-dot action. A 1.5 rem
inline-end gutter moved the action clear of the scrollbar. Clicks at the center
and near the outside edge of the updated button both opened the row menu.

### P1-T07c keyboard follow-up

The Files pane starts at 260 px and still resizes within the available
window width. Arrow navigation follows visible rows and skips unsupported
entries. Enter opens, F2 renames, and Shift+F10 opens row actions. Delete
confirms a move to Trash. Shift+Delete confirms a separate permanent
deletion. Both operations close affected tabs after confirmation and warn
that unsaved edits in those tabs will be discarded. The backend uses
the workspace’s private Trash as its removal stage. If it cannot move
an entry there, the entry stays in place.

Fifteen Rust tests and the frontend tests passed. These include keyboard
command selection, permanent removal with no restore point, and preserving
a linked directory outside the workspace. The native acceptance pass later
verified tree focus, arrow navigation, and opening rows by keyboard.

The automatic tab close follow-up passed the frontend and locked Linux
builds, 225 JavaScript tests, and six Rust explorer tests. Native Linux
verification covered cancellation, trashing an open file, permanently
deleting a folder with open descendants, restoring tabs and a draft after
a failed operation, and deleting the last open file.

A mocked-bridge frontend check verified that launch focuses the first
available Files row and that Up and Down work immediately. It also verified
that focus falls back to the pane when all roots are unavailable.


### P1-T07d pane navigation

Alt+Left and Alt+Right step across Files, its divider, the source editor,
the Details divider, and Details. Files focuses the active document and
expands any collapsed ancestors. Editor focus leaves the current selection
intact. Details takes focus only when it has an enabled, visible action.
Alt+Up focuses File and Alt+Down returns to the latest workspace focus stop.

Frontend tests cover navigation order and ancestor paths. The editor bundle
and locked desktop build passed. The native acceptance pass verified
keyboard travel from the editor to the Files tree; caret restoration carries
into native release acceptance.

A mocked-bridge frontend check verified that a read-only message takes
focus in the editor pane and Ctrl+W closes its tab. The check also covered
key repeat and focus in the Files pane.

The GTK window handles Ctrl+Tab and Ctrl+Shift+Tab before focus traversal.
Rust tests verified the forward and shifted key mappings. A mocked-bridge
frontend check sent 30 consecutive requests and verified wraparound and
editor focus. The maintainer confirmed both shortcuts worked on Omarchy
after retesting the rapid-switching and reverse-cycling fix.

### P1-T07e folder actions and workspace naming

The folder row actions create files and folders in the chosen root or
subfolder. The tree scrolls independently of its Trash footer. Workspace
rename saves a display name in the existing catalog without switching
workspaces or reopening documents.

On 2026-11-27 the editor bundle, locked desktop build, 18 Rust tests,
and JavaScript suites passed. The new tests cover Enter on a focused
row action and persisting the name through reopening and adding roots.
GTK initialization blocked the coding sandbox’s native smoke test. On
Omarchy, the maintainer confirmed the workspace naming flow as part of the
workspace smoke test. To repeat the sidebar checks, try the actions on a
hovered root and a keyboard-focused subfolder, scroll the tree with Trash
in view, and rename the workspace
using the pencil at the right edge of the Files pane while a draft is open.
Confirm the name survives relaunch and is shown in the saved workspace chooser.

### Phase 1 closeout review

The maintainer closed Phase 1 on 27 November 2026. The closeout accepts the
tested Omarchy development build, offline workflow, process-level recovery
evidence, and local build and test results. Phase 2 takes the remaining
release checks. Abrupt power-loss verification is Phase 7 under
[ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md).

| Check | Transfer | Evidence and gate |
| --- | --- | --- |
| P1-T03 external changes | Phase 2, Workspace | Periodic rescans already detect external changes in the Phase 1 build. When a filesystem watcher is introduced, verify rescan recovery after a dropped notification. |
| P1-T07 screen-reader speech | Phase 7, Desktop | On 29 November 2026 the maintainer postponed spoken screen-reader checks until the Omarchy workflow is useful for daily work ([ADR-0014](../../decisions/ADR-0014-defer-screen-reader-verification.md)). The Omarchy AT-SPI focus observations remain part of Phase 1 evidence. Keyboard operation stays a Phase 2 gate. |
| P1-T07 real IME | Phase 2, Desktop | Test composition, commit, and save and reopen when a composing input method is available. |
| P1-T07 direct paint timing | Phase 2, Editor | Measure native keystroke-to-paint against 50 ms p95 on the 50,000-word fixture under P2-T02. The model and earlier frame-proxy checks remain supporting evidence. |
| P1-T07a–P1-T07e desktop interaction details | Phase 2, Desktop | On 29 November 2026 the maintainer passed the pointer, caret, pane, tab, menu, clipboard, file, shortcut, folder, Trash, and workspace-rename checks on a disposable pilot copy. The record is in the Phase 2 P2-08 evidence. |
| P1-T08 CI, notices and supported platforms | Phase 2, Release | Verify the remote workflow and review distribution notices before release. Record named macOS and Windows environments and owners before the cross-platform pilot. |
| P1-T04 abrupt power loss | Phase 7, Workspace | On 29 November 2026 the maintainer moved the power-cut test to Phase 7 ([ADR-0015](../../decisions/ADR-0015-defer-power-loss-verification.md)). Phase 1 evidence covers process exit and injected errors. Do not power off the development machine for this test. |

The locked local build and Rust and JavaScript suites passed. The local
development archive was assembled at
`target/phase-1-closeout/offish-development-linux-x86_64.tar.gz`.
The archive contains the release executable, both lockfiles, an inventory
of the 265 Cargo dependencies in the Linux normal dependency graph, seven
npm packages that contribute to the editor bundle, collected license
texts and notices, and five MPL source snapshots. The executable in the
archive matches the release build and resolves its system libraries on
the development machine. The Omarchy MVP archive is the reproducible
tarball in [ADR-0013](../../decisions/ADR-0013-omarchy-release-tarball.md).
Signing and a system package remain Phase 7.

The main-branch GitHub Actions run could not be verified from the local
session. The [Phase 2 plan](../02-ai-document-editor/PLAN.md) carries that
check, the native acceptance work and the cross-platform release gates.
