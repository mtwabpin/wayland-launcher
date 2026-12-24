local home = store.get("place") -- { name, latitude, longitude }: where the user is
local metric = settings.units == "metric"
local dry = 0.2 -- less rain than this in an hour is none, in mm

local words = {
  [0] = "Clear", "Mostly clear", "Partly cloudy", "Overcast", [45] = "Fog", [48] = "Freezing fog", [51] = "Light drizzle", [53] = "Drizzle",
  [55] = "Heavy drizzle", [56] = "Freezing drizzle", [57] = "Freezing drizzle", [61] = "Light rain", [63] = "Rain", [65] = "Heavy rain",
  [66] = "Freezing rain", [67] = "Freezing rain", [71] = "Light snow", [73] = "Snow", [75] = "Heavy snow", [77] = "Snow grains",
  [80] = "Light showers", [81] = "Showers", [82] = "Heavy showers", [85] = "Snow showers", [86] = "Snow showers", [95] = "Thunderstorm",
  [96] = "Thunderstorm with hail", [99] = "Thunderstorm with hail",
}

-- What went wrong, without the place in this file.
local function get(url, options)
  local ok, answer = pcall(http.json, url, options)
  if not ok then error((tostring(answer):gsub("^main%.lua:%d+: ", "")), 0) end
  return answer
end

local function find(city)
  local answer = get("https://geocoding-api.open-meteo.com/v1/search", { query = { name = city, count = 1 }, cache = "30d" })
  local p = answer.results and answer.results[1]
  if not p then error("there is no place called “" .. city .. "”", 0) end
  return { name = p.country and p.name .. ", " .. p.country or p.name, latitude = p.latitude, longitude = p.longitude }
end

local function forecast(place)
  return get("https://api.open-meteo.com/v1/forecast", {
    cache = "15m",
    query = {
      latitude = place.latitude, longitude = place.longitude, timezone = "auto", timeformat = "unixtime",
      current = "temperature_2m,apparent_temperature,weather_code,wind_speed_10m",
      hourly = "temperature_2m,precipitation,weather_code",
      daily = "weather_code,temperature_2m_max,temperature_2m_min,precipitation_sum",
      temperature_unit = metric and "celsius" or "fahrenheit", wind_speed_unit = metric and "kmh" or "mph",
    },
  })
end

-- A value can be missing, and is null then.
local function number(v) return type(v) == "number" and v or nil end
local function degrees(t) return number(t) and string.format("%.0f°", t) or "?" end

-- The next 24 hours: { at, rain, temperature, code }
local function hours(w)
  local all, now, h = {}, time.now(), w.hourly
  for i, at in ipairs(h.time) do
    if at + 3600 > now and #all < 24 then
      all[#all + 1] = { at = at, rain = number(h.precipitation[i]) or 0, temperature = h.temperature_2m[i], code = h.weather_code[i] }
    end
  end
  return all
end

-- What to know about the rain in the next hours, and when it starts.
local function rain(w)
  local first, most, last
  for _, h in ipairs(hours(w)) do
    if h.rain >= dry then
      first, last = first or h, h
      if not most or h.rain > most.rain then most = h end
    elseif first then
      break
    end
  end
  if not first then return "No rain in the next 24 hours." end
  local function clock(at) return time.format(at, "%H:%M", w.timezone) end
  local text = first.at <= time.now() and "Rain until about " .. clock(last.at + 3600) or "Rain from " .. clock(first.at) .. " to " .. clock(last.at + 3600)
  if most ~= first then text = text .. ", heaviest around " .. clock(most.at) end
  return text .. ".", first.at
end

local function today(w, picked)
  local all, bars, labels = hours(w), {}, {}
  for i, h in ipairs(all) do bars[i], labels[i] = h.rain, time.format(h.at, "%H", w.timezone) end
  local h, now = all[picked], w.current
  local wind = string.format("%.0f %s", number(now.wind_speed_10m) or 0, metric and "km/h" or "mph")
  return {
    { stat = degrees(now.temperature_2m), label = ("%s, feels like %s, wind %s"):format(words[now.weather_code] or "", degrees(now.apparent_temperature), wind) },
    { text = rain(w) },
    { id = "rain", title = "Rain in the next 24 hours", chart = "bars", series = bars, labels = labels, unit = "mm", selected = picked },
    { id = "hour", text = h and ("%s  %s, %s, %.1f mm"):format(time.format(h.at, "%a %H:%M", w.timezone), degrees(h.temperature), (words[h.code] or ""):lower(), h.rain) or "" },
  }
end

local function week(w)
  local d, rows, high, low, names = w.daily, {}, {}, {}, {}
  for i, at in ipairs(d.time) do
    names[i] = time.format(at, "%a", w.timezone)
    high[i], low[i] = d.temperature_2m_max[i], d.temperature_2m_min[i]
    rows[i] = { time.format(at, "%A", w.timezone), words[d.weather_code[i]] or "", degrees(low[i]), degrees(high[i]), string.format("%.1f mm", number(d.precipitation_sum[i]) or 0) }
  end
  return {
    { chart = "line", series = { { name = "Highest", values = high }, { name = "Lowest", values = low } }, labels = names, unit = "°" },
    { table = rows, head = { "Day", "Weather", "Lowest", "Highest", "Rain" } },
  }
end

local ask

local function show(place, tab, picked)
  local w = forecast(place)
  local cards = tab == 1 and today(w, picked) or week(w)
  cards[#cards + 1] = { text = "Weather data by Open-Meteo.com", tone = "dim" }
  local is_home = home and home.latitude == place.latitude and home.longitude == place.longitude
  page.open {
    title = place.name, tabs = { "Today", "Week" }, tab = tab, cards = cards, every = 900,
    buttons = { { id = "other", label = "Another city" }, not is_home and { id = "home", label = "Make this my city", tone = "accent" } or nil },
    on = {
      tab = function(number) show(place, number, 1) end,
      select = function(hour) show(place, tab, hour) end,
      tick = function() show(place, tab, 1) end,
      button = function(id)
        if id == "other" then return ask() end
        home = place
        store.set("place", place)
        show(place, tab, picked)
      end,
    },
  }
end

function ask()
  page.open {
    title = "Weather",
    cards = { { id = "city", form = { { id = "name", label = "City", text = "", hint = "Amsterdam" } }, submit = "Show" } },
    on = {
      submit = function(values)
        if not values.name:match("%S") then return end
        local place = find(values.name)
        if not home then
          home = place
          store.set("place", place)
        end
        show(place, 1, 1)
      end,
    },
  }
end

command("weather", function(_, call)
  if call.rest ~= "" then show(find(call.rest), 1, 1) elseif home then show(home, 1, 1) else ask() end
end)

timer("rain", function()
  if not home then return end
  local text, start = rain(forecast(home))
  local now = time.now()
  -- Only rain that starts soon, and once in six hours.
  if not start or start <= now or start > now + 3 * 3600 or now < (store.get("told") or 0) + 6 * 3600 then return end
  store.set("told", now)
  log(home.name .. ": " .. text)
  pcall(notify, home.name, text) -- The user may not want notifications.
end)
