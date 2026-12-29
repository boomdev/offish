# ADR-0040 — Version spreadsheet metadata and confine worksheet links to the workspace

**Proposed** for the [Phase 4 follow-up](../phases/04-spreadsheets/PLAN.md#12-spreadsheet-editing-and-interoperability). Extends ADR-0034. Applies to SHEET-01, WS-02, CHG-01/02 and NFR-03/04.

## Context

The maintainer requested named ranges, persistent row and column sizing, and references to other `.sheet` files. The v1 schema rejects unknown structural fields and the v1 evaluator excludes external references. A file link also introduces a saved resource whose contents can change while a proposal is open.

## Proposed decision

Keep TOON, the existing sparse layout, one worksheet per file and IronCalc in memory. Add a v2 schema with optional named ranges and sparse axis sizes. Gate file-qualified references to v2. Retain v1 read, edit and save compatibility. Preview an upgrade of a saved v1 document and checkpoint it on publication under ADR-0002. Keep IronCalc identifiers and derived values out of the source.

Resolve relative `.sheet` paths from the current workspace root using the existing confined reader. Resolve against saved snapshots in the desktop host and inject them into the shared evaluator. Apply bounded reads, detect cycles and refresh derived values when dependency revisions change. Bind a staged review to the dependency revisions used for its comparison. Follow ADR-0039 for provider access and publication. File links convey no provider access grant.

## Consequences

An older editor opens a v2 sheet read-only under the existing future-version contract. File links follow literal paths and either coordinates or names in the saved target. Structural edits in one document affect local references and layout. A qualified name follows its definition as that definition moves with a structural edit. References written in another document keep their original text. When the user approves a name from a formula, publish only the target's name under its saved revision and retain existing aliases. The formula rewrite remains in the source draft until the user saves it. Cross-file refactoring and multi-file publication need a separate design. Inaccessible or invalid targets produce recoverable formula errors.
