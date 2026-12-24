# Phase 4 — AI-native spreadsheets

**Draft for discussion** · First working slice · Codex planning and acceptance

This proposes a local prototype within [Phase 4](../../MASTER_PLAN.md). The file format and calculation engine are candidates. The full phase requirements remain open.

## 1. Objectives

Create a small budget, change a quantity in **Live View**, inspect the formula in **Source**, then save and reopen offline. A person or AI reviewing the file should be able to tell exactly which input changed and how the total is calculated.

## 2. Scope

Open [budget.sheet.json](fixtures/budget.sheet.json) in an ordinary editor tab. Live View opens by default. Selecting D4 shows `=SUM(D2:D3)` in the formula bar while the grid displays 500.

|   | A | B | C | D |
| --- | --- | ---: | ---: | ---: |
| 1 | Item | Quantity | Unit price | Total |
| 2 | Desk | 2 | 150 | 300 |
| 3 | Chair | 4 | 50 | 200 |
| 4 | Total | | | **500** |

- **Workspace** (WS-01/02) — New Spreadsheet creates an empty sheet. Support open, save, reopen, dirty state, draft recovery and external change detection.
- **Editor** (ED-01) — Reuse the mode button and Alt+M for Live View and editable CodeMirror Source. Both share one draft and undo history.
- **Grid** (SHEET-01) — Click or use arrows to select. Type to replace, F2 to edit, Enter or Tab to commit and move, Escape to cancel, Delete to clear. Provide row and column headers, visible focus and a formula bar.

## 3. Out of scope

Defer multiple sheets, row and column insertion, formatting, charts, sorting, named ranges, CSV/XLSX exchange and broad Excel compatibility. The local demo needs no provider. Spreadsheet Ask, Edit and review follow before the first AI-enabled release.

## 4. Prerequisites and dependencies

Use the [desktop architecture](../../decisions/ADR-0003-desktop-and-first-editor.md) and [recovery contract](../../decisions/ADR-0002-proposals-and-recovery.md). [Phase 0](../../research/phase-0/README.md) demonstrated IronCalc recalculation and compared dense storage options. Verify the small formula set, literal text handling, portability, maintenance and licensing before adding an engine dependency.

## 5. Technical design

**One file per sheet.** Try UTF-8 `.sheet.json` with `{"version":1,"cells":{}}` as the empty file. Only populated addresses appear. Write new files in row order, one cell per line. A quantity edit changes one line. Derived totals, selection and viewport stay out of the file.

| Source entry | Meaning |
| --- | --- |
| `"B2": 2` | Number |
| `"A2": "002"` or `"A2": "=B2"` | Literal text |
| `"D2": { "formula": "=B2*C2" }` | Formula |
| Omitted address / `""` | Blank / explicit empty text |

**Editing.** Recognise the compound extension separately from ordinary JSON. Rust validates and applies edits against the current draft revision. A grid edit patches the corresponding source entry, preserving unrelated text. Switching views commits any pending cell edit to the draft without saving to disk. A toggle alone leaves every byte untouched.

**Calculation.** Start with finite numbers, text, same-sheet A1 references, parentheses, `+ - * /` and `SUM` over a rectangle. In the grid, a leading `=` enters a formula and a leading apostrophe forces text. Recalculate after each committed edit. Show division by zero, cycles and unsupported formulas as cell errors. Preserve the expression. Allow no scripts, file access or network functions.

**Recovery.** Malformed JSON, duplicate keys, invalid addresses or unknown fields keep the draft in Source with a location and explanation. Prevent invalid saves and stale grid edits. Open newer format versions read-only. Never discard an invalid draft on tab switch.

## 6. Implementation tasks

1. **P4-01** — Use the [format comparison](FORMAT_COMPARISON.md) to test the recommended JSON layout against the calculation engine and examples below. Record the format and engine decision before integration.
2. **P4-02** after P4-01 — Create, open, edit in Source, validate, save and reopen the new file type.
3. **P4-03** after P4-02 — Add the editable grid, formula bar, recalculation and shared mode switch. Stop here for the local demo.
4. **P4-04** after P4-03 — Let Ask explain D4 from its inputs. Let Edit propose a typed change to B2. Show the direct edit and resulting totals separately. Follow [workspace research](../../decisions/ADR-0033-workspace-research.md) for authorised reads without cumulative quotas. Require explicit acceptance before writing.

## 7. Testing strategy

Use Rust fixtures for parsing, calculation, targeted edits and stale saves. Test keyboard navigation, focus, undo across modes and invalid drafts in the editor. Run the repository build and test sequence, then repeat the offline demo on Omarchy and Windows. Record platform versions and any unverified paths.

## 8. Acceptance criteria

| Check | Expected evidence |
| --- | --- |
| Live View → Source | Change B2 from 2 to 3. D2 becomes 450 and D4 becomes 650. Only the B2 line changes in the file diff. |
| Source → Live View | Change C3 from 50 to 60. D3 becomes 240 and D4 becomes 690. Undo returns to 650. Redo, save and reopen at 690. |
| Failure recovery | Try `=1/0` and a self-reference. Fix each and recover the total. Break JSON, switch tabs and return to the intact draft. An external edit blocks a stale save. |
| AI follow-up | Reject leaves the file untouched. A stale proposal cannot apply. Accept checkpoints the change and restore recovers the original. |

## 9. Risks and open questions

The [source format comparison](FORMAT_COMPARISON.md) favours explicit JSON addresses for the prototype. IronCalc's native format is binary. Keep its calculation model separate from the editable file. Compact AI reads can reduce whitespace overhead without changing Source. Revisit dense regions before large-table support and check that a far-away cell never causes the grid to allocate all intervening cells.

## 10. Deliverables and definition of done

The local milestone ends with a working offline budget, a documented format, regression tests and recorded demo results. AI review and the broader Phase 4 release gates remain separate acceptance steps.

## 11. Progress tracking

| Task | Requirements | Status |
| --- | --- | --- |
| P4-01 | SHEET-01, NFR-02/06 | Six text layouts compared. Rust adapter and engine checks pending. |
| P4-02 | WS-01/02, NFR-03 | Proposed |
| P4-03 | ED-01, SHEET-01, NFR-01/05 | Proposed |
| P4-04 | AI-01/02, CHG-01/02, NFR-04 | Follow-up |

Planning checks passed for the sample JSON, unique addresses, formula strings, single-line input diffs and local links. Independent arithmetic confirmed totals of 500, 650 and 690. Engine and desktop checks are pending.
