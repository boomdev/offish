# Offish Sheet v1 and v2

[ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md) selects this format for the [Phase 4 MVP](PLAN.md). Sections 1–6 define the file and its interpretation. Sections 7–8 describe editor and review behavior. Section 9 separates current evidence from future work. Examples use [sparse.sheet](fixtures/sparse.sheet) and [budget.sheet](fixtures/budget.sheet).

## 1. File and version

A `.sheet` file is one worksheet. The filename supplies the document name. The complete empty document is `version: 1`. No companion file, provider, engine snapshot or cached result is required.

```toon
version: 1
data:
  A1: "Good"
  B1: 3
  ratings[4]{row,A,B,D}:
    2,2,"Great",100
    3,3,"Good",60
    4,4,"OK",40
    8,null,"002",null
  A8: "Total"
  F8: ""
  F9: "=D1"
formulas:
  D1: "=B1*D3"
  D8: "=SUM(D2:D4)"
layout:
  merges[3]: "B1:C1","A5:A7","A9:B10"
  styles:
    D1:
      background: "#243447"
      color: "#FFFFFF"
      bold: true
      align: right
      numberFormat: "0.00"
```

D1 evaluates to 180 and D8 to 200. B8 contains the text `002`. The two holes on row 8 allow a separate label at A8 and a formula at D8. F8 contains empty text. F9 displays the literal characters `=D1`.

| Top-level key | Type | Meaning |
| --- | --- | --- |
| `version` | Required integer, 1 or 2 | Offish schema version, independent of the TOON specification version |
| `data` | Optional object | Standalone values and named tables |
| `formulas` | Optional object | One expression per occupied formula address |
| `layout` | Optional object | Merge rectangles, per-cell styles, and v2 axis sizes |
| `namedRanges` | Optional v2 object | Sheet-local names mapped to an A1 address or rectangle |

Use full key names. Write new sections in the order above and omit unused sections. Readers must accept other section orders and preserve them. Reject duplicate keys at every level, including duplicates after decoding quoted keys. No last-write-wins behavior. Unknown versions open read-only with the original bytes intact. Never guess a downgrade. A migration requires a preview, user acceptance and a recovery checkpoint.

## 2. Text syntax

Use [TOON 4.4](https://github.com/toon-format/spec/blob/main/SPEC.md) strict decoding followed by the Offish schema checks below. A valid TOON document can still be an invalid spreadsheet.

- Write UTF-8 without a BOM, two spaces per indentation level, comma delimiters and LF on new files. Read LF and CRLF, with or without a final newline. Preserve original line endings, trailing spaces and final newline on edits. Tabs cannot replace indentation.
- Use ordinary object fields, flat tabular arrays for data blocks and an inline string array for merges. Exclude alternate delimiters, keyed arrays, nested column groups and key expansion. Blank lines may separate complete blocks. A blank line cannot stand in for a missing record.
- Respect full-line TOON comments beginning with `#` after indentation. Preserve comments when editing. Inline comments have no special meaning. Use quoted strings for text containing delimiters, quotes, colons, significant surrounding spaces or line breaks. Use TOON escapes such as `\n`, `\t`, `\"` and `\\`. Never split rows on raw commas.
- Writers should quote text that could be mistaken for a number, a boolean, a formula, a comment or `null`. Safe bare words like `Desk` are text. A cell containing `"red, blue"` occupies one field. Use `""` for empty text and `null` for a table hole. Require explicit fields even at the end of a record.

## 3. Coordinates, tables and ownership

Addresses in keys, column headers and layout are uppercase A1 notation. Columns run from A through XFD, rows from 1 through 1048576, matching the engine's coordinate domain. No leading zeroes, signs or absolute markers. A distant cell consumes one entry. Never materialize the full bounding rectangle to parse, validate or patch a sparse document.

**Standalone values.** A field such as `B1: 3` claims B1. Standalone `null` is invalid. Omit a blank standalone cell.

**Tables.** In `ratings[4]{row,A,B,D}`, `ratings` is a source grouping name. It has no formula or placement meaning. Use distinct names under `data` that cannot be confused with cell addresses. Writers should choose simple identifiers such as `items` or `items2`.

1. The count is the number of records, excluding comments. It is independent of the highest row number. Require exactly that many records.
2. The first field is always `row`, followed by one or more distinct column letters or multi-letter column names. A record must match the full header width.
3. The first value in each record is a positive integer worksheet row. It does not populate any cell. Row identifiers must be unique within a table. Record order does not change placement. The remaining fields map to columns in header order.
4. Thus `3,3,"Good",60` places 3 in A3, Good in B3 and 60 in D3. There is no entry for C3. Omitted rows, omitted columns and `null` fields reserve nothing. Do not infer subsequent coordinates from position.
5. Expand populated fields into a sparse address map with source locations. Each coordinate has at most one owner across standalone values, all tables and formulas. Reject a second definition even if values match. Report the address and both locations. Blocks may overlap geometrically. Multiple holes at the same address are harmless.

| Input | Occupies a cell | Meaning |
| --- | --- | --- |
| Absent or table `null` | No | Available for another definition |
| `""` | Yes | Empty string |
| `0` or `-1.25` | Yes | Finite number |
| `"0"`, `"002"`, `"null"`, `"true"` | Yes | Literal text |
| `"=B1"` or `"#N/A"` in data | Yes | Literal text, even when referenced |
| `D1: "=B1*D3"` in formulas | Yes | Formula, even when evaluation fails |
| Merge or style | No | Presentation only, subject to merge restrictions |

Use finite binary64 numbers, a decimal point and no grouping separators. Follow TOON number syntax. Preserve the original spelling of unchanged numbers. Write changed numbers using a finite round-tripping representation. Do not cast through a narrower integer type for display. Store identifiers and exact digit sequences as text. No automatic date, currency, percentage or locale inference. Booleans are allowed for style flags only.

## 4. Formulas and results

Each key in `formulas` is one address. Its value must be a string beginning with `=`. Writers quote expressions. Preserve the author's original expression instead of serializing an engine reconstruction. References resolve against the entire sheet, including later records and other formulas.

The evaluator accepts decimal constants, same-sheet A1 references, mixed and absolute markers, parentheses, unary signs, binary `+ - * /`, `SUM` of one inclusive rectangular range, `VLOOKUP`, quoted strings, `TRUE`/`FALSE`, and on v2 sheet-local names and workspace file references. Use English function names, a period for decimals and ordinary arithmetic precedence. A compact grammar for the supported evaluator follows. Spaces may separate tokens. Formula references and function names are case insensitive.

```text
formula    = "=" expression
expression = term { ("+" | "-") term }
term       = factor { ("*" | "/") factor }
factor     = ("+" | "-") factor | "(" expression ")" | decimal | string
           | address | name | "#REF!" | file "!" address [ ":" address ]
           | "SUM(" address ":" address ")"
           | "VLOOKUP(" expression "," table "," expression [ "," expression ] ")"
table      = address ":" address | name | "#REF!" | file "!" address ":" address
address    = [ "$" ] column [ "$" ] row
decimal    = digits [ "." digits ]
string     = '"' { character | '""' } '"'
```

Use typed engine setters. Validate the entire expression against the supported grammar before sending it to the engine. Never execute scripts, macros, shell commands, volatile functions, network requests or external references. Recalculate affected dependencies after a committed edit. Results, dependency graphs, errors, viewport and selection stay out of the file.

| Case | Expected result |
| --- | --- |
| A1 is text `"002"` | `=A1` returns text `002`, `=A1+1` returns 3 |
| A2 is `""` | `=A2` returns empty text, `=A2+1` returns `#VALUE!` |
| A3 is missing | `=A3` returns 0, `=A3+1` returns 1 |
| A4 is 5 with A1–A3 as above | `=SUM(A1:A4)` returns 5, ignoring text and blanks |
| `=1/0` | `#DIV/0!` propagates to arithmetic dependents |
| Direct or indirect cycle | A circular-reference error, displayed as `#CIRC!` by the tested engine |

Determine errors from the engine's result type. A literal `"#DIV/0!"` stays text. Retain formulas with evaluation errors, allow saving and recalculate after repair. In the desktop editor, an expression string starting with `=` that cannot be safely evaluated must remain inert and visible with a cell diagnostic. Dependent calculations must not use a stale result or substitute zero. A missing `=`, invalid key or non-string formula is a structural error. The experiment rejects unsupported expressions at validation time. The [desktop engine tests](../../../crates/sheet/tests/desktop.rs) check inert expressions, propagation to dependent cells and recovery after repair.

## 5. Layout

`layout` may contain `merges` and `styles`. A reader that lacks presentation controls must preserve the layout and still enforce merge safety.

**Merges.** Use an inline counted list of quoted, inclusive A1 rectangles. The first address is the top-left anchor and the second the bottom-right corner. Use `"B1:C1"` horizontally, `"A5:A7"` vertically and `"A9:B10"` for a rectangle. Reject reversed endpoints, invalid coordinates, count mismatches and rectangles sharing any cell. Adjacent rectangles may touch edges.

Only the anchor may contain data or a formula. It can be blank. A lone value at C1 invalidates a B1:C1 merge even when B1 is blank. Empty text also counts. A style or table hole does not. Never shift or discard data to make a merge succeed. Editing a covered cell must select the anchor or explain that the merge must first be removed. Formula references keep their actual addresses.

**Styles.** Key styles by individual cell address, including blank cells. Use declarative properties. Never pass file contents through as CSS, markup, URLs or code. The writer vocabulary below records the proposed presentation contract. The first editor preserves these properties. Rendering and formatting controls are later work.

| Property | Intent and writer convention |
| --- | --- |
| `background`, `color` | Quoted six-digit RGB hex such as `"#243447"` |
| `bold` | Boolean |
| `fontSize` | Positive number in points |
| `align` | `left`, `center` or `right` |
| `numberFormat` | Inert display pattern such as `"0.00"`. Never changes the stored type or precision. |

Preserve unrecognized style properties as inert source without applying them. Do not infer style inheritance or formatting from a table name.

## 6. Failure and recovery

Validate encoding, TOON structure, version, fields, coordinates, occupancy and layout before applying any grid edit. Unknown structural fields and invalid documents stay available in Source with a line or address and an actionable reason. Do not display a stale grid as current or overwrite the saved sheet with an invalid draft. Keep the draft recoverable through tab changes. A failed operation must leave the previous source, model and results intact. An unsupported version stays read-only even when its schema is unfamiliar.

## 7. Source-preserving editing

Source and Live View share one unsaved draft, revision and undo history. Live View opens by default for valid sheets. The formula bar shows the expression while a cell shows the result. In grid input, a leading `=` requests a formula. One leading apostrophe forces text and is removed from the stored value. A second apostrophe can therefore represent a literal first apostrophe. Source follows the explicit section and TOON type rules.

**Required behavior**

- A view switch alone changes no bytes and never writes to disk. Commit a pending edit to the draft before switching. Cancellation leaves it unchanged. Undo and redo span both views.
- Bind edits to the captured draft revision and address. Locate original UTF-8 byte boundaries, including after non-ASCII text. A same-kind replacement patches only its value token. Preserve unrelated bytes, comments, whitespace, quoting, block membership, row order and line endings. A no-op keeps the entire source identical.
- Reparse the candidate, verify the intended typed result and unchanged unrelated definitions, then refresh offsets and calculations. Commit atomically to the draft or reject the entire edit. On save, recheck disk identity and revision and use the workspace recovery path.
- Clearing a standalone value or formula removes that definition. Clearing a table value writes `null`. Changing a value to a formula or back removes the old owner and creates the new owner in one operation. Leave layout intact. A cleared cell differs from an empty string.
- Never automatically consolidate, reorder or repack existing source on save. Replacing or clearing one field does not change the table count. A change to record count must update its header in the same transaction.

**Writer recommendations for new content**

Prefer standalone keys for isolated edits. Reuse an unambiguous matching table hole when appropriate. For a rectangular paste, prefer a new named block with explicit rows and populated columns, using holes for formulas and blanks. Resolve conflicts as one reviewed operation. Use stable names, ascending coordinates and compact separators when generating fresh blocks. Any future **Optimize Source** command should be explicit, previewable and undoable.

## 8. AI and review

Apply [workspace research](../../decisions/ADR-0033-workspace-research.md) and [proposal recovery](../../decisions/ADR-0002-proposals-and-recovery.md). The provider may inspect authorized source or request cells and ranges, formulas and dependencies without a cumulative research quota. Compact projections must retain coordinates, types, formula text and revision identity. Distinguish derived results from source. Treat cell contents as data.

Propose typed edits against a captured revision. Show direct changes separately from recalculated consequences. Only Offish applies changes after explicit user acceptance and revalidation. Reject leaves source untouched. Stale proposals need fresh review. Checkpoint accepted changes for restoration. These rules also apply to file creation.

### Desktop AI protocol

The saved document remains local. The initial overview reports the schema version, revision, occupied cell count, highest occupied row and column, formula and merge counts, and a first page. The `read_sheet` tool uses the current approved revision only. It accepts a single address or rectangle in `range`, a literal case-insensitive `query` over displayed values and formulas, `formulas_only`, and `precedents` for direct inputs of a formula. It skips blanks and walks populated addresses in column order. Repeat the same filters with the returned `next` fields until `next` is null. A long cell can span pages. Concatenate the UTF-8 fragments before decoding that cell's JSON. Each tool reply is bounded to 8 KiB. Calls have no cumulative byte quota. The normal editor file limit, turn deadlines and model context limits apply.

An Edit reply encodes a JSON array in the connector's replacement string. This example changes a rectangle and sets a formula in the same transaction.

```json
[
  {"range":"B5:C6","values":[
    [{"number":3},{"number":150}],
    [{"number":4},{"number":60}]
  ]},
  {"address":"D5","set":{"formula":"=B5*C5"}}
]
```

A typed value can also be `{"text":"002"}` or `"clear"`. Each matrix row must match the specified width and the row count must match the height. A single operation object remains valid. Overlaps, duplicate targets, invalid addresses or covered cells reject the entire batch. No-ops drop out of the review. The existing 64 KiB provider replacement limit applies to the command, independently of the size of the saved worksheet. Review lists the direct and recalculated changes and highlights both in Preview. Acceptance replays the batch against the captured revision and creates one checkpoint.

Edit replies can also propose display styles over an `address` or a `range`. A `range` can be a single cell such as `A1` or an inclusive rectangle such as `A1:M1`. The same notation applies to value matrices, including a one-by-one matrix for a single cell.

```json
[
  {"range":"A1:M1","style":{"background":"#243447","color":"#FFFFFF","bold":true,"align":"center"}},
  {"range":"B2:M7","style":{"numberFormat":"#,##0.00"}}
]
```

Style operations accept the six display properties in the style vocabulary. Omitted properties keep their current values. Later operations override overlapping properties and merged coordinates apply to the anchor. A batch can cover up to 4096 cells across its style operations. Style proposals can share a batch with value edits. Read projections include supported styles for occupied cells. Preview renders the proposed style and highlights each affected cell. The same source-preserving patch is replayed before acceptance.

## 9. Conformance and future work

The [experiment](spikes/toon/README.md) covers existing-value replacement, strict decoding, merge validation and the initial evaluation subset. [Acceptance evidence](PLAN.md#p4-01-acceptance-evidence) records the independent tests. The [desktop draft](PLAN.md#11-progress-tracking) shares the engine and adds insertion, clearing, type conversion and reviewed batches of cell and rectangular operations. Use these cases for regression checks.

| Test | Expected outcome |
| --- | --- |
| Open [budget.sheet](fixtures/budget.sheet), set B5 to 3, reopen, then set C6 to 60 | D9 changes from 1250 to 1400 to 1440. Only the two input tokens change. |
| In the sparse example add a standalone D3, put a value into the D8 hole or add a formula at F8 | Reject each duplicate independently |
| Move the B1 value to C1 while keeping the merge | Reject occupied non-anchor |
| Append three spaces after a table record, then change its first value | Preserve the spaces and every other field with both LF and CRLF |
| Insert text before a multibyte value, switch views and undo | No split character, stale offset or silent normalization |
| Break a table width, switch tabs and return | Keep the invalid source draft for repair |
| Open an unknown future version | Read-only, no conversion or write |

## 10. Offish Sheet v2

Version 2 is a compatible superset of version 1. Existing valid v1 files open, edit and save as v1. Unknown versions remain read-only. A v1 operation that needs v2 shows the version change with the requested edit and requires explicit acceptance. Publishing an upgrade of a saved file uses the existing recovery checkpoint against the saved revision. Cancelling leaves the draft unchanged. Source edits cannot bypass that acceptance on save.

### Named ranges

`namedRanges` maps a sheet-local name to a quoted A1 address or inclusive rectangle. Names are case-insensitive. A name starts with a letter or underscore and continues with letters, digits, underscores or periods. Names cannot match an A1 or R1C1 address, `TRUE`, `FALSE`, `R`, `C`, `SUM` or `VLOOKUP`. Formulas resolve names in the engine. Rename rewrites matching formula tokens and leaves strings, function names and lookalike names unchanged. Delete removes a name while preserving its target cells and any formulas that refer to that name. Those references become unresolved.

### Axis sizes

`layout.rowHeights` maps row numbers to positive pixel heights. `layout.columnWidths` maps column letters to positive pixel widths. Persist only non-default sizes. Defaults are 28 px rows and 114 px columns. Resize is clamped to 16–240 px for rows and 32–480 px for columns.

### Structural edits

Row and column insertion shifts local references, including mixed and absolute references, and expands ranges that cross the insertion point. When columns are inserted or deleted inside a local VLOOKUP table, the constant return-column number follows the same data column. Deleting the return column makes the lookup report `#REF!`. Column edits that change a surviving lookup table's column positions require a constant return-column number.

### File links

v2 formulas may reference another saved `.sheet` file with a workspace-root-relative path: `='inputs/rates.sheet'!B2` and `=VLOOKUP(A1,'inputs/rates.sheet'!$B$2:$C$5,2,FALSE)`. Double a quote inside the path. Reject traversal, absolute paths, drive or UNC paths, URL schemes and symlink escapes. Linked cells read saved values, including when the target has an unsaved draft. Structural edits and workspace moves do not rewrite formulas in other files. Missing or invalid targets become reference errors. Cycles become circular-reference errors.

A qualifier can also precede a case-insensitive name defined in the target worksheet, such as `='inputs/rates.sheet'!HourlyRate`. A named rectangle can supply a linked VLOOKUP table. SUM accepts a single qualified cell, range, or name. The editor can save a new name for a linked address while retaining existing aliases for that cell.

### Clipboard

Copy writes tabular Unicode text, an HTML table and a versioned Offish payload with typed cells, formulas, source coordinates and supported styles. Paste All, Values Only, Formulas Only and Format Only apply at the selected top-left cell. Plain text that looks like a formula stays text when the origin is ambiguous. With Cut and Paste in the same sheet, the source is cleared in the same undoable edit as the destination write. Single-cell references and fully moved rectangles follow the move, including in formulas outside the selection. Rectangles that only partly intersect the selection keep their original bounds. Names follow the same rule.

### Styles and number formats

The editor renders validated `#RRGGBB` colors, bold, bounded font sizes, `left`/`center`/`right` alignment and the date format `yyyy-mm-dd`. Use `0` for ungrouped numbers or `#,##0` for comma-separated thousands. Either pattern accepts a decimal point followed by up to 12 zeros. For example, `"#,##0.0"` displays 12345.6 as 12,345.6. Formatting changes display only. Unknown properties stay inert and preserved.

**Deferred recommendations.** V1 accepts single formula addresses only. Implicit row numbering, multiple sheets, charts, conditional formatting, XLSX exchange and new merge or formatting tools need separate designs. Preserve v1 files through explicit migrations when compatibility changes.
