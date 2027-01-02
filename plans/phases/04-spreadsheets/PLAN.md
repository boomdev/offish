# Phase 4 — AI-native spreadsheets

**First desktop draft** · P4-01 through P4-04 · Codex implementation and verification · 27 December 2026

The [spreadsheet editing and interoperability follow-up](#12-spreadsheet-editing-and-interoperability) adds P4-05 through P4-08. Cursor implements and validates this work package. Codex reviews and accepts it.

[ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md) selects the [Offish Sheet v1 specification](FORMAT.md) and IronCalc for the first [Phase 4](../../MASTER_PLAN.md) desktop slice. The [isolated Rust experiment](spikes/toon/README.md) established feasibility. The [shared Rust engine](../../../crates/sheet) now powers desktop editing and AI proposals. Keep the [first release checks](../../MASTER_PLAN.md#first-release-sequence) after feature work.

## 1. Objectives

Create a small budget, change a quantity in **Live View**, inspect the formula in **Source**, then save and reopen offline. A person or AI reviewing the file should be able to tell exactly which input changed and how the total is calculated.

## 2. Scope

Use [budget.sheet](fixtures/budget.sheet) as the common example. Open a copy in a workspace folder. Live View opens by default. Selecting D9 shows `=SUM(D5:D7)` in the formula bar while the grid displays 1250.

|   | A | B | C | D |
| --- | --- | ---: | ---: | ---: |
| 1 | Annual budget | | | |
| 2 | | 2026 | | |
| 5 | Desk | 2 | 150 | 300 |
| 6 | Chair | 4 | 50 | 200 |
| 7 | Monitor | 3 | 250 | 750 |
| 9 | Total | | | **1250** |

Blank rows are omitted here for readability. The grid retains the original coordinates.

- **Workspace** (WS-01/02) — New Spreadsheet creates an empty sheet. Support open, save, reopen, dirty state, draft recovery and external change detection.
- **Editor** (ED-01) — Reuse the mode button and Alt+M for Live View and editable CodeMirror Source. Both share one draft and undo history.
- **Grid** (SHEET-01) — Click or use arrows to select. Type to replace, F2 to edit, Enter or Tab to commit and move, Escape to cancel, Delete to clear. Provide row and column headers, visible focus and a formula bar.

## 3. Out of scope

The first desktop draft deferred multiple sheets, row and column insertion, formatting, charts, sorting, named ranges, CSV/XLSX exchange and broad Excel compatibility. Section 12 defines the requested follow-up. The local demo needs no provider. AI file creation and cross-file spreadsheet proposals remain future work.

## 4. Prerequisites and dependencies

Use the [desktop architecture](../../decisions/ADR-0003-desktop-and-first-editor.md) and [recovery contract](../../decisions/ADR-0002-proposals-and-recovery.md). [Phase 0](../../research/phase-0/README.md) demonstrated IronCalc recalculation and compared dense storage options. The desktop uses the same pinned MIT-licensed toon-format 0.7.0 and ironcalc_base 0.9.1 as the experiment. Keep IronCalc’s Unicode data notices in both packages.

## 5. Technical design

**Format.** Follow [Offish Sheet v1](FORMAT.md) for the complete file contract, validation rules, calculation semantics and source edits. [sparse.sheet](fixtures/sparse.sheet) combines isolated cells, skipped rows and columns, table holes, separate formulas and all three merge shapes. New files start with `version: 1`. Derived totals, selection and viewport stay out of the file.

- `data` contains standalone upper-case A1 addresses and named tables. The header `items[3]{row,A,B,C}` declares three records. The first field of each record is its positive spreadsheet row number. Remaining fields map to the listed spreadsheet columns. Skips are valid. Names identify blocks in Source only.
- An absent cell or a table `null` leaves the address free. An empty string occupies it. Numbers are finite. Text such as `"002"` and `"=B5"` stays literal. Reject duplicate keys, duplicate columns, invalid coordinates and conflicting assignments across blocks, cells and formulas.
- `formulas` maps addresses to formula strings starting with `=`. Retain exact expressions, including errors. A cycle or divide-by-zero must remain editable and saveable.
- `layout` carries optional merge ranges and declarative styles. Merges use A1 rectangles such as `"A1:D1"`. Reject overlapping merges or occupied cells other than the top-left anchor, including formulas. Preserve styles on blank cells. The experiment checks preservation and merge rules only. Rendering and formatting controls are deferred.

**Editing.** Recognise the dedicated `.sheet` extension. Rust validates and applies edits against the current draft revision. A grid edit patches the corresponding source entry, preserving unrelated text. Switching views commits any pending cell edit to the draft without saving to disk. A toggle alone leaves every byte untouched.

**Calculation.** Start with finite numbers, text, same-sheet A1 references, parentheses, `+ - * /` and `SUM` over a rectangle. In the grid, a leading `=` enters a formula and a leading apostrophe forces text. Recalculate after each committed edit. Show division by zero, cycles and unsupported formulas as cell errors. Preserve the expression. Allow no scripts, file access or network functions.

**Recovery.** Malformed TOON, duplicate keys, invalid addresses or unknown fields keep the draft in Source with a location and explanation. Prevent invalid saves and stale grid edits. Open newer format versions read-only. Never discard an invalid draft on tab switch.

**AI editing.** Follow [ADR-0039](../../decisions/ADR-0039-universal-providers.md). Use one saved sheet as the active Ask or Edit target, or select a sheet in the Edit target picker. Check the target displayed in chat. The dedicated route sends an overview of that saved revision. The provider can request more cells from that sheet until it has enough information. The ordinary editor limit of 16 MiB applies. Additional attachments and general workspace tools are outside this route.

Codex and the JSON exchange used by Cursor and OpenCode share [typed batches and instructions](../../../apps/desktop/src/sheet.rs) and [paged worksheet reads](../../../apps/desktop/src/sheet/research.rs). Offish validates every operation against one snapshot, constructs the source patch and separates direct changes from recalculation in review. Only acceptance writes a checkpoint and the new revision. Ask has no write operation.

## 6. Implementation tasks

1. **P4-01** — Prove that a typed Rust model can load the TOON fixture, calculate with IronCalc, patch individual source values, save and reopen offline. Compare results with the [earlier alternatives](FORMAT_COMPARISON.md). The resulting decision is [ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md).
2. **P4-02** after P4-01 — Create, open, edit in Source, validate, save and reopen the new file type.
3. **P4-03** after P4-02 — Add the editable grid, formula bar, recalculation and shared mode switch. This completes the local demo.
4. **P4-04** after P4-03 — Let Ask explain D9 from its inputs. Let Edit propose a typed change to B5. Show the direct edit and resulting totals separately. Follow [workspace research](../../decisions/ADR-0033-workspace-research.md) for authorised reads without cumulative quotas. Require explicit acceptance before writing.

## 7. Testing strategy

For P4-01 run isolated Rust tests for parsing, calculation, targeted edits, stale patches and reopening temporary copies. Verify LF and CRLF byte preservation. Test keyboard navigation, focus, undo across modes and invalid drafts in the editor. Run the repository build and test sequence, then repeat the offline demo on Omarchy and Windows. Record platform versions and any unverified paths.

## 8. Acceptance criteria

| Check | Expected evidence |
| --- | --- |
| P4-01 round trip | No-op loads and saves preserve every byte. Replace B5 from 2 to 3. Only the quantity token changes, D5 becomes 450 and D9 becomes 1400. Reopen and verify. |
| P4-01 failure recovery | Reject overlaps and broken table shapes without touching the source. Keep formulas with division by zero or cycles. Repair and recalculate. |
| Live View → Source → Live View | Change B5 to 3 in the grid, then C6 from 50 to 60 in Source. D6 becomes 240 and D9 becomes 1440. Undo returns to 1400. Redo, save and reopen at 1440. |
| Desktop recovery | Break TOON, switch tabs and return to the intact draft. An external edit blocks a stale save. |
| AI review | Reject leaves the file untouched. A stale proposal cannot apply. Accept checkpoints the change and restore recovers the original. |

## 9. Risks and open questions

The [earlier comparison](FORMAT_COMPARISON.md) covers six alternatives to the selected format. TOON combines explicit addresses with compact tables, but the same sheet can be encoded in many ways. Preserve existing blocks and patch exact source spans. Never repack the document on save. Test a far-away address without allocating intervening cells. Keep IronCalc’s binary model separate from the source. Recheck parser conformance, source locations, portability and dependency maintenance before shipping.

## 10. Deliverables and definition of done

The local milestone ends with a working offline budget, a documented format, regression tests and recorded demo results. P4-04 adds reviewed AI edits. The broader Phase 4 release gates remain separate.

## 11. Progress tracking

| Task | Requirements | Status |
| --- | --- | --- |
| P4-01 | SHEET-01, NFR-02/03/06 | Feasibility and [format decision](../../decisions/ADR-0034-spreadsheet-format.md) accepted on 24 December 2026. |
| P4-02 | WS-01/02, NFR-03 | Implemented · Desktop file support, validation and Source editing |
| P4-03 | ED-01, SHEET-01, NFR-01/05 | Implemented · Editable grid, recalculation and Linux offline demo |
| P4-04 | AI-01/02, CHG-01/02, NFR-04 | Implemented · Ask, paged reads, batch Edit and checkpoint review tested with scripted replies |

### P4-01 acceptance evidence

The reference `@toon-format/toon` 4.4.0 strict decoder accepted the sample with LF and CRLF. On Omarchy Linux x86_64 with Rust 1.100.1, the [Rust package checks](spikes/toon/README.md) passed with 20 tests, rustfmt and Clippy with warnings denied. The shared budget recalculated from 1250 to 1400 to 1440.

All ten independent checks passed on the corrected code. These covered trailing spaces that previously redirected edits or caused a Unicode panic, literal error text versus calculation errors, large numeric display, blank separators and conflicting cell definitions. A separate temporary test checked 96 edits across 24 combinations of LF/CRLF, final newline and trailing spaces. Every intermediate file matched the expected bytes and each reopened sheet recalculated correctly.

One unoptimized 30,000-cell run took 296 ms to parse and 458 ms to replace a value and recalculate. The experiment rebuilds the entire model per edit. Measure optimized performance before selecting an update strategy for Live View. The original experiment did not cover new cell insertion, deletion, desktop recovery or native Windows behavior.

The [sparse example](fixtures/sparse.sheet) passed strict reference decoding with Linux and Windows line endings. On a temporary copy of the Rust experiment, changing D3 from 60 to 65 changed D1 from 180 to 195 and D8 from 200 to 205. Only the D3 token changed. Duplicate definitions at D3, D8 and F8 and a non-anchor value at C1 were rejected separately. The [formula examples](FORMAT.md#4-formulas-and-results) reflect observed IronCalc 0.9.1 behavior.

### Desktop verification · 27 December 2026

On Omarchy Linux x86_64 with Rust 1.100.1, Node 26.13.1 and WebKitGTK, the normal debug desktop build ran in an isolated headless Wayland session. A keyboard run opened a temporary copy of the budget, navigated to B5, entered 3, exercised undo, redo and Alt+M, saved and restarted. The reopened grid showed B5 = 3, D5 = 450 and D9 = 1400. The file retained its formulas.

An additional temporary test harness in the native webview inspected D9's formula, cancelled a draft, committed B5 on switching views, changed C6 in Source and verified D6 = 240 and D9 = 1440. Undo gave 1400 and redo restored 1440. It verified that an invalid draft blocked saving, survived switching tabs and returned to Live View after repair. A new sheet saved `=6*7` with a displayed value of 42. A simulated proposal for B5 from 3 to 4 showed D5 from 450 to 600 and D9 from 1440 to 1590 separately. Preview left the saved file untouched. The normal build contains no harness.

- [Engine tests](../../../crates/sheet/tests/desktop.rs) cover token preservation with LF and CRLF, sparse edits, table holes, conversion, clearing, covered cells, errors and repair.
- [Workspace and AI tests](../../../apps/desktop/src/agent/tests/sheets.rs) exercise lifecycle, conflicts, future versions, Ask, Edit, type checks, rejection, stale revisions, acceptance and checkpoint restoration. Scripted responses exercise Codex and Cursor reply handling. OpenCode on Linux uses the same JSON exchange as Cursor. No signed-in provider was called.
- The frontend build passed. All 134 Node tests passed with `node --test apps/desktop/tests/*.test.mjs` and with `--test-concurrency=1`. Concurrent runs during compilation intermittently failed in the existing Markdown preview suite.
- `cargo test --locked --offline --no-default-features -- --test-threads=2` passed 354 tests with 32 ignored. PDF isolation tests required the host user service bus. The original [P4-01 tests](spikes/toon/README.md) passed all 20 cases against the shared crate.
- `cargo fmt --all --check`, `cargo build --locked --offline`, `cargo check --locked --offline -j 1` and `git diff --check` passed. Clippy completed with warnings in the existing desktop code. Offline dependency notice collection covered 294 Linux and 255 Windows MSVC packages, including the IronCalc data notices. This checks packaging inputs only.

### Remaining platform and provider checks

1. On Windows, build from the repository root using the [development instructions](../../../README.md#run-on-windows). Repeat the budget acceptance table on copies with LF and CRLF. Check keyboard focus, Source repair, save, reopen and an external write before save.
2. On each supported provider and OS, open an unchanged saved copy, check the chat target and ask “How is D9 calculated?” Expect 1250 from the three products. In Edit request “Set B5 to 3”. Verify the direct input and both recalculated values, reject and compare the file byte for byte.
3. Request the same change again, accept and restore the checkpoint. Request another change and modify the file externally first. Verify that a stale proposal cannot overwrite the new revision. Record the OS, provider and build with the results before release.

### P4-04 extension · 27 December 2026

The maintainer requested removal of the single-cell and 48 KiB AI limits. Extend the existing shared review path with atomic typed batches, including rectangular writes. Validate against one original revision, preserve untouched source, recalculate once per candidate and require one acceptance and checkpoint for the batch. Keep the existing desktop file limit. Provide a bounded overview and repeatable, revision-checked reads for ranges, formulas, dependencies and search without sending the entire sheet by default. Check large and sparse sheets, malformed or conflicting operations, pagination, stale reads and acceptance, rejection and restore.

**Implementation and evidence.** The [desktop AI protocol](FORMAT.md#desktop-ai-protocol) supports typed cell lists and rectangular matrices. The engine resolves all owners against the original source, orders patches by byte offset and verifies the resulting model. The editor shows one batch with separate direct and recalculated lists. A single checkpoint restores the whole batch. Codex uses a separate temporary thread for the worksheet because App Server retains the dynamic tool set when resuming a thread. Cursor and OpenCode use the shared JSON research exchange. The host checks the same saved revision and prohibits other research operations on a sheet turn.

On Omarchy, the offline Rust suite passed 356 tests with 32 ignored using two test threads and the host user service bus. The frontend passed 135 tests and the original P4-01 fixture suite passed 20. The frontend and desktop builds, Cargo check, formatting and diff checks passed. Clippy completed with the existing desktop warnings. Scripted connector tests used a budget with more than 60,000 bytes of source and an equally large calculated text result. The overview stayed below 5,000 bytes. A batch changing B5 to 3 and C6 to 60 produced D5 = 450, D6 = 240 and D9 = 1440. Rejection left disk unchanged and restoring after acceptance recovered every byte. Additional tests reassembled a large Unicode value at XFD1000000, checked ranges, search, direct formula inputs and stale reads, and rejected overlapping or malformed batches. The UI test checked both batch controls and ensured unchanged text between edits was not marked as removed.

For the remaining Windows and live provider checks above, also exercise the two-input example and request a cell outside the first page of a saved sheet larger than 48 KiB. No signed-in calls or native Windows run were performed for this extension.

## 12. Spreadsheet editing and interoperability

| Task | Requirements | Planned behavior and acceptance |
| --- | --- | --- |
| P4-05 | SHEET-01, ED-01, NFR-03/05 | Implemented · Range selection, clipboard modes and fill |
| P4-06 | SHEET-01, ED-01, WS-02, NFR-03/05 | Implemented · Named ranges, headers, merges, styles and axis sizes |
| P4-07 | SHEET-01, WS-02, NFR-03/04 | Implemented · Formula picking, VLOOKUP and saved workspace links |
| P4-08 | AI-02, CHG-01/02, ED-01 | Implemented · Shared spreadsheet review in Preview and Source |

Keep one worksheet per file, TOON source authority and IronCalc under ADR-0034. [ADR-0040](../../decisions/ADR-0040-spreadsheet-layout-and-links.md) proposes the versioned extension for persistent names, axis sizes and workspace-relative file links, with an explicit upgrade preview and checkpoint for existing files. Provider reads and writes stay scoped to the saved target under ADR-0039. The follow-up covers spreadsheet clipboard exchange. XLSX file exchange, charts, sorting, and multi-file writes remain deferred.

Run the repository checks in the development workflow and exercise the spreadsheet acceptance cases on temporary fixtures. Verify the native grid and clipboard on Omarchy and Windows where available. Record actual Excel paste and copy results by platform and version, plus any unverified paths, before acceptance.

### P4-05 through P4-08 implementation record · 27 December 2026

Cursor implemented the follow-up against baseline `d525f64f4e1a22d642bcd139031c0791a61dd4fe`. The shared engine now accepts v1 and v2, named ranges, sparse axis sizes, mixed references, VLOOKUP and confined file links. The desktop grid adds range selection, clipboard modes, fill, headers, resize, formula picking and a shared review panel.

On Omarchy Linux with the repository checks:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` added 15 packages.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 145 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 7 interaction tests.
- `cargo test --locked --no-default-features` passed 323 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

The budget fixture still opens with D9 = 1250. Native Excel copy/paste, a live desktop pointer run, Windows, and signed-in providers were not executed in this implementation pass.

### Independent review · correction required

The frontend build, 145 Node tests, all 11 shared-engine tests, the native Linux build, formatting and the diff check passed. The desktop Rust run stopped on two PDF isolation tests requiring the host systemd user bus. With those tests excluded, 321 library, 11 Markdown and 25 workspace tests passed. Native Excel exchange and Windows remain unverified.

Acceptance remains open for P4-05 through P4-08. A focused check confirmed that the shared Accept control throws before the publication command. Review also found missing rich Windows clipboard handling, incorrect range anchors and header actions, incomplete link recalculation and revision checks, and missing v1 upgrade checkpoints. The correction work package records the affected paths and acceptance cases.

### Correction 1 · 27 December 2026

Cursor applied `.codex/work/spreadsheet-interaction-correction-1.md`. The shared review panel now resolves the full hunk before Accept or Reject. Link loading gates paths before the confined reader, recalculates edited drafts with the saved snapshot, and rechecks linked sheets at acceptance. Structural deletes shrink surviving ranges and write `#REF!` for removed names. Version upgrades publish through a checkpointed host path.

On Omarchy Linux:

- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 146 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 11 interaction tests.
- `cargo test --locked --no-default-features` passed 323 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored. The host user bus was available.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

VLOOKUP exact text, case, wildcards and missing keys matched the pinned engine. Column index 0 returned a reference error. Native Excel copy/paste, a live desktop pointer run, Windows runtime, and signed-in providers remain unverified. Windows rich clipboard code is present but was not executed on Windows.

### Independent review of correction 1 · correction required

The Linux builds, 146 Node tests, 15 shared-engine tests, formatting and the diff check passed. The sandboxed Rust suite passed 321 library, 11 Markdown and 25 workspace tests with two PDF isolation tests excluded because they require the host systemd user bus.

Focused checks confirmed that Accept reaches the host and that an unrelated edit preserves transitive calculations. Header actions can still target the wrong axis, structural insertion can mutate literal text and remove a boundary merge, and formatting paste can rewrite unrelated layout. The Windows clipboard module imports a constant absent from its pinned dependency. Linked proposal acceptance still lacks the snapshot it must compare with current dependency revisions. P4-05 through P4-08 remain open.

### Correction 2 · 27 December 2026

Cursor applied `.codex/work/spreadsheet-interaction-correction-2.md`. Header right-click now selects the clicked row or column and labels Insert/Delete with that axis. Pointer capture uses pointer events. Column insertion no longer rewrites `{row,A}` inside literal text, and a merge that would pass XFD is rejected. Format paste decodes CSS instead of treating `font-weight` as bold, and it patches style blocks without rewriting layout comments. Spreadsheet acceptance compares the reviewed dependency stamps with the current saved revisions. The first edit that adds a file link reloads that graph before returning the view.

On Omarchy Linux:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` completed.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 147 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 13 interaction tests.
- `cargo test --locked --no-default-features` passed 323 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

The Windows clipboard module no longer imports `CF_HTML`. Native Excel interchange, a live WebView pointer run, Windows compilation on a Windows host, and signed-in providers remain unverified.

### Independent review of correction 2 · correction required

The Linux builds, 147 Node tests, 17 shared-engine tests, 11 Markdown tests, 25 workspace tests, formatting and the diff check passed. The desktop library run passed 321 tests and encountered two PDF isolation failures from the sandboxed systemd user bus.

Focused checks confirmed that row context menus target the clicked axis, column insertion preserves literal table-like text, and insertion rejects an overflowing merge. Copy still sends clipboard JSON through the worksheet parser, cancelled fill applies edits, and linked-sheet refresh compares cached stamps without reading current revisions. Live spreadsheet acceptance also skips recoverable chat decision handling. P4-05 through P4-08 remain open.

### Correction 3 · 27 December 2026

Cursor applied `.codex/work/spreadsheet-interaction-correction-3.md`. Copy now returns a typed clipboard payload and never enters the candidate-source reload. Pointer cancel and lost capture reset fill, resize and reference picking without writing. Header selection keeps the clicked cell and scroll position. The open grid reloads current linked-sheet stamps through the confined reader. Spreadsheet Accept uses the recoverable chat and fixture decision path with the reviewed dependency stamps, and review graphs come from one read per linked path. Format paste patches only changed style addresses. Formula highlights use parsed ranges, named ranges and identity-guarded scans. Paste upgrades only when All or Formulas Only would write a parsed file link. Upgrade publication skips the ordinary v1 save gate and still rechecks the saved revision.

On Omarchy Linux:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` completed.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 151 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 14 interaction tests.
- `cargo test --locked --no-default-features` passed 328 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

A GTK clipboard write of plain text succeeded on this host. Rich HTML and Offish channels were not written through a live Offish window. LibreOffice is installed, but native Excel or LibreOffice interchange was not exercised. A real WebView pointer run, Windows compilation on a Windows host, and signed-in providers remain unverified.

### Independent review of correction 3 · correction required

The Linux builds, 151 Node tests, 18 shared-engine tests, 11 Markdown tests, 25 workspace tests, formatting and the diff check passed. The desktop library run passed 326 tests and failed two PDF isolation tests because the sandbox lacked the host systemd user bus.

In an isolated Wayland session with WebKitGTK 2.54.3, the normal Offish build published Unicode TSV, HTML and Offish clipboard formats for B5:C5 after a pointer selection. Separate native paste checks saved TSV values and Offish clipboard data containing a formula and bold formatting. A saved dependency change refreshed an open sheet from 4321 to 7890. Native Excel and Windows remain unverified.

Delayed clipboard writes can still cause Cut to clear the wrong selection. Keyboard navigation can stop at a merge, HTML paste can lose line breaks and blank-cell semantics, and the dependency recheck precedes the final guarded publication step. P4-05 through P4-08 remain open.

### Correction 4 · 27 December 2026

Cursor applied `.codex/work/spreadsheet-interaction-correction-4.md`. The unused Cut binding was removed. Paste now captures its target before the clipboard read and aborts if the document or source changes. Keyboard navigation leaves merged cells, and selection, copy and clear use the merge-expanded bounds. HTML paste keeps line breaks and treats empty cells as blank, while Offish format paste can reset a default-formatted destination. Reviewed spreadsheet acceptance rechecks linked revisions after staging and before the journal is published.

On Omarchy Linux:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` completed.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 154 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 16 interaction tests.
- `cargo test --locked --no-default-features` passed 329 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

This correction run did not repeat the earlier native Wayland clipboard or live dependency-refresh session. Microsoft Excel exchange and a Windows build remain unverified.

### Independent review of correction 4 · correction required

The Linux builds, 154 Node tests, 20 spreadsheet engine tests, 11 Markdown tests, 25 workspace tests, formatting and the diff check passed. The desktop library run passed 327 tests and encountered two PDF isolation failures from the sandboxed systemd user bus.

The wrong-target Cut no longer runs, navigation leaves a merge, and a linked dependency edit during staging blocks acceptance. Independent live Linux checks again passed for rich Offish clipboard paste and open-sheet dependency refresh. Clipboard probes still found first-child style patches failing, default format reset removing inert metadata, and mixed HTML header and data cells collapsing. Grid moves now leave the native keyboard default enabled. The follow-up remains open.

### Direct clipboard and keyboard correction · 27 December 2026

The maintainer assigned the remaining P4-05 and P4-06 corrections directly to Codex. Format paste now locates decoded TOON keys and patches only changed style tokens or blocks. A reset removes supported display properties while retaining inert properties. HTML paste keeps header and data cells in separate columns, respects quoted attributes, and preserves line breaks, blank positions and explicit numeric values. Grid navigation and range deletion consume their keyboard events before the asynchronous operation.

In an isolated Wayland session with WebKitGTK 2.54.3, the final desktop build moved past the title merge with Right, pasted an HTML header and styled number into successive cells, then saved. The saved source kept the line break, the numeric type, the original merge and the inert property in the first layout style block. Regression tests compare all four paste modes on a CRLF fixture with an explicit style reset and a quoted style key at EOF. They also cover multiline HTML paste and keyboard event handling.

The Linux builds, 154 Node tests, 22 spreadsheet engine tests, formatting and the diff check passed. The full offline Rust suite passed with access to the host systemd user bus, including the two PDF isolation tests. It passed 329 desktop library tests, 11 Markdown tests and 25 workspace tests, with 32 ignored. Microsoft Excel exchange, a Windows build and signed-in provider checks remain open for release qualification.

The merged-cell renderer now draws the anchor over the full merged area, so the grid lines follow its perimeter and leave the interior clear. The sheet viewport includes the merge even when covered cells are blank. The maintainer deferred testing this visual correction.

Range selection now draws one outline around the merge-expanded bounds and keeps the normal grid lines and cell backgrounds visible inside. A live Linux check confirmed the outline and fill handle for a pointer selection from B5 to D7. All 154 Node tests and 22 spreadsheet engine tests passed. The frontend and locked desktop builds passed, and the desktop build emitted no warnings.

### Grid operations and responsiveness · P4-06 follow-up

A right-click menu opens at the pointer and stays within the window. It offers Merge cells for a rectangular selection without existing merges and Unmerge cells for a selection containing merges. Layout edits preserve source and undo history. Merge refuses occupied non-anchor cells, including formulas, so the operation cannot discard data. Row and column selections draw only the visible section of their outline. Ordinary local edits reuse their calculated view, and linked revision checks run off the UI thread.

On Linux with WebKitGTK, the normal desktop build placed the row menu at the pointer, inserted and saved row 5, then merged and unmerged B5:C5 through the grid menu. The original title merge remained intact. The frontend and locked desktop builds, 155 Node tests and all 24 spreadsheet engine tests passed. The host Rust suite also passed 330 desktop library, 11 Markdown and 25 workspace tests, with 32 ignored. Formatting and the diff check passed.

While the formula bar has focus, each referenced range draws a single outline around its perimeter. The formula parser reports range endpoints separately only when the formula also refers to them individually. An isolated Wayland run of the rebuilt desktop app showed one blue outline around D5:D7 with the usual grid lines inside. Both builds, 156 Node tests, all 25 spreadsheet engine tests, and the host Rust suite passed. Formatting and the diff check passed.

### Preview and Source repairs · P4-02, P4-06 and P4-07

Cursor implemented `.codex/work/spreadsheet-preview-source-repairs-handoff.md`. Preview now opens a Names dialog with a labeled name field, the selected range, Create, Go to, Rename and Change range. Row and column headers use the pointer cursor, and persisted `column_widths` keys from the desktop view drive both lookup and cumulative offsets. The shared Source editor binds Ctrl+K, Ctrl+Alt+Up and Ctrl+Alt+Down only while an editable Source document has focus. A `#REF!` file link reports the supplied path and the workspace-root convention on the formula status line.

The reported formula `=F15+'ToDo/test.sheet'!B5` already resolved through the desktop workspace reader, so path resolution was left unchanged. A regression loads `ToDo/test.sheet` from a temporary workspace root, including a nested referencing sheet, first formula entry, a v1 source upgrade, a v1 target, a saved target change from 7 to 9, a missing target and Linux filename casing.

On Omarchy Linux with WebKitGTK 2.54.3:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` added 15 packages.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 159 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 21 interaction tests.
- `cargo test --locked --no-default-features` passed 331 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

A real desktop window opened a temporary workspace. Names created `BudgetInputs` for B5:C7, Go to selected that range, Rename changed it to `BudgetVals`, and Change range moved it to B5:C8. The widths fixture rendered B at 200 px, placed D at the corrected offset, and kept the B5:C5 merge across the resized column. Header and grip cursors computed to pointer versus col-resize and row-resize. Ctrl+K and Ctrl+Alt+Down edited spreadsheet and Markdown Source, undo restored the deleted line, and Markdown Preview left the document unchanged. First formula entry on the root sheet, the nested sheet and a v1 sheet produced the linked sum; after the saved target changed from 7 to 9, the reopened root Preview showed 19. A missing target showed `#REF!` with the workspace-root hint.

Physical pointer hover, drag-resize of columns, Escape and declined v1 upgrade in the Names dialog, unsaved target drafts, Windows, and signed-in providers were not exercised in this pass. Native Ctrl+K was not intercepted by the desktop during the Source smoke.

#### Independent review · correction required

The frontend and locked desktop builds, 159 Node tests, 25 spreadsheet engine tests, 331 desktop library tests, 11 Markdown tests, 25 workspace tests, formatting and the diff check passed. The host Rust suite reported 32 ignored tests. A native Wayland drag changed B from 200 to 237 px, and the reopened Preview retained that width and calculated `=F15+'ToDo/test.sheet'!B5` as 17.

Two focused probes failed. Escape closed the Names dialog while a request was pending, but the reply still changed the draft. A saved width for an empty AA column did not extend the grid past Z. The correction handoff is `.codex/work/spreadsheet-preview-source-repairs-correction-1.md`.

#### Correction 1 · 28 December 2026

Cursor applied `.codex/work/spreadsheet-preview-source-repairs-correction-1.md`. A Names request now stays bound to its dialog and sheet until the editor applies the candidate. Escape, Cancel, or destroying the grid stops the reply before a v1 upgrade prompt or source transaction. Preview includes saved column-width overrides in the virtualized scroll extent, even when that column has no cells. The duplicate Names dialog fallback was removed.

On Omarchy Linux with WebKitGTK 2.54.3:

- `npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund` added 15 packages.
- `npm --prefix apps/desktop run build` succeeded.
- `node --test apps/desktop/tests/*.test.mjs` passed 163 tests.
- `cargo fmt --all --check` passed.
- `cargo test --locked -p offish-sheet` passed 4 desktop tests and 21 interaction tests.
- `cargo test --locked --no-default-features` passed 331 library tests with 31 ignored, plus 11 markdown and 25 workspace tests with 1 ignored.
- `cargo build --locked` succeeded.
- `git diff --check` passed.

A real desktop window opened a v2 sheet with `layout.columnWidths.AA: 200` and no cells beyond D. The canvas width was 3232 px. Horizontal scrolling reached AA without the address box, and the header, grip and blank cell were 200 px wide. The delayed Names cancel path was covered by the new Node regressions. This correction pass did not repeat the earlier native rename, Source-shortcut, or link-refresh checks. Windows and signed-in providers remain unverified.

#### Independent review of correction 1 · accepted

An independent delayed-reply probe ran the actual editor application callback against v1 upgrade and v2 edit replies. Escape, Cancel, and destroying the grid left the draft intact and produced no upgrade prompt. Replies applied when the dialog stayed open. In a separate Wayland session, horizontal scrolling reached the empty AA column with its saved 200 px width.

Both Linux builds, 163 Node tests, 25 spreadsheet engine tests, formatting and the diff check passed. The host Rust suite passed 331 desktop library, 11 Markdown and 25 workspace tests, with 32 ignored. Acceptance covers the two corrections. The original workspace-specific `#REF!` remains unreproduced with a valid target in the controlled fixture.

### Spreadsheet AI editing instructions · P4-04 follow-up

The shared Edit instructions explicitly allow filling a blank worksheet with requested fictional data, including a sample profit-and-loss statement. They direct the provider to propose typed cell operations and use formulas for calculated totals. Offish builds the source patch and previews it for approval. All six spreadsheet agent tests passed with scripted providers. A live provider response to the reported prompt remains unverified.

### Spreadsheet editing and review repairs · P4-09

Codex implements and validates this follow-up directly. SHEET-01 and ED-01 cover the floating formula hints, resize hit areas and drag cursors, named selection display and deletion, grouped number formats, formula-safe insertion, and same-sheet Cut/Paste. CHG-01/02 cover highlighting the affected cells during Preview review. AI-02 covers a shared guide to TOON and the current worksheet tools. ED-01 also covers opening valid sheets directly in Preview while retaining Source recovery.

Implement the grid and editor behavior alongside the source operations, then review the integrated changes for correctness, security, and performance before running the frontend, engine, desktop, and formatting checks. Verify reference rewrites, sparse and overlapping moves, source preservation, first-open behavior, and review highlighting. Inbound links from other files retain literal coordinates under ADR-0040.

#### Verification

The frontend build and 164 Node tests passed. A Chromium run with delayed worksheet replies verified that the editor hides Source until a valid Preview is ready, shows Source after validation fails, and keeps the grid stationary when formula hints appear. The same run exercised both separator hit targets, drag cursors, named selection and deletion, and direct and recalculated review highlights through rejection.

The locked Linux desktop build passed. In an isolated Wayland session with WebKitGTK 2.54.3, the native keyboard and clipboard moved A1 to C1. Saving wrote the dependent formula as `=C1*2`, moved the name, and preserved the grouped number format. Dragging the column and row boundaries persisted a 151 px column and a 40 px row without altering the style. Windows and live signed-in provider checks remain open.

The offline Rust workspace suite passed 334 desktop library, 11 Markdown, 25 workspace and 31 spreadsheet engine tests with 32 ignored. Both PDF isolation tests passed with access to the host systemd user bus. Rust formatting and the diff check passed.

#### Column deletion in lookup formulas

Extend P4-09 to remap the return-column argument of local `VLOOKUP` calls after column deletion. Verify direct and named tables, multi-column deletions, and the error when the referenced return column is removed.

All 32 spreadsheet engine tests, Rust formatting, the diff check, and the locked Linux desktop build passed. In a native Wayland session, deleting column C from a local lookup table updated the return-column arguments of both a direct and a named lookup and saved the corrected formulas.

#### Formula reference status

The bottom status bar shows precedents and dependents while the formula bar has focus. It restores the prior status when formula editing ends. The frontend build, 164 Node tests and the locked Linux desktop build passed. A browser check confirmed that the column headers remain visible and clickable during formula editing.
A native Wayland smoke test also confirmed both reference labels appeared in the bottom status bar while editing a formula.

#### AI table styling · AI-02, CHG-01/02

Extend the shared sheet proposal protocol with typed cell and range style operations. Keep proposals confined to the saved target and replay the same source patch before acceptance. Preview the supported formatting on the grid, preserve unrelated source and inert styles, and verify that rejection, acceptance and restoration use the existing review flow.

A scripted Edit turn on the budget fixture proposed styles for a merged title and a total. Rejection left disk and review history unchanged. Acceptance preserved the data and formula bytes, and restoring the checkpoint recovered the original file. A browser check showed the proposed colors and grouped number in Preview and removed them on rejection.

The frontend and locked Linux desktop builds passed. Verification passed 165 frontend tests, 336 desktop library tests with host systemd access, 11 Markdown tests, 25 workspace tests and 32 spreadsheet engine tests. Formatting and diff checks passed. Provider verification used scripted replies.

##### Single-cell ranges in AI proposals

Accept the same single-cell range notation in proposals as in worksheet reads. A provider can style `A1` using either `address` or `range`, and a ranged value operation on `A1` requires a one-by-one matrix. Merge declarations retain their rectangle syntax.

All 19 targeted desktop tests passed. The scripted Edit regression proposed a style with `"range": "A1"` and exercised rejection, acceptance and restoration.
The locked Linux desktop rebuild, formatting check and diff check passed.

#### Qualified cell names and manual styles · P4-06 and P4-07 follow-up

Resolve qualified names in the saved target worksheet. After committing an address-based cross-file formula, offer to use an existing name or save a new alias in the target. Preserve existing aliases and use revision-checked publication. Keep the formula edit in the current draft. Add a floating formula-bar tool for the six supported display style properties, with selection feedback and undo. Verify evaluation, publication, cancellation, and source preservation.

Native Linux Offish verified qualified-name formulas, prefilled name reuse, multiple references in one formula, keeping an address, v1 target upgrade, and protection for an open target with an unsaved draft. An approved name was saved before the referring formula was published. The floating toolbar reflected saved and mixed styles without resizing the grid, then applied bold, alignment, and a number format across a selection while preserving inert source properties. Manual styling supports up to 4096 cells per operation.

Passed 223 JavaScript tests and 416 Rust tests, including revision conflicts, confinement, name resolution, merged style anchors, and clearing supported style properties. The editor bundle, locked desktop build, formatting, and diff checks passed. The two PDF tests that require a systemd user bus were excluded. Windows runtime verification remains open.

The naming prompt now opens at the center of the Offish window. Save confirms the name and Escape keeps the address. Native Linux verification checked the dialog position, the single Save action, cancellation, v1 upgrade messaging, and successive prompts for multiple references. The locked desktop build and all 223 JavaScript tests passed.

The naming prompt has a top-right close icon. Native Linux verification checked its position, cancellation with the icon and Escape, and saving. The locked desktop build, all 223 JavaScript tests, and diff checks passed.

#### Cut selection feedback

The Names dialog has a Close button. Cutting a grid selection draws a dotted outline until the cut is pasted, replaced or invalidated. The frontend build and 165 Node tests passed.

The Named Ranges dialog now places an icon button in the top-right heading row. Ctrl+X shows the dotted border immediately, including while the clipboard write is pending. Escape clears Cut and preserves the selection. If the clipboard already received the cells, a later paste copies them. An edit during a pending clipboard write invalidates the Cut.

The frontend build, 169 Node tests, and diff check passed. A Chromium probe with a simulated clipboard verified the icon position and close behavior, the dotted border for a single cell and a rectangle, Escape before and after the write, and the paste and move routes. The native clipboard was outside this verification run.

### P4-06 through P4-08 · Stabilization on 2 January 2027

The [workspace stabilization checks](../01-core-workspace/PLAN.md#p1-11--stabilization-across-workspace-and-document-types) cover formula whitespace, clipboard styles and revision-bound links. Grid and review now use the same Rust dependency reader. A comparison covers both versions in one traversal. Count the larger root once and each saved dependency once toward 16 MiB. Count missing and invalid targets toward the 32 distinct paths. Revisiting a path at the depth limit of eight does not consume another level. A linked proposal requires matching preview revisions at acceptance and a second check immediately before publication.
