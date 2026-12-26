-- A note is { text, changed, pin } in the list "note". Its first line is its title, and changed a second. The launcher and other plugins read
-- them too, so a field that isn't known here stays as it is.
local ROWS = 300 -- on the page. The search looks at all of them.

local current -- the key of the note in the editor
local wanted = "" -- what is in the search field
local deleted = {} -- { key, value } of each since the page was opened, the last one at the end

local function title(text)
  return text:match("%S[^\n]*") or "Empty note"
end

-- The first `most` bytes, without half a letter at the end.
local function cut(text, most)
  if #text <= most then return text end
  while text:byte(most + 1) & 0xC0 == 0x80 do most = most - 1 end
  return text:sub(1, most)
end

-- For a line in the log or a button.
local function short(text)
  local name = title(text)
  local start = cut(name, 40)
  return "“" .. start .. (start == name and "”" or "…”")
end

-- `lower` only knows A to Z. The letters from À to Þ are two bytes, C3 and one that is 32 below that of the small letter.
local function small(text)
  return (text:lower():gsub("\xC3([\x80-\x9E])", function(c) return "\xC3" .. string.char(c:byte() + 32) end))
end

-- The notes that have all of these words, the pinned ones first, then the newest. The second answer is the words.
local function find(text)
  local words, found = {}, {}
  for word in small(text):gmatch("%S+") do words[#words + 1] = word end
  for _, note in ipairs(store.all("note")) do
    local has, all = #words > 0 and small(note.value.text), true
    for _, word in ipairs(words) do all = all and has:find(word, 1, true) ~= nil end
    if all then found[#found + 1] = note end
  end
  table.sort(found, function(a, b)
    local first, second = a.value.pin or false, b.value.pin or false
    if first ~= second then return first end
    return (a.value.changed or 0) > (b.value.changed or 0)
  end)
  return found, words
end

-- What stands beside the title: the text from the line on that has the first word of the search, or from the second line on.
local function beside(text, word)
  local _, stop = text:find("%S[^\n]*")
  local from = text:find("%S", (stop or 0) + 1) or #text + 1
  local at = word and small(text):find(word, from, true)
  while at and at > from and text:byte(at - 1) ~= 10 do at = at - 1 end
  return (cut(text:sub(at or from, (at or from) + 400), 300):gsub("%s+", " "))
end

local function list()
  local rows, found, words = {}, find(wanted)
  for i = 1, math.min(#found, ROWS) do
    local note = found[i].value
    rows[i] = {
      id = found[i].key, title = cut(title(note.text), 300), subtitle = beside(note.text, words[1]),
      note = (note.pin and "Pinned · " or "") .. time.format(note.changed or 0, "%-d %b"),
      buttons = { { id = "delete", label = "Delete", tone = "error" } },
    }
  end
  local more = #found > ROWS and "The first " .. ROWS .. " of " .. #found .. " notes" or ""
  return { id = "list", title = more, list = rows, empty = #words > 0 and "Nothing found" or "No notes yet" }
end

-- A field that is told the same text as the last time keeps what was typed since. With another id it takes any text.
local field, told, typed = "text", "", ""

local function save(text)
  typed = text
  local note = current and store.get(current)
  if note then
    if note.text == text then return end
    note.text, note.changed = text, math.floor(time.now())
    store.set(current, note)
  elseif text:match("%S") then
    current = store.add("note", { text = text, changed = math.floor(time.now()), pin = false })
  end
  page.card("list", list()) -- Only the list: the user may still be writing in the other card.
end

local function bring_back()
  local last = table.remove(deleted)
  -- The key of the last note is free again when it is deleted, so a new one can have it.
  if store.get(last.key) then return store.add("note", last.value) end
  store.set(last.key, last.value)
  return last.key
end

local function show()
  local note = current and store.get(current)
  if not note then current = nil end
  local text = note and note.text or ""
  if typed ~= told and typed ~= text then field = field == "text" and "again" or "text" end
  told, typed = text, text
  local buttons = { { id = "new", label = "New note", tone = "accent" } }
  if note then buttons[2] = { id = "pin", label = note.pin and "Unpin" or "Pin to the top" } end
  local last = deleted[#deleted]
  if last then buttons[#buttons + 1] = { id = "undo", label = "Bring back " .. short(last.value.text) } end
  page.open {
    title = "Notes", columns = 2, buttons = buttons,
    cards = {
      { id = "find", submit = false, form = { { id = "words", label = "Search", text = wanted } } },
      list(),
      { id = "note", column = 2, submit = "Save", form = {
        { id = field, label = "Note", text = text, lines = 16, hint = "Write something" },
      } },
    },
    on = {
      row = function(key, button)
        if button == "delete" then
          local value = store.get(key)
          if value then deleted[#deleted + 1] = { key = key, value = value } end
          store.remove(key)
        else
          current = key
        end
        show()
      end,
      change = function(_, text, card)
        if card == "note" then return save(text) end
        wanted = text
        page.card("list", list())
      end,
      submit = function(values, card)
        if card == "note" then return save(values[field] or values.text) end
        wanted = values.words
        local first = find(wanted)[1]
        current = first and first.key or current
        show()
      end,
      button = function(id)
        if id == "undo" then
          current = bring_back()
        elseif id == "pin" then
          local value = store.get(current)
          if value then
            value.pin = not value.pin
            store.set(current, value)
          end
        else
          current = nil
        end
        show()
      end,
    },
  }
end

command("note", function(_, call)
  local text = call.rest ~= "" and call.rest or call.input or ""
  if not text:match("%S") then return show() end
  store.add("note", { text = text, changed = math.floor(time.now()), pin = false })
  return "Kept " .. short(text) .. ". “notes” shows all of them"
end)

command("notes", function(args, call)
  if args[1] and args[1]:match("^note/%d+$") and store.get(args[1]) then
    current = args[1] -- From the search below.
  elseif call.rest ~= "" then
    wanted = call.rest
    local first = find(wanted)[1]
    current = first and first.key
  end
  show()
end)

search(function(text)
  local results, found, words = {}, find(text)
  for i = 1, math.min(#found, 8) do
    local note = found[i].value
    local key = found[i].key
    results[i] = { id = key, title = cut(title(note.text), 300), subtitle = beside(note.text, words[1]), run = { "notes", key } }
  end
  return results
end)
