-- Rates: Frankfurter (frankfurter.dev), a blend of what central banks publish.
-- All of them are fetched together and kept, so nobody else learns what is converted.
local RATES = "https://api.frankfurter.dev/v2/rates"
local FRESH = 12 * 3600
local DAY = 24 * 3600

local SYMBOLS = {
  ["%$"] = "usd", ["€"] = "eur", ["£"] = "gbp", ["¥"] = "jpy", ["₹"] = "inr", ["₩"] = "krw", ["₺"] = "try", ["₴"] = "uah", ["₽"] = "rub",
  ["₪"] = "ils", ["₫"] = "vnd", ["฿"] = "thb", ["₱"] = "php", ["₿"] = "btc",
}
-- The best known one where several share a name.
local NAMES = {
  dollar = "USD", dollars = "USD", euro = "EUR", euros = "EUR", pound = "GBP", pounds = "GBP", sterling = "GBP", yen = "JPY", yuan = "CNY",
  renminbi = "CNY", franc = "CHF", francs = "CHF", rupee = "INR", rupees = "INR", won = "KRW", real = "BRL", reais = "BRL", zloty = "PLN",
  shekel = "ILS", shekels = "ILS", hryvnia = "UAH", forint = "HUF", baht = "THB", rand = "ZAR", bitcoin = "BTC", bitcoins = "BTC",
}
-- Without cents.
local WHOLE = { JPY = true, KRW = true, VND = true, CLP = true, ISK = true, PYG = true, UGX = true, XAF = true, XOF = true, XPF = true }

-- ---------- rates ----------

local function fetch()
  local rates, day, count = { EUR = 1 }, "", 0
  local rows = http.json(RATES, { query = { base = "eur" } })
  for _, row in ipairs(type(rows) == "table" and rows or {}) do
    if type(row) == "table" and type(row.quote) == "string" and type(row.rate) == "number" and row.rate > 0 and row.rate < math.huge then
      rates[row.quote], count = row.rate, count + 1
      if type(row.date) == "string" and row.date > day then day = row.date end
    end
  end
  if count == 0 then error("frankfurter.dev gave no rates", 0) end
  local kept = { at = time.now(), day = day, rates = rates }
  store.set("rates", kept)
  return kept
end

-- What went wrong, without the place in this file.
local function reason(problem) return (tostring(problem):gsub("^main%.lua:%d+: ", "")) end

-- Old rates are better than none. While the user types, they are also better than waiting.
local function load(typing)
  local kept = store.get("rates")
  if kept and (typing or math.abs(time.now() - kept.at) < FRESH) then return kept end
  local ok, new = pcall(fetch)
  if ok then return new end
  if kept then return kept end
  error(reason(new), 0)
end

local function written(day, format)
  local ok, text = pcall(function() return time.format(time.parse(day), format) end)
  return ok and text or day
end

local function day_of(kept) return written(kept.day, "%-d %B %Y") end

-- ---------- reading ----------

local function code(word, rates)
  local upper = word:upper()
  if rates[upper] then return upper end
  return NAMES[word:lower()]
end

-- 1234.5 and 1,234.50, but also 1.234,50 and 2,5
local function number(word)
  if not word:match("^[%d.,]+$") then return nil end
  if word:match(",%d%d?$") then
    word = word:gsub("%.", ""):gsub(",", ".")
  else
    word = word:gsub(",", "")
  end
  local n = tonumber(word)
  return n and n < 1e15 and n or nil
end

-- "20 usd to eur", "$20 in euros", "usd eur". Returns the amount, the currencies and the first word that is neither.
local function read(text, rates)
  text = text:lower()
  for symbol, name in pairs(SYMBOLS) do text = text:gsub(symbol, " " .. name .. " ") end
  text = text:gsub("=", " = "):gsub("(%d)(%a)", "%1 %2"):gsub("(%a)(%d)", "%1 %2")
  local amount, codes = nil, {}
  for word in text:gmatch("%S+") do
    local n = number(word)
    if n and not amount then
      amount = n
    elseif code(word, rates) and #codes < 2 then
      codes[#codes + 1] = code(word, rates)
    elseif not (word == "to" or word == "in" or word == "into" or word == "=") then
      return nil, codes, word
    end
  end
  return amount, codes
end

local function list(rates)
  local all = {}
  for word in settings.others:gmatch("[^%s,;]+") do all[#all + 1] = code(word, rates) end
  return all
end

local function home(rates) return code(settings.home, rates) or "EUR" end

-- ---------- writing ----------

local function commas(text)
  local whole, rest = text:match("^(%d+)(.*)$")
  whole = whole:reverse():gsub("(%d%d%d)", "%1,"):reverse():gsub("^,", "")
  return whole .. rest
end

-- With so many digits that count.
local function figure(value, digits)
  if value == 0 then return "0" end
  local decimals = digits - 1 - math.floor(math.log(value, 10))
  return commas(string.format("%." .. math.max(0, math.min(12, decimals)) .. "f", value))
end

local function money(value, name)
  if value > 0 and value < 0.1 then return figure(value, 3) end
  return commas(string.format(WHOLE[name] and value >= 10 and "%.0f" or "%.2f", value))
end

local function convert(amount, from, to, kept) return amount * kept.rates[to] / kept.rates[from] end

local function rate(from, to, kept) return "1 " .. from .. " = " .. figure(convert(1, from, to, kept), 5) .. " " .. to end

-- ---------- the page ----------

local shown = { amount = "1", from = "", to = "" }

local function result(kept)
  local amount, from, to = number(shown.amount), code(shown.from, kept.rates), code(shown.to, kept.rates)
  if not amount then return { id = "result", text = "Write an amount, such as 20 or 1,250.50", tone = "dim" } end
  if not (from and to) then return { id = "result", text = "“" .. (from and shown.to or shown.from) .. "” isn't a currency", tone = "dim" } end
  return { id = "result", stat = money(convert(amount, from, to, kept), to) .. " " .. to, label = rate(from, to, kept) .. ", " .. day_of(kept) }
end

local function chart(kept)
  local from, to = code(shown.from, kept.rates), code(shown.to, kept.rates)
  local empty = { id = "chart", title = "Last 90 days", text = "No chart for this pair", tone = "dim", column = 2 }
  if not (from and to) or from == to then return empty end
  local query = { base = from:lower(), quotes = to:lower(), from = time.format(time.now() - 90 * DAY, "%Y-%m-%d") }
  local ok, rows = pcall(http.json, RATES, { query = query, cache = "12h" })
  if not ok then
    empty.text = "No chart: " .. reason(rows)
    return empty
  end
  local values, labels = {}, {}
  for _, row in ipairs(rows) do
    if type(row.rate) == "number" then values[#values + 1], labels[#labels + 1] = row.rate, written(row.date, "%-d %b") end
  end
  if #values < 2 then return empty end
  return { id = "chart", title = "1 " .. from .. " in " .. to .. ", last 90 days", chart = "line", series = values, labels = labels, column = 2 }
end

local function others(kept)
  local from, rows = code(shown.from, kept.rates) or home(kept.rates), {}
  for _, to in ipairs(list(kept.rates)) do
    if to ~= from then rows[#rows + 1] = { to, figure(convert(1, from, to, kept), 5), figure(convert(1, to, from, kept), 5) } end
  end
  return { id = "others", head = { "", "For 1 " .. from, "One costs, in " .. from }, table = rows }
end

local function open_page()
  local kept = load()
  if shown.from == "" then
    shown.to = home(kept.rates)
    shown.from = shown.to == "USD" and "EUR" or "USD"
  end
  local function field(id, label) return { id = id, label = label, text = shown[id] } end
  page.open {
    title = "Currency",
    columns = 2,
    cards = {
      { id = "form", form = { field("amount", "Amount"), field("from", "From"), field("to", "To") }, submit = "Convert" },
      result(kept), others(kept), chart(kept),
      { id = "source", text = "Rates: frankfurter.dev, from central banks", tone = "dim" },
    },
    on = {
      change = function(id, value)
        shown[id] = value
        page.card("result", result(kept))
      end,
      submit = function(values)
        for id in pairs(shown) do shown[id] = values[id] end
        page.card("result", result(kept))
        page.card("others", others(kept))
        page.card("chart", chart(kept))
      end,
    },
  }
end

-- ---------- what the launcher calls ----------

command("currency", function(_, call)
  if call.rest:match("^%s*$") then return open_page() end
  local kept = load()
  local amount, codes, odd = read(call.rest, kept.rates)
  if odd then error("“" .. odd .. "” isn't a currency I know", 0) end
  if #codes == 0 then error("Write it like this: currency 20 usd to eur", 0) end
  local from, to = codes[1], codes[2] or home(kept.rates)
  amount = amount or 1
  if from == to and not codes[2] then
    local rows = {}
    for _, other in ipairs(list(kept.rates)) do
      if other ~= from then rows[#rows + 1] = { money(convert(amount, from, other, kept), other), other } end
    end
    out.table({ money(amount, from) .. " " .. from, "" }, rows)
    return
  end
  out.big(money(convert(amount, from, to, kept), to) .. " " .. to)
  out.text(rate(from, to, kept) .. ", " .. day_of(kept), "dim")
end)

search(function(text)
  -- At least a number and a word, or a sign such as €.
  if not text:match("%d") or not text:match("[%a\128-\255]") then return {} end
  local kept = load(true)
  local amount, codes = read(text, kept.rates)
  if not amount or #codes == 0 then return {} end
  local from, to = codes[1], codes[2] or home(kept.rates)
  if from == to then return {} end
  local value = money(convert(amount, from, to, kept), to)
  return { {
    title = value .. " " .. to,
    subtitle = rate(from, to, kept) .. ", " .. day_of(kept),
    copy = value:gsub(",", ""),
    -- “5 cup” may well mean something else.
    score = codes[2] and 900 or 500,
  } }
end)

-- So that the rates are there before somebody asks. Only when they were needed once.
on("opened", function()
  if store.get("rates") then load() end
end)
