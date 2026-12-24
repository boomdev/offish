# Spreadsheet source format comparison

**P4-01 · Initial comparison before the TOON proposal** · [First slice](PLAN.md) · SHEET-01, NFR-02/03/06

The [accepted feasibility experiment](PLAN.md) evaluated a hybrid TOON file. The [Rust test](spikes/toon/tests/experiment.rs) generates the same dense data using an explicit row field and unquoted `item-0` style labels. That file took 296,615 bytes and 146,929 tokens with `o200k_base`, compared with 224,920 tokens for compact sparse JSON and 107,925 for YAML plus tagged CSV. The TOON and JSON budget examples contain different data, so only the dense fixtures are directly comparable.

**Historical recommendation, superseded by [ADR-0034](../../decisions/ADR-0034-spreadsheet-format.md).** Keep one UTF-8 `.sheet.json` file with explicit cell addresses and typed formula objects for the small-sheet prototype. Use the readable [budget](fixtures/budget.sheet.json) layout in Source. For AI reads, Offish can omit whitespace or return a rectangular table with its origin when that is cheaper. Preserve exact cell types and formulas, full-sheet access and the original source on disk. A request to inspect source should return source.

## IronCalc's role

The [Phase 0 experiment](../../research/phase-0/spikes/ironcalc/main.rs) created a model in memory. It tested calculation and never saved a native file. In IronCalc 0.9.1 the [native .icalc writer](https://github.com/ironcalc/IronCalc/blob/v0.9.1/xlsx/src/export/mod.rs#L169-L181) encodes the workbook with binary bitcode, as does [Model::to_bytes](https://github.com/ironcalc/IronCalc/blob/v0.9.1/base/src/model.rs#L3418-L3424). [XLSX import and export](https://github.com/ironcalc/IronCalc/tree/v0.9.1/xlsx) are separate.

Offish can parse text and populate IronCalc through its [typed model methods](https://github.com/ironcalc/IronCalc/blob/v0.9.1/base/src/model.rs#L2220-L2395). Keep the source authoritative. Regenerate the calculation model from the draft and display derived values in Live View. Using binary storage would require a second, reversible text representation for Source and a decoder for external AI tools and ordinary diffs.

## Measurements

Each entry gives **UTF-8 bytes / o200k_base tokens** for complete uncompressed files. The dense fixture repeats the [Phase 0 data](../../research/phase-0/spikes/check_formats.py) with 10,000 rows of three values. The far fixture adds one number at XFD1000000 to the budget. Token counts are specific to these layouts and this tokenizer. They exclude tool wrappers and do not measure model accuracy.

| Layout | Budget, 14 cells | Dense, 30,000 cells | Far, 15 cells |
| --- | ---: | ---: | ---: |
| JSON, one address per line | 340 / 154 | 644,395 / 314,928 | 362 / 165 |
| Same JSON, compact spacing | 250 / 99 | 494,384 / 224,920 | 267 / 108 |
| YAML, one address per line | 246 / 126 | 494,377 / 284,919 | 263 / 136 |
| JSON, row objects keyed by column | 307 / 138 | 546,606 / 276,926 | 335 / 150 |
| JSON, row arrays keyed by row number | 249 / 102 | 396,606 / 186,926 | 98,568 / 32,878 |
| YAML manifest and tagged CSV | 155 / 70 | 227,725 / 107,925 | Skipped |

All measured layouts round-tripped the generated values and changed one line for a single value replacement. A separate fixture included numeric-looking text, literal formula text, empty text, a missing cell, a decimal, a formula and quoted multiline Unicode. The CSV variant uses a custom convention for text and formulas and stores the full rectangle. We skipped that rectangle for the far fixture because it would span 16,384 columns by one million rows. A region-based alternative could avoid that cost.

## Decision criteria

- **Small interactive sheets.** A cell address identifies a precise edit in plain text. Replacing B2 touches a 12-byte original line in the readable budget, versus a 49-byte row with JSON arrays. JSON distinguishes strings and numbers directly. The desktop [already uses serde_json](../../../apps/desktop/Cargo.toml). Duplicate address detection and precise source edits still require work.
- **YAML.** Sparse YAML is shorter than indented JSON. Compact spacing alone made the JSON example cheaper in tokens. YAML would need a defined scalar and quoting policy, parser and preservation tests. No clear benefit warrants that extra work for this slice.
- **Dense data.** A manifest with typed CSV was cheapest in these tests. It adds coordinated files, an encoding convention and extra recovery work. Revisit data regions before large-table support. Row arrays are a useful single-file option for contiguous ranges, with positional gaps becoming expensive on wide sparse sheets.

## Reproduce

Run from the repository root with a temporary Python environment. The first run may download packages and tokenizer data. No provider is called.

```sh
uv run --no-project --python 3.11 --with tiktoken==0.14.0 --with pyyaml==6.0.3 python -B plans/phases/04-spreadsheets/compare_formats.py
```

[Research script](compare_formats.py) checks generated examples only. Before accepting a format, test the Rust adapter with literal `=B2`, `002`, blank versus empty string, invalid inputs, cycles and exact formula preservation. Verify draft edits preserve unrelated bytes. Measure grid performance separately.
