# ADR-0023 — Isolate the Phase 3 document converters

Status: Accepted\
Date: 2026-12-05\
Owner and reviewers: Project maintainer\
Requirements and phase: IO-01, IO-02, NFR-03, NFR-06 · Phase 3 (P3-04)\
Related decisions: [ADR-0001](ADR-0001-markdown-source-preservation.md), [ADR-0004](ADR-0004-project-license.md), [ADR-0012](ADR-0012-omarchy-mvp-first.md), [ADR-0013](ADR-0013-omarchy-release-tarball.md)

## Context

Phase 3 needs portable Markdown and assets from DOCX, page-addressable text from PDF, and separate DOCX and PDF exports with loss reports. [Phase 0 P0-T14](../research/phase-0/README.md) established a baseline for Word structure, PDF text, and offline OCR. Its two-column PDF was extracted in the wrong order. The [master plan](../MASTER_PLAN.md#interoperability-git-and-sync) requires bounded expansion, restricted access to linked resources and embedded objects, and preservation of the source bytes.

## Decision

Use system-installed converters as offline subprocesses. Only Offish may publish validated results into the workspace. The Omarchy reference package versions and license inventories are below. P3-05, P3-06, and P3-08 will use these as the compatibility baseline. Record the actual converter version in each report and requalify version changes against the relevant fixtures.

| Arch package | Reference version | Package licenses |
| --- | --- | --- |
| [pandoc-cli](https://archlinux.org/packages/extra/x86_64/pandoc-cli/) | 3.11-94 | GPL-2.0-or-later |
| [poppler](https://archlinux.org/packages/extra/x86_64/poppler/) | 26.11.0-1 | GPL-2.0-only, GPL-3.0-or-later, LGPL-2.0-or-later, LGPL-2.1-or-later, MIT, HPND-sell-variant |
| [tesseract](https://archlinux.org/packages/extra/x86_64/tesseract/) | 5.5.5-1 | Apache-2.0 |
| [tesseract-data-eng](https://archlinux.org/packages/extra/any/tesseract-data-eng/) | 2:4.1.0-5 | Apache-2.0 |
| [bubblewrap](https://archlinux.org/packages/extra/x86_64/bubblewrap/) | 0.13.1-1 | LGPL-2.1-or-later |
| [systemd](https://archlinux.org/packages/core/x86_64/systemd/) | 262.2-1 | LGPL-2.1-or-later, CC0-1.0, GPL-2.0-or-later, MIT-0 |
| [python-weasyprint](https://archlinux.org/packages/extra/any/python-weasyprint/) | 70.0-1 | BSD-3-Clause |
| [ttf-liberation](https://archlinux.org/packages/extra/any/ttf-liberation/) | 2.1.5-2 | SIL OFL 1.1 |

LibreOffice adds a larger runtime and needs a separate Markdown conversion path. Keep it as a future option if the Pandoc fixture results cannot meet the Offish profile. Reconsider native libraries when they can match the fixture fidelity and resource controls. The system subprocess boundary keeps converter updates and distribution separate from the MIT-licensed Offish binary. No converter, OCR model, or sandbox executable goes in the release payload.

### DOCX import (P3-05)

The initial import ran Pandoc from the job's isolated output directory:

```sh
pandoc -f docx /input/source.docx -t gfm-raw_html --track-changes=reject --extract-media=assets -o document.md
```

Before conversion, inspect the bounded DOCX package with a namespace-aware XML reader. Follow its internal relationships to the WordprocessingML parts, including the main document and related stories such as notes and headers. Detect comment parts or anchors and tracked revision elements, including insertions, deletions, moves, and property changes. Record the detected categories in the loss report, without copying comment bodies or author metadata. Apply the archive and XML limits below during this inspection. Ignore external relationships for inspection, preserve ordinary hyperlinks as links, and block external media, includes, and embedded object execution. Report omissions attributable to these restrictions. See [WordprocessingML revision examples](https://learn.microsoft.com/en-us/office/open-xml/word/how-to-accept-all-revisions-in-a-word-processing-document).

The [P3-09 review amendment](#p3-09--markdown-review-and-table-of-contents) replaces reject mode for supported text revisions. The original retains all revision and comment data. Validate the output against [Offish Markdown profile v1](ADR-0001-markdown-source-preservation.md), verify extracted image links resolve to regular files within the import bundle, and report any dropped content or layout. Include the source hash, converter version, and asset paths.

### P3-09 · Markdown review and table of contents

Use the isolated DOCX reader with `--track-changes=all` for supported review data. Encode comments and inline insertions and deletions as reserved Markdown comments, leaving their anchored text in the source. Keep a generated table of contents at a standalone `<!-- offish:toc -->` marker. On DOCX output, restore Word comment ranges and revision markup, and represent the TOC as a field that Word paginates when updated. Preserve the package checks, bounds and original document. Report unsupported Word layout, revision and comment forms. Keep comment bodies and author details in the Markdown derivative and out of conversion reports.

### PDF extraction and OCR (P3-06, P3-T04)

Run per page, using the same page number for text, geometry, and any rendered scan:

```sh
pdftotext -layout -f "$page" -l "$page" /input/source.pdf -
pdftotext -bbox-layout -f "$page" -l "$page" /input/source.pdf -
pdftoppm -r 300 -png -f "$page" -l "$page" -singlefile /input/source.pdf /output/page
tesseract /output/page.png stdout -l eng
```

Use the embedded text where usable. Render and OCR pages without a usable text layer. Require English trained data only when OCR is needed. A readable page whose geometry is unavailable must keep its text and carry a reading-order uncertainty marker. Report unreadable pages with their page numbers and reasons. Parse geometry as bounded XML with external resolution disabled.

For reading order, sort word boxes by vertical midpoint. Group consecutive boxes into rows whose midpoint is within 3 pt of the first word in the row. For each row, sort words by horizontal position and measure gaps between adjacent word boxes. Flag the page if two rows whose starting midpoints are at least 8 pt apart have inter-word gaps with at least 36 pt of horizontal overlap. This is a conservative signal for the known two-column case. Keep the extracted text and show the page number and reason in both the derivative and the loss report. P3-07 uses an ordinary reviewed proposal against the derivative with the source page visible.

### Export (P3-08)

Use the system Pandoc CLI at version 3.11 for both formats. Run DOCX
export with the built-in reference document from that version. For PDF,
stage the versioned Offish HTML and CSS template, and use WeasyPrint 70.0
with the system Liberation Sans, Serif, and Mono families at version 2.1.5.
WeasyPrint is a maintained offline renderer for paged CSS. The isolated
job needs Python and its package dependencies. The regular editor and
DOCX export do not depend on them. Other platforms have separate runtime
qualification.

```sh
pandoc --print-default-data-file reference.docx > /tmp/scratch/reference.docx
pandoc -f gfm-yaml_metadata_block-tex_math_dollars-tex_math_gfm \
  /input/document.md --lua-filter=/input/assets/filter.lua \
  --reference-doc=/tmp/scratch/reference.docx -o /output/document.docx
pandoc -f gfm-yaml_metadata_block-tex_math_dollars-tex_math_gfm \
  -t html5 --standalone --template=/input/assets/template.html \
  --syntax-highlighting=none /input/document.md --lua-filter=/input/assets/filter.lua \
  -o /tmp/scratch/document.html
python3 -s -m weasyprint --allowed-protocols file --fail-on-http-errors \
  -s /input/assets/export.css /tmp/scratch/document.html /output/document.pdf
```

The two-step PDF command fixes the derived HTML and stylesheet explicitly.
Both jobs apply the same filter. Stage only resolved workspace PNG and
JPEG assets, drop active HTML formatting, and keep portable web, email,
and anchor links. Omit local-file link targets and substitute alternative
text for unavailable, remote, or unsupported images. The fixture expects
template heading hierarchies, list markers and indentation, hyperlink
styling, table borders and sizing, preserved table-cell breaks, and
embedded raster images. The PDF uses A4 and 20 mm margins. Both formats
omit front matter and report applicable style substitutions in Offish.
The output uses a saved Markdown snapshot, and Offish leaves the source
and its images untouched.

The built-in DOCX reference and Offish print stylesheet remain the default
for every export. Optional profiles can be chosen in the export flow or
managed from File → Settings. A DOCX profile is a reference document passed
with Pandoc's existing `--reference-doc` option. A PDF profile is a
self-contained print stylesheet passed as the existing WeasyPrint `-s`
argument. Offish keeps a validated copy in private application data and
does not require the original file to stay in place. The original file and
the source Markdown are left untouched.

```sh
pandoc -f gfm-yaml_metadata_block-tex_math_dollars-tex_math_gfm \
  /input/document.md --lua-filter=/input/assets/filter.lua \
  --reference-doc=/input/assets/reference.docx -o /output/document.docx
```

The custom DOCX command replaces only the reference path. The built-in
command still prints Pandoc's own reference into scratch. A custom PDF
stylesheet is staged at the same `/input/assets/export.css` path the
built-in command already uses. Both commands stay fixed. No template path
from the user is passed into the sandbox.

Imported DOCX references use the DOCX import archive, XML, and relationship
limits. They must contain the document and styles parts. Macros, embedded
objects, and external resource relationships are rejected so they cannot be
carried into the exported file. The reference supplies styles and supported
page properties. Pandoc still writes the body from the Markdown snapshot.
Unsupported reference features are named in the export report.

Servo's `cssparser` 0.37, already present in the dependency lockfile, validates
UTF-8 print stylesheet syntax and detects decoded resource tokens. Reject
stylesheets with malformed rules, no declarations, or resource dependencies
such as imports, external fonts, and URLs. This cross-platform Rust parser
uses MPL-2.0 and adds no rendering runtime.
WeasyPrint keeps `--allowed-protocols file` and `--fail-on-http-errors`.
The isolated job mounts only the staged stylesheet, the fixed HTML shell,
and the system Liberation fonts. Profiles are not loaded in the application
WebView. Offish copies the selected profile into the converter staging area
before the job starts, so a later removal or a change to the original file
cannot affect that export. If the profile is already gone when export
resolves it, Offish reports the error and does not write the destination.
Each export starts on the built-in profile. The report names the profile
that was used.

### Containment and limits

Launch each conversion request in a transient systemd user service with `MemoryMax=512M`, `CPUQuota=100%`, `TasksMax=64`, `RuntimeMaxSec=60s`, and `KillMode=control-group`. The 60-second conversion budget covers the whole request, including multiple PDF pages. Offish enforces that deadline from launch and ends the unit on timeout or cancellation. Reap the launcher and confirm the unit has stopped before releasing staging. A missing executable, unavailable sandbox or resource control, or missing OCR data returns an actionable prerequisite error.

Bubblewrap provides private user, PID, mount, IPC, and network namespaces. Clear the inherited environment and set a minimal runtime environment with a sandbox home and an explicit locale. Use a fresh session without the caller's terminal, pass only intended standard streams, and exclude account data, sockets, and the workspace itself. Mount read-only snapshots of explicitly selected inputs and assets and read-only runtime files for that tool. On Omarchy, the reference probe used `/usr/lib` and the `/lib64` loader symlink, `/usr/share/haskell-pandoc` for Pandoc data, `/etc/fonts` and `/usr/share/fonts` for rendering, and `/usr/share/tessdata` for OCR. Resolve those runtime paths for the target distro before launch. Give the converter sized tmpfs mounts for scratch and results, with no writable host bind. Fixed host-generated commands and arguments control tool selection and execution. See the [Bubblewrap documentation](https://github.com/containers/bubblewrap) and [systemd service settings](https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html).

Initial limits for the Omarchy implementation:

| Resource | Limit |
| --- | --- |
| Staged inputs, including export assets | 128 MiB total |
| DOCX archive | 10,000 entries and 512 MiB total inflated data, enforced as bytes are read |
| XML nesting | 128 levels per document |
| Converter scratch and result files | 64 MiB scratch and 256 MiB results on separate sized tmpfs mounts |
| Data returned to Offish | 256 MiB aggregate across output streams, including transfer overhead, and 10,000 result entries |
| Diagnostics | 64 KiB aggregate, captured separately from document data |

Stream every DOCX entry through the expansion budget before passing the archive to Pandoc. Reject traversal, duplicate paths, unsupported archive entries, and XML external entities. Bound XML parsing by bytes and nesting, including Poppler's geometry, and pass image-only pages through one render at a time. Return generated files through a bounded stream from the sandbox. Treat that stream as untrusted data and validate paths, types, sizes, and the expected output inventory before publication. Reject absolute or escaping paths, links, and special files. Terminate on limit breach and surface the relevant limit. Nonzero exits and malformed or unusable output produce structured conversion errors. For missing PDF text or geometry, apply the per-page fallback above before deciding whether the conversion can succeed.

### Publication and failure

Stage validated import results on the destination filesystem. Publish the entire new directory containing the Markdown, assets, and report in one no-replace rename. The workspace exposes it only after that rename succeeds. For export, stage the single output next to the destination and atomically publish it. If replacing a file, use explicit confirmation tied to its observed state and recheck that state before replacing it. Return the export report in the application after publication. Follow the workspace's documented durability and recovery rules for staging.

Preserve the source and any existing destination bytes on failure, cancellation, or declined overwrite. A failed operation leaves no published import bundle. Clean up the private staging data or make it recoverable under the workspace's existing recovery policy if cleanup itself fails.

### Distribution and license boundary

On Omarchy, use the system packages `pandoc-cli poppler tesseract tesseract-data-eng bubblewrap` and the existing systemd user manager. PDF export additionally uses `python-weasyprint` and `ttf-liberation`. Package equivalents for future import qualification are `pandoc poppler-utils tesseract-ocr tesseract-ocr-eng bubblewrap` on Debian/Ubuntu and `pandoc poppler-utils tesseract tesseract-langpack-eng bubblewrap` on Fedora. Other distros and package versions need their own runtime and fixture checks. When prerequisites are missing, the editor stays available and explains which conversion prerequisite is missing.

Offish invokes Pandoc and Poppler through their command-line interfaces and keeps them outside the binary and release payload under [ADR-0004](ADR-0004-project-license.md). P3-11 inspects the actual tarball, its dependency inventory, build inputs, and binary linkage. Record the artifact hash and inspection results before release.

## Validation and reconsideration

P3-04 passed on Omarchy 4.6.0 on 5 December 2026 using the reference versions above. The probe generated synthetic inputs with [`check_interop.py`](../research/phase-0/spikes/check_interop.py), using Liberation Sans for the scan fixture. It ran the commands in this ADR under Bubblewrap and a transient systemd user service.

| Check | Result |
| --- | --- |
| DOCX import and export | The Phase 0 structure and asset baseline passed. The isolated import produced relative image links, kept text marked for deletion, and excluded the pending insertion and comment from Markdown. The isolated DOCX export opened with its expected heading and list. |
| PDF text and OCR | The text-layer page retained its expected words. The isolated 300 dpi render and English OCR recovered the scan with 0% character error. |
| PDF reading order | The generated two-column page remained misordered with `-layout`. Its widest gap shared between rows was 162.6 pt, above the 36 pt threshold. The single-column control measured 3.3 pt and passed unflagged. |
| Sandbox and cgroup | The inputs were read-only and both source hashes matched. The process used a separate network namespace. The host environment canary, user bus socket, and host `/etc/os-release` were absent. The native cgroup reported 512 MiB memory, one CPU core of quota, and 64 tasks. A reduced-size tmpfs test rejected writes over its cap. A one-second deadline test ended a running service with a child process and removed its cgroup. |

P3-05 and P3-06 verify the implemented behavior and failure paths, including loss reporting, missing prerequisites, enforced bounds, cancellation, publication, and source and destination preservation. P3-08 qualifies the PDF export command and checks overwrite behavior. P3-11 checks the shipped artifact.

Reconsider if the system packages are unavailable on a supported platform, the fixture fidelity falls short of Offish's profile, or converter distribution or license terms change.
