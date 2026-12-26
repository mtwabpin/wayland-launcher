-- What a plugin finds when it starts. prelude.js does the same for JavaScript: change both together.
-- ask(name, ...) sends a request to the launcher and returns true and the answer, or false and the error.
local ask, compile, encode, decode, read_feed, base, names = ...
local handlers = { command = {}, timer = {}, event = {}, page = {} }

-- Always called as `return call(...)`, so that level 2 is the line in the plugin.
local function call(name, ...)
  local ok, value = ask(name, ...)
  if ok then return value end
  error(value, 2)
end

for _, name in ipairs(names) do
  local space, key = name:match("^(%w+)%.(%w+)$")
  local f = function(...) return call(name, ...) end
  if space then
    _G[space] = _G[space] or {}
    _G[space][key] = f
  else
    _G[name] = f
  end
end

-- A block in the log that can change later: local p = out.progress(0, "Loading") p.set(1, "Done")
for _, kind in ipairs { "text", "grid", "big", "table", "list", "progress" } do
  local add = function(...)
    local ok, number = ask("out." .. kind, ...)
    if not ok then error(number, 2) end
    return { set = function(...) return call("out.set", number, kind, ...) end }
  end
  out[kind] = add
end

-- The launcher counts tabs and values from 0, Lua from 1.
local events = { "tab", "button", "row", "check", "select", "change", "submit", "key", "tick", "closed" }
local function with(t, key, value)
  local copy = {}
  for k, v in pairs(t) do copy[k] = v end
  if key then copy[key] = value end
  return copy
end
local function count(t, key)
  if type(t) == "table" and type(t[key]) == "number" then return with(t, key, t[key] - 1) end
  return t
end

function page.open(p)
  if type(p) ~= "table" then error("page.open: this needs a table", 2) end
  if type(p.on) == "table" then
    local on = with(p.on)
    handlers.page = {}
    for _, name in ipairs(events) do handlers.page[name], on[name] = on[name], nil end
    local other = next(on)
    if other then error("page.open: there is no event “" .. tostring(other) .. "”. There are: " .. table.concat(events, ", "), 2) end
  end
  p = count(with(p, "on", nil), "tab")
  if type(p.cards) == "table" then
    local cards = {}
    for i, card in ipairs(p.cards) do cards[i] = count(card, "selected") end
    p.cards = cards
  end
  return call("page.open", p)
end
function page.card(id, card) return call("page.card", id, count(card, "selected")) end

function print(...)
  local parts = table.pack(...)
  for i = 1, parts.n do parts[i] = tostring(parts[i]) end
  return call("log", table.concat(parts, "\t"))
end

json = {
  encode = function(value)
    local ok, text = encode(value)
    if not ok then error(text, 2) end
    return text
  end,
  decode = function(text)
    local ok, value = decode(text)
    if not ok then error(value, 2) end
    return value
  end,
}

-- The plugin's database. It is in this process, and only its pages go to the launcher.
for _, what in ipairs { "query", "exec", "batch", "size" } do
  local name = "db." .. what
  db[what] = function(sql, values)
    if what ~= "size" and type(sql) ~= "string" then error(name .. ": the SQL must be text", 2) end
    if values ~= nil and type(values) ~= "table" then error(name .. ": the values must be in a table", 2) end
    if what == "batch" and not values then error(name .. ": this needs a list with the values of each row", 2) end
    local ok, value = base(what, what ~= "size" and sql or nil, what == "batch" and values or { values })
    if not ok then error(name .. ": " .. value, 2) end
    return value
  end
end
-- Keeps all that f changes, or nothing of it after an error.
function db.transaction(f)
  if type(f) ~= "function" then error("db.transaction: this needs a function", 2) end
  local ok, e = base("begin")
  if not ok then error("db.transaction: " .. e, 2) end
  local result = table.pack(pcall(f))
  if not result[1] then
    base("rollback")
    error(result[2], 0)
  end
  ok, e = base("commit")
  if not ok then error("db.transaction: " .. e, 2) end
  return table.unpack(result, 2, result.n)
end

feed = {
  parse = function(text)
    if type(text) ~= "string" then error("feed.parse: this must be text", 2) end
    local ok, value = read_feed(text)
    if not ok then error("feed.parse: " .. value, 2) end
    return value
  end,
}

local function handler(kind, name, f)
  if type(name) ~= "string" or type(f) ~= "function" then
    error("this needs a name and a function", 3)
  end
  handlers[kind][name] = f
end
function command(name, f) handler("command", name, f) end
function timer(name, f) handler("timer", name, f) end
function on(name, f) handler("event", name, f) end
function search(f) handler("event", "search", f) end

local loaded = {}
function require(name)
  if loaded[name] == nil then
    local ok, source = ask("source", name)
    if not ok then error(source, 2) end
    local f, e = compile(source, "@" .. name .. ".lua")
    if not f then error(e, 0) end
    local value = f(name)
    loaded[name] = value == nil or value
  end
  return loaded[name]
end

return function(kind, name, ...)
  local f = handlers[kind][name]
  if kind == "page" then
    if not f then return end
    if name == "tab" or name == "select" then return f((...) + 1, select(2, ...)) end
  end
  if f then return f(...) end
  error("no handler for the " .. kind .. " “" .. name .. "”", 0)
end
