-- A note is { text, changed, pin } in the list "note". Its first line is its title, and changed a second. The launcher and other plugins read
-- them too, so a field that isn't known here stays as it is. A line such as “- [ ] milk” or “- [x] bread” can be ticked off. That changes
-- this one letter of the text.
local ROWS = 300 -- on the page. The search looks at all of them.
local LINES = 300 -- of a note with a checklist, on the page and in one answer in the log
local GONE = 500 -- deleted notes whose numbers are remembered

local current -- the key of the note in the editor
local wanted = "" -- what is in the search field
-- What can be taken back since the page was opened, the last one at the end: { key, value } of a deleted note, or { key, before, after }, its
-- text before and after “Untick all”.
local back = {}

-- The first `most` bytes, without half a letter at the end.
local function cut(text, most)
  if #text <= most then return text end
  while text:byte(most + 1) & 0xC0 == 0x80 do most = most - 1 end
  return text:sub(1, most)
end

local LINE = "()([^\n]+)" -- where it begins, and what is in it

-- The lines that can be ticked off: { start, at = the place of the space or the x, on, words, only = no other one has these words }.
local function boxes(text)
  local found, with = {}, {}
  for start, line in text:gmatch(LINE) do
    local at, mark, words = line:match("^[ \t]*[-*+] %[()([ xX])%] +(%S.*)$")
    if at then
      found[#found + 1] = { start = start, at = start + at - 1, on = mark ~= " ", words = words, only = not with[words] }
      if with[words] then with[words].only = false else with[words] = found[#found] end
    end
  end
  return found
end

-- For reading: “☐ milk” in place of “- [ ] milk”.
local function drawn(text)
  local function sign(mark) return mark == " " and "\n☐ " or "\n☑ " end
  return (("\n" .. text):gsub("\n[ \t]*[-*+] %[([ xX])%] ", sign):sub(2))
end

local function title(text)
  return drawn(text:match("%S[^\n]*") or "Empty note")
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
  return (cut(drawn(cut(text:sub(at or from, (at or from) + 403), 400)), 300):gsub("%s+", " "))
end

local function change(key, note, text)
  note.text, note.changed = text, math.floor(time.now())
  store.set(key, note)
end

-- ---------- deleted notes ----------

-- The number of the last note is free again when it is deleted, and the next one gets it. What the user sees of the old one, such as a row in the
-- log, must not count for the new one. So `gone` has how many were deleted, and the numbers of the last ones.
local function gone()
  return store.get("gone") or { count = 0, notes = {} }
end

-- Whether no note with this key was deleted since there were `count` deleted ones. When nobody knows, it was.
local function same(key, count)
  local all = gone()
  local since = all.count - count
  if since < 0 or since > #all.notes then return false end
  for i = #all.notes - since + 1, #all.notes do
    if all.notes[i] == key then return false end
  end
  return true
end

local function delete(key)
  local value = store.get(key)
  if not value then return end
  local all = gone()
  all.count = all.count + 1
  all.notes[#all.notes + 1] = key
  if #all.notes > GONE then table.remove(all.notes, 1) end
  store.set("gone", all)
  store.remove(key)
  back[#back + 1] = { key = key, value = value, count = all.count }
end

-- Brings a deleted note back and returns its key.
local function restore(last)
  if store.get(last.key) then return store.add("note", last.value) end -- A new one has its number.
  store.set(last.key, last.value)
  local all = gone()
  local i = #all.notes - (all.count - last.count)
  if all.notes[i] == last.key then
    all.notes[i] = "" -- It is the same note as before.
    store.set("gone", all)
  end
  return last.key
end

-- ---------- lines to tick off ----------

-- Tells texts apart that are too long to be kept for that (FNV-1a).
local function sum(text)
  local n = 0xcbf29ce484222325
  for i = 1, #text do n = (n ~ text:byte(i)) * 0x100000001b3 end
  return string.format("%x", n)
end

-- What the user sees of a line, for `tick`. `count` is that of `gone`.
local function seen(key, line, count)
  return { note = key, gone = count, at = line.at, on = line.on, words = sum(line.words), only = line.only }
end

-- The text with these lines ticked, or open again.
local function marked(text, some, on)
  local parts, from = {}, 1
  for _, b in ipairs(some) do
    parts[#parts + 1] = text:sub(from, b.at - 1) .. (on and "x" or " ")
    from = b.at + 1
  end
  return table.concat(parts) .. text:sub(from)
end

-- Ticks a line that the user has seen, or opens it again: the one with these words at this place, or, when somebody has changed the note since,
-- in another place, if there was only one with these words and there still is. Returns the note and the line, or nothing when it isn't there.
local function tick(old, on)
  local note, line = same(old.note, old.gone) and store.get(old.note), nil
  for _, b in ipairs(note and boxes(note.text) or {}) do
    local here = b.at == old.at
    if (here or old.only and b.only) and sum(b.words) == old.words then line = b end
    if line and here then break end
  end
  if not line then return end
  if line.on ~= on then change(old.note, note, marked(note.text, { line }, on)) end
  line.on = on
  return note, line
end

-- “2 of 5 done”, and whether any is.
local function progress(all)
  local done = 0
  for _, b in ipairs(all) do done = done + (b.on and 1 or 0) end
  return done .. " of " .. #all .. " done", done > 0
end

-- ---------- the page ----------

local as_text = false -- A note with a checklist has two tabs, one to tick off its lines and one to write.
-- What `tick` needs for each line there, by the id of its row, or false for a line that can't be ticked off. The id has the words in it, too: a press
-- can come from a page that the user saw before the last change.
local lines = {}
local said -- in place of a title, until the page is drawn again
local parts = "" -- what the page has only for a checklist

-- A field that is told the same text as the last time keeps what was typed since. With another id it takes any text.
local field, told, typed = "text", "", ""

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

-- A note with a checklist, line by line. Nothing for a note without one. Then whether a line is ticked.
local function checklist(text)
  lines = {}
  local all, rows, count = boxes(text), {}, 0
  if #all == 0 then return nil, false end
  local deleted, n = gone().count, 1
  for start, line in text:gmatch(LINE) do
    if line:find("%S") then count = count + 1 end
    if count > #rows and count <= LINES then
      local b = all[n]
      if b and b.start == start then n = n + 1 else b = nil end
      local id = current .. " " .. start .. " " .. sum(b and b.words or line)
      rows[count] = { id = id, title = cut(b and b.words or line, 300), check = b and b.on }
      lines[id] = b and seen(current, b, deleted) or false
    end
  end
  local about, ticked = progress(all)
  if count > LINES then about = about .. ". These are the first " .. LINES .. " of " .. count .. " lines" end
  return { id = "lines", title = about, column = 2, list = rows }, ticked
end

local function editor()
  return { id = "note", column = 2, submit = "Save", form = {
    { id = field, label = "Note", text = told, lines = 16, hint = "Write something" },
  } }
end

local show

local function save(text)
  typed = text
  local note = current and store.get(current)
  if note then
    if note.text == text then return end
    change(current, note, text)
  elseif text:match("%S") then
    current = store.add("note", { text = text, changed = math.floor(time.now()), pin = false })
  end
  as_text = true
  local card, ticked = checklist(text)
  if parts ~= (card and tostring(ticked) or "") then return show(true) end
  page.card("list", list()) -- Only the list: the user may still be writing in the other card.
end

-- Returns the key of the note that it was about.
local function take_back()
  local last = table.remove(back)
  if not last.before then return restore(last) end
  change(last.key, store.get(last.key), last.before)
  return last.key
end

-- The label of the button for it.
local function to_take_back()
  local last = back[#back]
  -- Once the note has changed, the text from before would undo that too.
  while last and last.before and (store.get(last.key) or {}).text ~= last.after do
    table.remove(back)
    last = back[#back]
  end
  return last and (last.before and "Tick them again" or "Bring back " .. short(last.value.text))
end

-- After a press on a line. `line` is what `lines` has for it, `on` whether it is ticked from now on.
local function pressed(line, on)
  if line == false then
    as_text = true
  elseif not (line and tick(line, on)) then
    said = "This line has changed or is gone, so nothing was ticked"
  end
end

-- `writing`: the user may still be writing, so the field keeps its text.
function show(writing)
  local note = current and store.get(current)
  if not note then current = nil end
  local text = note and note.text or ""
  if not writing then
    if typed ~= told and typed ~= text then field = field == "text" and "again" or "text" end
    told, typed = text, text
  end
  local card, ticked = checklist(text)
  parts = card and tostring(ticked) or ""
  local buttons = { { id = "new", label = "New note", tone = "accent" } }
  if note then buttons[2] = { id = "pin", label = note.pin and "Unpin" or "Pin to the top" } end
  if ticked then buttons[3] = { id = "untick", label = "Untick all" } end
  local last = to_take_back()
  if last then buttons[#buttons + 1] = { id = "undo", label = last } end
  local right = card and not as_text and card or editor()
  right.title, said = said or right.title, nil
  page.open {
    title = "Notes", columns = 2, buttons = buttons, tabs = card and { "List", "Text" }, tab = as_text and 2 or 1,
    cards = {
      { id = "find", submit = false, form = { { id = "words", label = "Search", text = wanted } } },
      list(),
      right,
    },
    on = {
      tab = function(number)
        as_text = number == 2
        show()
      end,
      row = function(key, button, card)
        if card == "lines" then
          local line = lines[key]
          pressed(line, line and not line.on)
        elseif button == "delete" then
          delete(key)
        else
          current, as_text = key, false
        end
        show()
      end,
      check = function(key, on)
        pressed(lines[key], on)
        show()
      end,
      change = function(_, text, card)
        if card == "note" then return save(text) end
        wanted = text
        page.card("list", list())
      end,
      submit = function(values, card)
        if card == "note" then
          told = values[field] or values.text -- After this the window takes the next text in any case.
          save(told)
          return page.card("note", editor())
        end
        wanted = values.words
        local first = find(wanted)[1]
        if first then current, as_text = first.key, false end
        show()
      end,
      button = function(id)
        local note = current and store.get(current)
        if id == "undo" then
          if to_take_back() then current, as_text = take_back(), false end
        elseif id == "pin" then
          if note then
            note.pin = not note.pin
            store.set(current, note)
          end
        elseif id == "untick" then
          if note then
            local before = note.text
            change(current, note, marked(before, boxes(before), false))
            back[#back + 1] = { key = current, before = before, after = note.text }
          end
        else
          current = nil
        end
        show()
      end,
    },
  }
end

-- ---------- the commands ----------

-- A line to tick off as a row in the log. Enter on it does what its box offers, however old the row is.
local function row(key, line, count, about)
  return {
    id = key .. " " .. line.at, title = (line.on and "☑ " or "☐ ") .. cut(line.words, 300), subtitle = about or "",
    data = seen(key, line, count),
  }
end

-- “notes list shopping”. False when no note with these words has such lines.
local function listed(words)
  local left, more, count = LINES, 0, gone().count
  for _, note in ipairs((find(words))) do
    local all, rows = boxes(note.value.text), {}
    for i = 1, math.min(#all, left) do rows[i] = row(note.key, all[i], count) end
    left, more = left - #rows, more + #all - #rows
    if #rows > 0 then
      out.text { { text = cut(title(note.value.text), 300), bold = true }, { text = "  " .. progress(all), tone = "dim" } }
      out.list(rows)
    end
  end
  if more > 0 then out.text("and " .. more .. " more. “notes list <words>” shows only the notes with these words", "dim") end
  return left < LINES
end

command("note", function(args, call)
  local text = call.rest ~= "" and call.rest or call.input or ""
  -- All of it in quotes is one text, whatever is in it: “note "this | that"”. Other programs hand over theirs like this.
  if #args == 1 and text:find("^[\"']") then text = args[1] end
  if not text:match("%S") then return show() end
  store.add("note", { text = text, changed = math.floor(time.now()), pin = false })
  return "Kept " .. short(text) .. ". “notes” shows all of them"
end)

command("notes", function(args, call)
  if args[1] and args[1]:match("^note/%d+$") and store.get(args[1]) then
    current = args[1] -- From the search below.
  elseif (args[1] or ""):lower() == "list" and listed(table.concat(args, " ", 2)) then
    return
  elseif call.rest:lower() == "list" and #find("list") == 0 then
    return "No note has lines to tick off, such as “- [ ] milk”"
  elseif call.rest ~= "" then
    wanted = call.rest
    local first = find(wanted)[1]
    current = first and first.key
  end
  show()
end)

-- A row of “notes list”.
on("activate", function(old)
  local note, line = tick(old, not old.on)
  if not note then error("The note has changed since, so this row doesn't fit any more. “notes list” shows the lines as they are now", 0) end
  out.list { row(old.note, line, old.gone, short(note.text) .. ", " .. progress(boxes(note.text))) }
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
