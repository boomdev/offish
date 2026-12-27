# Phase 4 — AI-native spreadsheets

**First desktop draft** · P4-01 through P4-04 · Codex implementation and verification · 27 December 2026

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

Defer multiple sheets, row and column insertion, formatting, charts, sorting, named ranges, CSV/XLSX exchange and broad Excel compatibility. The local demo needs no provider. AI file creation and cross-file spreadsheet proposals remain future work.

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
