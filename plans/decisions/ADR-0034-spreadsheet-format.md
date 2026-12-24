# ADR-0034 — Store spreadsheets in TOON and calculate with IronCalc

**Accepted on 24 December 2026** by the maintainer for the first Phase 4 spreadsheet slice. Codex owns the specification and acceptance. Applies to SHEET-01, WS-02, ED-01, AI-01/02, CHG-01/02 and NFR-02/03/04/06.

## Context

A spreadsheet must open offline, expose editable source, support ordinary text diffs and let a person or AI identify the exact inputs behind a result. Dense tables benefit from writing column labels once. Widely separated cells need explicit addresses. Editing one quantity must preserve surrounding source, including the author's choice of blocks.

## Options

The [format comparison](../phases/04-spreadsheets/FORMAT_COMPARISON.md) measured the same 30,000 values with one tokenizer. Compact sparse JSON used 224,920 tokens, sparse YAML 284,919, TOON 146,929 and a YAML manifest with tagged CSV 107,925. CSV was cheapest but requires coordinated files and a convention for types and formulas. Row arrays need placeholders for intervening columns. IronCalc's binary workbook cannot serve directly as editable text. Token measurements alone say little about editing correctness.

## Decision

Adopt [Offish Sheet v1](../phases/04-spreadsheets/FORMAT.md) as the native format. Store one worksheet per UTF-8 `.sheet` file using a restricted profile of [TOON 4.4](https://github.com/toon-format/spec/blob/main/SPEC.md). Combine standalone cells and named tables with explicit row coordinates in `data`. Store expressions in `formulas` and declarative presentation in `layout`. The source owns the data. Use Rust to validate, patch and calculate. Use IronCalc as the initial in-memory engine and keep its serialization out of the contract.

The [experiment](../phases/04-spreadsheets/spikes/toon/README.md) used `toon-format` 0.7.0 (MIT) and `ironcalc_base` 0.9.1 (MIT or Apache-2.0). Both are Rust libraries. Retain the tested versions as a compatibility baseline. TOON 4.4 is a working draft. Review dependency updates against fixtures, licenses, maintenance and platform builds before shipping. A change to an upstream decoder must never silently change v1 semantics.

## Consequences

The strict decoder discards byte locations. Reliable targeted editing requires a source map checked against the decoded model. Preserve blocks and unedited bytes. A derived result can change without any write to a formula. Follow [ADR-0002](ADR-0002-proposals-and-recovery.md) for accepted changes and recovery and [ADR-0033](ADR-0033-workspace-research.md) for provider reads. This decision adds no provider write permission.

The JSON experiment stays a research fixture. XLSX and CSV remain future exchange formats. Multiple worksheets, range formulas and structural edits need separate compatibility decisions. The first release slice may preserve layout that it cannot yet render.

## Validation and reconsideration

[P4-01 evidence](../phases/04-spreadsheets/PLAN.md#p4-01-acceptance-evidence) establishes feasibility for replacing existing values. Desktop integration must also demonstrate safe insertion, deletion, recovery, stale revision checks and acceptable edit latency. Reconsider storage if representative workloads cannot preserve source or meet interactive performance requirements. Reconsider the engine independently if it cannot meet the documented calculation or platform contract. Any incompatible file change needs a versioned migration with preview and recovery.
