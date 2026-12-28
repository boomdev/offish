set -eu
pandoc --version > /output/pandoc-version.txt
IFS= read -r pandoc_version < /output/pandoc-version.txt
if [ "$pandoc_version" != 'pandoc 3.11' ]; then
  printf '%s\n' "DOCX export needs Pandoc 3.11 (found $pandoc_version)." >&2
  exit 1
fi
pandoc --print-default-data-file reference.docx > /tmp/scratch/reference.docx
pandoc -f gfm-yaml_metadata_block-tex_math_dollars-tex_math_gfm \
  /input/document.md --lua-filter=/input/assets/review.lua --lua-filter=/input/assets/filter.lua \
  --reference-doc=/tmp/scratch/reference.docx -o /output/document.docx
exec tar -C /output -cf - pandoc-version.txt document.docx
