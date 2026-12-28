set -eu
pandoc --version > /output/pandoc-version.txt
IFS= read -r pandoc_version < /output/pandoc-version.txt
if [ "$pandoc_version" != 'pandoc 3.11' ]; then
  printf '%s\n' "PDF export needs Pandoc 3.11 (found $pandoc_version)." >&2
  exit 1
fi
if ! python3 -s -m weasyprint --version > /output/pdf-version.txt; then
  printf '%s\n' 'PDF export needs the system-installed python-weasyprint 70.0 package.' >&2
  exit 1
fi
IFS= read -r pdf_version < /output/pdf-version.txt
if [ "$pdf_version" != 'WeasyPrint version 70.0' ]; then
  printf '%s\n' "PDF export needs WeasyPrint 70.0 (found $pdf_version)." >&2
  exit 1
fi
pandoc -f gfm-yaml_metadata_block-tex_math_dollars-tex_math_gfm \
  -t html5 --standalone --template=/input/assets/template.html \
  --syntax-highlighting=none /input/document.md --lua-filter=/input/assets/review.lua --lua-filter=/input/assets/filter.lua \
  -o /tmp/scratch/document.html
python3 -s -m weasyprint --allowed-protocols file --fail-on-http-errors \
  -s /input/assets/export.css /tmp/scratch/document.html /output/document.pdf
exec tar -C /output -cf - pandoc-version.txt pdf-version.txt document.pdf
