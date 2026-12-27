# P4-01 TOON spreadsheet spike

Isolated feasibility experiment for [Phase 4](../../PLAN.md). It asks whether Offish can load the candidate TOON `.sheet` file, calculate with IronCalc, and patch one typed cell without rewriting unrelated source bytes.

After [ADR-0034](../../../../decisions/ADR-0034-spreadsheet-format.md), the implementation moved to the [shared Rust crate](../../../../../crates/sheet). This package retains the original strict experiment API and tests against that crate. The desktop entry point preserves unsupported expressions for repair. See [desktop evidence](../../PLAN.md#11-progress-tracking) for the later work.

## Approach

The official [`toon-format` 0.7.0](https://crates.io/crates/toon-format) decoder is the maintained MIT implementation of [TOON spec v4.4](https://github.com/toon-format/spec/blob/main/SPEC.md). It is used in strict mode for syntax, duplicate keys, declared counts and row widths. That decoder returns a JSON value and drops source positions, so a narrow scanner walks the original UTF-8 bytes and records value spans for the restricted sheet schema. The two views are cross-checked before a sheet is accepted.

[`toon-lsp`](https://crates.io/crates/toon-lsp) exposes spans but is AGPL-3.0 and adds non-spec syntax. [`tq-toon`](https://crates.io/crates/tq-toon) is a small jq-oriented decoder. Neither was a better fit for this experiment.

Calculation uses pinned [`ironcalc_base` 0.9.1](https://crates.io/crates/ironcalc_base) in memory through typed setters: text, numbers and formulas. Source bytes stay authoritative. The calculation model is rebuilt from the parsed draft. Cached results are never written back to the file.

Edits replace one existing value token. The candidate is parsed and calculated before it replaces the draft. A stale expected source or an invalid candidate leaves the draft untouched. Later edits use refreshed spans.

## Supported subset

- UTF-8 documents with LF or CRLF, optional final newline, default comma delimiter and two-space indentation.
- Top-level `version: 1`, optional `data`, `formulas` and `layout`.
- Standalone upper-case A1 data cells and named tabular blocks whose first field is `row`.
- Separate formula strings that start with `=`.
- Inline merge arrays and declarative styles. Styles are preserved and otherwise ignored.
- Formula subset: finite numbers, same-sheet A1 references, parentheses, `+ - * /`, and `SUM` over one rectangle.

Rejected with a location or address:

- Unsupported versions, unknown fields, lowercase or otherwise invalid addresses.
- Duplicate keys or columns, wrong table counts or widths, and two populated definitions of one address.
- Overlapping merges and occupied non-anchor cells, including formulas. A blank merge anchor is allowed.
- External references and functions other than `SUM`.
- Tab or pipe delimiters, nested table field groups, list-form merges, and boolean cell values.

A table `null` leaves a hole. An empty string occupies its cell. Version values other than `1` are never rewritten.

## Checks

Run from this directory after the lockfile exists:

```sh
cargo fmt --all --check
cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
```

Recorded on 24 December 2026:

| Item | Value |
| --- | --- |
| Platform | Linux frame 7.3.6-17-omarchy x86_64 |
| Toolchain | rustc 1.100.1, cargo 1.100.1, rustfmt 1.11.0, clippy 0.1.100 |
| Parser | `toon-format` 0.7.0, default features off, strict decode |
| Engine | `ironcalc_base` 0.9.1 |

`cargo fmt --all --check` and `cargo test --locked --offline` passed with 20 tests. The host default `cargo clippy` looks at a leftover rustup toolchain that has no clippy component. The correction check `RUSTUP_TOOLCHAIN=/usr cargo clippy --locked --offline --all-targets -- -D warnings` passed.

From the project root, `git diff --check` was clean. New spike sources and `Cargo.lock` are visible. `target/` stays ignored. The earlier plan, comparison and `budget.sheet` fixture were left as found.

## Fixture results

Shared fixture: [`../../fixtures/budget.sheet`](../../fixtures/budget.sheet), read with `include_str!`. File tests used temporary copies only.

| Check | Result |
| --- | --- |
| Load budget | D5/D6/D7 = 300/200/750, D9 = 1250. Styles for A1 and D9 remain present. |
| No-op | Source bytes identical, including LF and CRLF copies. |
| B5: 2 → 3 | Only the `2` token changed. D5 = 450, D9 = 1400. Save, reopen, same values. |
| C6: 50 → 60 | D6 = 240, D9 = 1440. Offsets from the previous edit were refreshed. |
| Types | `"002"` and `"=B5"` stay text. Empty text occupies A3. Missing A4 is absent from the sparse map. |
| Recovery | `=1/0` → `#DIV/0!`, cycle → `#CIRC!`, expressions unchanged. Repair and recalculation succeed. |
| Far cell | `XFD1000000` parsed and patched with 17 populated cells. The intervening rectangle was not allocated. |

Local byte tests also covered quoted commas, escaped quotes, Unicode, repeated identical values, a length-changing replacement, formula replacement, a table field, and files with and without a final newline.

Correction coverage:

- Trailing spaces after a table row, standalone value or formula stay in place. Spans come from the original line, so `A1` on `1,12,34` with trailing spaces becomes `1,9,34` and `B1` stays 34. The same holds for LF, CRLF, Unicode `Éclair`, save/reopen and a follow-up edit.
- A failed edit leaves source, parsed cells and calculations unchanged. Candidate commits also require the reparsed target to hold the requested typed value and unrelated source tokens to stay the same.
- Literal `"#N/A"` and `"#DIV/0!"` remain text, including through a direct formula reference. A real `=1/0` is still `Computed::Error`.
- Integer-valued results such as `1e20` display without an `i64` cast and round-trip to the computed number.
- A blank separator after a complete table is accepted and preserved. Invalid counts, extra rows and malformed rows are still rejected.

## Measurements

These numbers are observations from one unoptimized `cargo test` run. They are not pass/fail thresholds.

The dense table matches `compare_formats.py`: 10,000 rows, columns A/B/C with values `i`, `item-{i}` and `i*11`.

| Document | Source bytes | Parse | Single edit | Source changed |
| --- | ---: | --- | --- | --- |
| Budget fixture | 358 | included in far-away open below | B5 token `2` → `3` | 1 byte |
| Budget + `XFD1000000` | — | 2.1 ms parse+open | `42` → `43` | 2 bytes |
| Dense 10,000 × 3 | 296,615 | 296 ms | C5000 `54989` → `12`, 468 ms | 5 bytes replaced by 2 |

The dense edit rebuilds the parse tree and the IronCalc model. A later implementation would keep those structures incremental.

The two budget fixtures have different content, so 358 TOON bytes and 340 JSON bytes do not compare equivalent data. For the generated 30,000-value dense table, 296,615 TOON bytes is smaller than compact sparse JSON (494,384) and sparse YAML (494,377), and larger than YAML plus tagged CSV (227,725). A single value edit still touches one token.

## Engine notes

IronCalc 0.9.1 accepted the typed budget formulas and the arithmetic, parenthesis and `SUM` cases. Observed limitations:

- A missing referenced cell evaluates as `0` (`=A4` → 0, `=A4+1` → 1).
- Text `"002"` stays text when displayed or copied with `=A1`, and coerces in arithmetic (`=A1+1` → 3).
- Error results are identified with `CellType::ErrorValue`. The formatted text is only the displayed message.
- `get_localized_cell_content` reprints formulas from the parsed engine tree. The spike therefore keeps the original source expression and does not treat the engine reprint as authoritative.

## Viability

The experiment is viable for the later format decision. A typed Rust model can load this TOON schema, calculate the budget, patch one source token, save and reopen, and keep unrelated bytes unchanged.

A larger implementation would still need:

- A production parser with stable source maps, or a maintained decoder that exposes spans.
- Incremental parse and calculation instead of rebuilding both after every edit.
- Insertion and deletion of cells, not only replacement of existing tokens.
- The desktop recovery path for invalid drafts, newer versions and stale saves.
- A documented decision on IronCalc coercion and missing-cell arithmetic.

No production format choice is made here.
