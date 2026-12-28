-- Pandoc's DOCX reader gives review annotations as attributed spans in all mode.
-- Serialize metadata as inert HTML comments without HTML/comment/table delimiters.
local function marker(name, values)
  local payload = ''
  if values then
    local json = pandoc.json.encode(values):gsub('[<>|%-]', function(char)
      return ('\\u%04x'):format(char:byte())
    end)
    payload = ' ' .. json
  end
  return pandoc.RawInline('gfm', '<!-- offish:' .. name .. payload .. ' -->')
end

local function text_metadata(span)
  return {author = span.attributes.author or '', date = span.attributes.date}
end

local function convert_span(span)
  local kind = span.classes[1]
  if kind == 'comment-start' or kind == 'comment-end' then
    local id = span.attributes.id
    if not id then return {} end
    local values = {id = id}
    if kind == 'comment-start' then
      values = text_metadata(span)
      values.id = id
      local text = pandoc.write(pandoc.Pandoc({pandoc.Plain(span.content)}), 'plain', {wrap_text = 'none'})
      values.text = text:gsub('\n$', '')
    end
    local result = pandoc.List({marker(kind, values)})
    if kind == 'comment-end' then result:extend(span.content) end
    return result
  elseif kind == 'insertion' or kind == 'deletion' then
    local result = pandoc.List({marker(kind .. '-start', text_metadata(span))})
    result:extend(span.content)
    result:insert(marker(kind .. '-end'))
    return result
  end
end

return {{Span = convert_span}}
