-- Only asset URLs resolved by Offish may reach a writer or renderer.
local file = assert(io.open('/input/assets/images.json', 'r'))
local assets = pandoc.json.decode(file:read('*a'))
file:close()

local function image_export(image)
  local name = assets[image.src] or assets[image.src:gsub('%%20', ' ')]
  if not name then
    return image.caption
  end
  image.src = '/input/assets/' .. name
  image.attr = pandoc.Attr()
  return image
end

local function link_export(link)
  local target = link.target:lower()
  if target:find('[\\\r\n%z]') or not (
    target:sub(1, 8) == 'https://' or target:sub(1, 7) == 'http://' or
    target:sub(1, 7) == 'mailto:' or target:sub(1, 1) == '#'
  ) then
    return link.content
  end
  return link
end

-- The editor stores exact <br> tags inside supported pipe-table cells.
local function table_breaks(element)
  return element:walk {
    RawInline = function(inline)
      if inline.format == 'html' and inline.text == '<br>' then
        return pandoc.LineBreak()
      end
    end
  }
end

return {
  {Table = table_breaks},
  {
    Meta = function() return {} end,
    Image = image_export,
    Link = link_export,
    RawInline = function(element) return pandoc.Str(element.text) end,
    RawBlock = function(element)
      if element.format ~= 'openxml' then
        return pandoc.Para({pandoc.Str(element.text)})
      end
    end
  }
}
