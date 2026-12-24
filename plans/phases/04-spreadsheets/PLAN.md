# Phase 4 — AI-native spreadsheets

**Offish Sheet v1 accepted** · First working slice · Codex planning and acceptance

[ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md) selects the [Offish Sheet v1 specification](FORMAT.md) and IronCalc for the first [Phase 4](../../MASTER_PLAN.md) desktop slice. The [isolated Rust experiment](spikes/toon/README.md) established feasibility. Desktop integration remains planned.

## 1. Objectives

Create a small budget, change a quantity in **Live View**, inspect the formula in **Source**, then save and reopen offline. A person or AI reviewing the file should be able to tell exactly which input changed and how the total is calculated.

## 2. Scope

Use [budget.sheet](fixtures/budget.sheet) as the common example. In the later desktop milestone, Live View opens by default. Selecting D9 shows `=SUM(D5:D7)` in the formula bar while the grid displays 1250.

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

Defer multiple sheets, row and column insertion, formatting, charts, sorting, named ranges, CSV/XLSX exchange and broad Excel compatibility. The local demo needs no provider. Spreadsheet Ask, Edit and review follow before the first AI-enabled release.

## 4. Prerequisites and dependencies

Use the [desktop architecture](../../decisions/ADR-0003-desktop-and-first-editor.md) and [recovery contract](../../decisions/ADR-0002-proposals-and-recovery.md). [Phase 0](../../research/phase-0/README.md) demonstrated IronCalc recalculation and compared dense storage options. Verify the small formula set, literal text handling, portability, maintenance and licensing before adding an engine dependency.

## 5. Technical design

**Format.** Follow [Offish Sheet v1](FORMAT.md) for the complete file contract, validation rules, calculation semantics and source edits. [sparse.sheet](fixtures/sparse.sheet) combines isolated cells, skipped rows and columns, table holes, separate formulas and all three merge shapes. New files start with `version: 1`. Derived totals, selection and viewport stay out of the file.

- `data` contains standalone upper-case A1 addresses and named tables. The header `items[3]{row,A,B,C}` declares three records. The first field of each record is its positive spreadsheet row number. Remaining fields map to the listed spreadsheet columns. Skips are valid. Names identify blocks in Source only.
- An absent cell or a table `null` leaves the address free. An empty string occupies it. Numbers are finite. Text such as `"002"` and `"=B5"` stays literal. Reject duplicate keys, duplicate columns, invalid coordinates and conflicting assignments across blocks, cells and formulas.
- `formulas` maps addresses to formula strings starting with `=`. Retain exact expressions, including errors. A cycle or divide-by-zero must remain editable and saveable.
- `layout` carries optional merge ranges and declarative styles. Merges use A1 rectangles such as `"A1:D1"`. Reject overlapping merges or occupied cells other than the top-left anchor, including formulas. Preserve styles on blank cells. The experiment checks preservation and merge rules only. Rendering and formatting controls are deferred.

**Editing.** Recognise the dedicated `.sheet` extension. Rust validates and applies edits against the current draft revision. A grid edit patches the corresponding source entry, preserving unrelated text. Switching views commits any pending cell edit to the draft without saving to disk. A toggle alone leaves every byte untouched.

**Calculation.** Start with finite numbers, text, same-sheet A1 references, parentheses, `+ - * /` and `SUM` over a rectangle. In the grid, a leading `=` enters a formula and a leading apostrophe forces text. Recalculate after each committed edit. Show division by zero, cycles and unsupported formulas as cell errors. Preserve the expression. Allow no scripts, file access or network functions.

**Recovery.** Malformed TOON, duplicate keys, invalid addresses or unknown fields keep the draft in Source with a location and explanation. Prevent invalid saves and stale grid edits. Open newer format versions read-only. Never discard an invalid draft on tab switch.

## 6. Implementation tasks

1. **P4-01** — Prove that a typed Rust model can load the TOON fixture, calculate with IronCalc, patch individual source values, save and reopen offline. Compare results with the [earlier alternatives](FORMAT_COMPARISON.md). The resulting decision is [ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md).
2. **P4-02** after P4-01 — Create, open, edit in Source, validate, save and reopen the new file type.
3. **P4-03** after P4-02 — Add the editable grid, formula bar, recalculation and shared mode switch. Stop here for the local demo.
4. **P4-04** after P4-03 — Let Ask explain D9 from its inputs. Let Edit propose a typed change to B5. Show the direct edit and resulting totals separately. Follow [workspace research](../../decisions/ADR-0033-workspace-research.md) for authorised reads without cumulative quotas. Require explicit acceptance before writing.

## 7. Testing strategy

For P4-01 run isolated Rust tests for parsing, calculation, targeted edits, stale patches and reopening temporary copies. Verify LF and CRLF byte preservation. The remaining checks apply when the desktop integration begins. Test keyboard navigation, focus, undo across modes and invalid drafts in the editor. Run the repository build and test sequence, then repeat the offline demo on Omarchy and Windows. Record platform versions and any unverified paths.

## 8. Acceptance criteria

| Check | Expected evidence |
| --- | --- |
| P4-01 round trip | No-op loads and saves preserve every byte. Replace B5 from 2 to 3. Only the quantity token changes, D5 becomes 450 and D9 becomes 1400. Reopen and verify. |
| P4-01 failure recovery | Reject overlaps and broken table shapes without touching the source. Keep formulas with division by zero or cycles. Repair and recalculate. |
| Live View → Source → Live View | Change B5 to 3 in the grid, then C6 from 50 to 60 in Source. D6 becomes 240 and D9 becomes 1440. Undo returns to 1400. Redo, save and reopen at 1440. |
| Desktop recovery | Break TOON, switch tabs and return to the intact draft. An external edit blocks a stale save. |
| AI follow-up | Reject leaves the file untouched. A stale proposal cannot apply. Accept checkpoints the change and restore recovers the original. |

## 9. Risks and open questions

The [earlier comparison](FORMAT_COMPARISON.md) covers six alternatives to the selected format. TOON combines explicit addresses with compact tables, but the same sheet can be encoded in many ways. Preserve existing blocks and patch exact source spans. Never repack the document on save. Test a far-away address without allocating intervening cells. Keep IronCalc’s binary model separate from the source. Recheck parser conformance, source locations, portability and dependency maintenance before shipping.

## 10. Deliverables and definition of done

The local milestone ends with a working offline budget, a documented format, regression tests and recorded demo results. AI review and the broader Phase 4 release gates remain separate acceptance steps.

## 11. Progress tracking

| Task | Requirements | Status |
| --- | --- | --- |
| P4-01 | SHEET-01, NFR-02/03/06 | Feasibility and [format decision](../../decisions/ADR-0034-spreadsheet-format.md) accepted on 24 December 2026. |
| P4-02 | WS-01/02, NFR-03 | Proposed |
| P4-03 | ED-01, SHEET-01, NFR-01/05 | Proposed |
| P4-04 | AI-01/02, CHG-01/02, NFR-04 | Follow-up |

### P4-01 acceptance evidence

The reference `@toon-format/toon` 4.4.0 strict decoder accepted the sample with LF and CRLF. On Omarchy Linux x86_64 with Rust 1.100.1, the [Rust package checks](spikes/toon/README.md) passed with 20 tests, rustfmt and Clippy with warnings denied. The shared budget recalculated from 1250 to 1400 to 1440.

All ten independent checks passed on the corrected code. These covered trailing spaces that previously redirected edits or caused a Unicode panic, literal error text versus calculation errors, large numeric display, blank separators and conflicting cell definitions. A separate temporary test checked 96 edits across 24 combinations of LF/CRLF, final newline and trailing spaces. Every intermediate file matched the expected bytes and each reopened sheet recalculated correctly.

One unoptimized 30,000-cell run took 296 ms to parse and 458 ms to replace a value and recalculate. The experiment rebuilds the entire model per edit. Measure optimized performance before selecting an update strategy for Live View. New cell insertion, deletion, desktop recovery and native Windows behavior remain unverified.

The [sparse example](fixtures/sparse.sheet) passed strict reference decoding with Linux and Windows line endings. On a temporary copy of the Rust experiment, changing D3 from 60 to 65 changed D1 from 180 to 195 and D8 from 200 to 205. Only the D3 token changed. Duplicate definitions at D3, D8 and F8 and a non-anchor value at C1 were rejected separately. The [formula examples](FORMAT.md#4-formulas-and-results) reflect observed IronCalc 0.9.1 behavior.
