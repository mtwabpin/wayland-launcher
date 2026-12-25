-- A note is { text, changed } in the list "note". Its first line is its title.
local current, deleted -- the key of the note in the editor, and the note that was deleted last

local function title(text)
  return text:match("%S[^\n]*") or "Empty note"
end

local function newest_first()
  local notes = store.all("note")
  table.sort(notes, function(a, b) return a.value.changed > b.value.changed end)
  return notes
end

local function list()
  local rows = {}
  for i, note in ipairs(newest_first()) do
    rows[i] = {
      id = note.key, title = title(note.value.text), note = time.format(note.value.changed, "%-d %b"),
      buttons = { { id = "delete", label = "Delete", tone = "error" } },
    }
  end
  return { id = "list", list = rows, search = true, empty = "No notes yet" }
end

local function save(text)
  if current then
    if store.get(current).text == text then return end
    store.set(current, { text = text, changed = time.now() })
  elseif text:match("%S") then
    current = store.add("note", { text = text, changed = time.now() })
  end
  page.card("list", list()) -- Only the list: the user may still be writing in the other card.
end

local function show()
  local note = current and store.get(current)
  if not note then current = nil end
  local buttons = { { id = "new", label = "New note", tone = "accent" } }
  if deleted then buttons[2] = { id = "undo", label = "Bring back “" .. title(deleted.text) .. "”" } end
  page.open {
    title = "Notes", columns = 2, buttons = buttons,
    cards = {
      list(),
      { id = "note", column = 2, submit = "Save", form = { { id = "text", label = "Note", text = note and note.text or "", lines = 16, hint = "Write something" } } },
    },
    on = {
      row = function(key, button)
        if button == "delete" then
          deleted = store.get(key)
          store.remove(key)
        else
          current = key
        end
        show()
      end,
      change = function(_, text) save(text) end,
      submit = function(values) save(values.text) end,
      button = function(id)
        if id == "undo" then
          current, deleted = store.add("note", deleted), nil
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
  store.add("note", { text = text, changed = time.now() })
  return "Kept. Type “notes” to see all of them."
end)

command("notes", function(args)
  current = args[1] and store.get(args[1]) and args[1] or current
  show()
end)

search(function(text)
  local found = {}
  for _, note in ipairs(newest_first()) do
    if #found < 8 and note.value.text:lower():find(text:lower(), 1, true) then
      found[#found + 1] = { title = title(note.value.text), run = { "notes", note.key } }
    end
  end
  return found
end)
