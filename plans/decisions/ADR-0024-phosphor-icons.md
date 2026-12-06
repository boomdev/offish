# ADR-0024 — Use Phosphor Icons for the desktop interface

Status: Accepted for desktop implementation\
Date: 2026-12-06\
Owner and reviewers: Project maintainer; Codex review\
Requirements and phase: NFR-05, WS-01, ED-01 · cross-cutting desktop interface\
Related decisions: [ADR-0003](ADR-0003-desktop-and-first-editor.md)

## Context

The desktop shell currently draws its icon-like controls with Unicode
glyphs (`✎`, `🗑`, `◷`, `⧉`, `⋯`, `×`) and CSS shapes for the file tree.
Their appearance depends on the platform font, they vary in weight and
alignment, and the tree cannot distinguish Markdown, DOCX, PDF, PNG, SVG
and generic reference files beyond a few text characters. The interface
needs one coherent, theme-aware icon language for icon buttons and file
rows without adding a font loader or a large runtime dependency.

The project is MIT-licensed. Icons are decorative in the existing
controls: buttons carry accessible names and tree rows carry text labels.
Icons must inherit `currentColor`, work in the existing `light-dark()`
palette, and remain keyboard-neutral.

## Options

| Set | License | Fit |
| --- | --- | --- |
| Phosphor Icons | MIT | Large maintained set with regular and filled weights, explicit file-type glyphs (`file-pdf`, `file-doc`, `file-md`, `file-png`, `file-svg`, `file-csv`) and the UI glyphs needed here. Filled file glyphs remain legible at tree sizes. |
| Tabler Icons | MIT | Excellent single outline family and broad file-type coverage, but its file-type glyphs are lighter and use small outline lettering, which is less legible in a dense tree. |
| Lucide | ISC | Cleanest minimal stroke UI set, but no DOCX/PDF/PNG/SVG-specific file glyphs; the tree would use generic file icons. |
| Material Icon Theme | MIT | Purpose-built for 16px editor trees, but chiefly colored artwork. It would add a second visual language and make the tree depend more on color than shape and text. |
| Keep Unicode and CSS glyphs | — | No new dependency, but platform-dependent rendering and no meaningful file-type distinction. |

The evaluation prioritized license compatibility, coverage of both UI and
file-type needs, consistent weight, theme inheritance, small-size
legibility, accessibility and maintenance.

## Decision

Use **Phosphor Icons** for the desktop interface:

- Pin `@phosphor-icons/core` 2.1.1 (MIT) and vendor only the icons the
  application uses. Do not add the npm package to the application build.
- Use the regular weight for UI controls and file-type glyphs so the set
  has one visual weight. Icons render inline as SVG with
  `fill="currentColor"`, `aria-hidden="true"` and `focusable="false"`.
- Map folder and file kinds in one pure helper so the tree, tests and
  future views agree: Markdown `file-md`, DOCX `file-doc`, PDF `file-pdf`,
  PNG `file-png`, SVG `file-svg`, CSV `file-csv`, other images
  `file-image`, generic references `file`, unavailable entries `file-x`.
- Keep accessible names, titles, keyboard commands and row text as the
  authoritative semantics. Icons are decorative.

The implementation specification is
[`.codex/work/current-task.md`](../../.codex/work/current-task.md). The
Phosphor MIT notice and pinned source are kept with the application.

## Consequences

Benefits: consistent rendering across platforms, one visual language for
buttons and file rows, meaningful file-type cues, theme-aware colors and
no font or network dependency. The application ships only the path data it
uses, with attribution.

Costs: adding a new icon requires vendoring its SVG deliberately; the set
must be updated by hand when needed. File-type glyphs at 16px need visual
verification in both light and dark themes. Phosphor's regular file glyphs
are monochrome, so color is not a type signal; the row text and glyph shape
remain the primary cues.

## Validation and reconsideration

Acceptance requires the editor bundle and Node test suite to pass, the
mapping test to cover every supported kind and fallback, and a visual check
of light/dark colors, focus-visible outlines, row height and long-name
truncation. Reconsider the set if small-size file glyphs are unclear, if a
future design system requires colored file icons, or if maintaining the
vendored subset becomes costly.
