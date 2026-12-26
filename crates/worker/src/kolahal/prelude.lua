-- What a plugin of Kolahal finds in Lua. prelude.js does the same for JavaScript: change both together. All the work is in Rust, in
-- calls.rs: native(name, ...) returns true and a value, or false and the error.
local native, compile, encode, decode, spent = ...
local error, type, tostring, pack, unpack, concat = error, type, tostring, table.pack, table.unpack, table.concat

local function call(name)
  return function(...)
    local ok, value = native(name, ...)
    -- The line in the plugin.
    if not ok then error(value, 2) end
    return value
  end
end

for space, names in pairs {
  http = "get cached request base64", rss = "fetch fresh parse", store = "get set", secrets = "get", md = "escape",
  fmt = "bold italic underline strike mono code color tag link list table plain bar bars ranges stats clock day ago duration",
  page = "show log", widget = "show clear", form = "error", web = "open", clipboard = "get set", launcher = "run", termux = "run",
  device = "battery network vpn unlocks unlockLimit dnd setDnd work setWork", apps = "list", notifications = "recent",
  todos = "list setDone add", notes = "list add", reminders = "list add", calendar = "events", feeds = "unread",
  usage = "today days data unused summary", backup = "text zip files", wallpaper = "set", files = "list read write delete zip",
  db = "query exec batch size export", schedule = "at list cancel", shader = "give play redraw",
} do
  local t = {}
  for name in names:gmatch("%a+") do t[name] = call(space .. "." .. name) end
  _G[space] = t
end
for _, name in ipairs { "logs", "status", "allowed", "notify", "sleep" } do _G[name] = call(name) end

function shader.picture() return nil, "This launcher can't draw a shader as a picture for a plugin" end

-- log and md.log return the line, which can change while the plugin runs: line.set(title, body, ctx), or line:set(…).
local lines = setmetatable({}, { __mode = "k" })
local function logs(name, markdown)
  return function(...)
    local ok, number = native(name, ...)
    if not ok then error(number, 2) end
    local line = {}
    function line.set(a, ...)
      if a == line then native("line.set", number, markdown, ...) else native("line.set", number, markdown, a, ...) end
      return line
    end
    lines[line] = true
    return line
  end
end
log, md.log = logs("log", false), logs("md.log", true)

function print(...)
  local parts = pack(...)
  for i = 1, parts.n do parts[i] = tostring(parts[i]) end
  log(concat(parts, "\t"))
end

os = {
  time = call("os.time"),
  date = call("os.date"),
  clock = spent,
  difftime = function(a, b) return a - (b or 0) + 0.0 end,
}

json = {
  encode = function(value)
    local ok, text = encode(value)
    if not ok then error(text, 2) end
    return text
  end,
  decode = function(text)
    if type(text) ~= "string" then error("json.decode: this must be text", 2) end
    local ok, value = decode(text)
    if not ok then error(value, 2) end
    return value
  end,
}

-- Keeps all that f changes, or nothing of it after an error.
function db.transaction(f)
  if type(f) ~= "function" then error("db.transaction expects a function\nSuch as db.transaction(function() … end)", 2) end
  local ok, problem = native("db.transaction", "begin")
  if not ok then error(problem, 2) end
  local result = pack(pcall(f))
  ok, problem = native("db.transaction", result[1] and "commit" or "rollback")
  if not result[1] then error(result[2], 0) end
  if not ok then error(problem, 2) end
  return unpack(result, 2, result.n)
end

-- Its functions stay here. g is the grid, and g.put(…) and g:put(…) are the same.
local spec
local grid = { cols = 80, rows = 25 }
for name in ("put fill clear box bar"):gmatch("%a+") do
  grid[name] = function(a, ...)
    local ok, problem
    if a == grid then ok, problem = native("tty." .. name, ...) else ok, problem = native("tty." .. name, a, ...) end
    if not ok then error(problem, 2) end
  end
end
tty = {
  screen = function(s)
    if type(s) ~= "table" then error("tty.screen expects a table\nSuch as tty.screen{ start = …, frame = … }", 2) end
    if type(s.start) ~= "function" and type(s.frame) ~= "function" then error("tty.screen needs a start or a frame function", 2) end
    local ok, problem = native("tty.screen", { fps = s.fps, title = s.title })
    if not ok then error(problem, 2) end
    spec = s
  end,
}
local function screen(name, a, b)
  local f = spec and spec[name]
  -- Any key or click closes a screen that has no function for it.
  if type(f) ~= "function" then return name ~= "key" and name ~= "tap" end
  if name == "frame" then return f(grid, a, b) end
  if name == "key" or name == "tap" then return f(a, b) end
  return f(grid)
end

-- For the plugin's own files that its @modules line names.
local loaded, opening = {}, {}
function require(name)
  if type(name) ~= "string" then error('require expects the name of a module\nSuch as require("forecast")', 2) end
  if loaded[name] then return loaded[name][1] end
  if opening[name] then error("modules require each other in a circle: " .. name, 2) end
  local ok, source = native("module", name)
  if not ok then error("no module named '" .. name .. "'\n" .. source, 2) end
  local f, problem = compile(source, "@" .. name .. ".lua")
  if not f then error(problem, 0) end
  opening[name] = true
  loaded[name] = { (f()) }
  opening[name] = nil
  return loaded[name][1]
end

local function render(...)
  local all = pack(...)
  if all.n == 0 or all.n == 1 and (all[1] == nil or lines[all[1]]) then return nil end
  for i = 1, all.n do
    local ok, text = encode(all[i])
    all[i] = type(all[i]) == "table" and ok and text or tostring(all[i])
  end
  return concat(all, "\t")
end

return render, screen
