-- Staging replaces recognized Markdown comments with document-specific tokens so
-- a marker at the beginning of a paragraph cannot become a raw HTML block.
local file = assert(io.open('/input/assets/review.json', 'r'))
local staged = pandoc.json.decode(file:read('*a'))
file:close()
local native = FORMAT == 'docx'
local revision

local function valid_xml(text)
  return (text:gsub('[%z\1-\8\11\12\14-\31]', ''))
end

local function attributes(marker)
  local attrs = {author = valid_xml(marker.author or 'Offish')}
  local date = marker.date
  if date and date:match('^%d%d%d%d%-%d%d%-%d%dT%d%d:%d%d:%d%d[%.%d%+%-%:Z]+$') then
    attrs.date = date
  end
  return attrs
end

local function comment_content(text)
  local inlines = pandoc.List()
  local lines = valid_xml(text):gsub('\r\n', '\n'):gsub('\r', '\n')
  for line in (lines .. '\n'):gmatch('(.-)\n') do
    if #inlines > 0 then inlines:insert(pandoc.LineBreak()) end
    inlines:insert(pandoc.Str(line))
  end
  return inlines
end

local function comment_span(marker)
  local attrs = marker.kind == 'comment-start' and attributes(marker) or {}
  attrs.id = marker.id
  return pandoc.Span(marker.text and comment_content(marker.text) or {},
    pandoc.Attr('', {marker.kind}, attrs))
end

local containers = {
  Emph = true, Strong = true, Strikeout = true, Underline = true, SmallCaps = true,
  Subscript = true, Superscript = true, Quoted = true, Link = true, Span = true,
}

local function contains_token(inline)
  return pandoc.utils.stringify(inline):find(staged.prefix, 1, true) ~= nil
end

local function rewrite_inlines(inlines)
  local result, runs = pandoc.List(), pandoc.List()
  local function flush()
    if #runs == 0 then return end
    if revision then
      if native then
        local class = revision.kind == 'insertion-start' and 'insertion' or 'deletion'
        result:insert(pandoc.Span(runs, pandoc.Attr('', {class}, attributes(revision))))
      elseif revision.kind == 'insertion-start' then
        result:extend(runs)
      end
    else
      result:extend(runs)
    end
    runs = pandoc.List()
  end
  local function emit_marker(marker)
    if not marker.active then return end
    flush()
    if marker.kind == 'comment-start' or marker.kind == 'comment-end' then
      if native then result:insert(comment_span(marker)) end
    elseif marker.kind == 'insertion-start' or marker.kind == 'deletion-start' then
      revision = marker
    elseif marker.kind == 'insertion-end' or marker.kind == 'deletion-end' then
      revision = nil
    end
  end
  for _, inline in ipairs(inlines) do
    if inline.t == 'Str' then
      local text, pos = inline.text, 1
      while true do
        local first, last, index = text:find(staged.prefix .. '(%d+)Z', pos)
        if not first then break end
        if pos < first then runs:insert(pandoc.Str(text:sub(pos, first - 1))) end
        local marker = staged.markers[tonumber(index) + 1]
        if not marker or marker.kind == 'toc' then
          runs:insert(pandoc.Str(text:sub(first, last)))
        else
          emit_marker(marker)
        end
        pos = last + 1
      end
      if pos <= #text then runs:insert(pandoc.Str(text:sub(pos))) end
    elseif containers[inline.t] and contains_token(inline) then
      flush()
      inline.content = rewrite_inlines(inline.content)
      if #inline.content > 0 then result:insert(inline) end
    else
      runs:insert(inline)
    end
  end
  flush()
  return result, false
end

-- A live field lets Word use its own pagination, heading styles and navigation.
local word_toc = [[<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>
<w:p><w:pPr><w:pStyle w:val="TOCHeading"/></w:pPr><w:r><w:t>Contents</w:t></w:r></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin" w:dirty="true"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-6" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Update this field in Word to display the table of contents.</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
</w:sdtContent></w:sdt>]]

local function toc_blocks(doc)
  local headings = pandoc.List()
  if not native then
    doc:walk {Header = function(header)
      local title = pandoc.utils.stringify(header.content)
      headings:insert({pandoc.Plain({pandoc.Link(title, '#' .. header.identifier)})})
    end}
  end
  local blocks = pandoc.List()
  for _, block in ipairs(doc.blocks) do
    local index = block.t == 'Para' and #block.content == 1 and block.content[1].t == 'Str'
      and block.content[1].text:match('^' .. staged.prefix .. '(%d+)Z$')
    local marker = index and staged.markers[tonumber(index) + 1]
    if marker and marker.kind == 'toc' then
      if native then
        blocks:insert(pandoc.RawBlock('openxml', word_toc))
      else
        blocks:insert(pandoc.Para({pandoc.Strong('Contents')}))
        if #headings > 0 then blocks:insert(pandoc.BulletList(headings)) end
      end
    else
      blocks:insert(block)
    end
  end
  doc.blocks = blocks
  return doc
end

return { { traverse = 'topdown', Inlines = rewrite_inlines }, { Pandoc = toc_blocks } }
